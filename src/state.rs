use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;

use serde::Serialize;
use web_time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone)]
struct BreakerState {
    consecutive_failures: u32,
    open_until: Option<Instant>,
    cooldown_ms: u64,
    total_failures: u64,
    total_successes: u64,
    last_error: Option<String>,
    last_used_at: Option<Instant>,
}

impl Default for BreakerState {
    fn default() -> Self {
        Self {
            consecutive_failures: 0,
            open_until: None,
            cooldown_ms: 0,
            total_failures: 0,
            total_successes: 0,
            last_error: None,
            last_used_at: None,
        }
    }
}

impl BreakerState {
    fn is_open(&self, now: Instant) -> bool {
        matches!(self.open_until, Some(until) if until > now)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct RouteHealth {
    pub route: String,
    pub available: bool,
    pub cooldown_remaining_ms: u64,
    pub consecutive_failures: u32,
    pub total_failures: u64,
    pub total_successes: u64,
    pub last_error: Option<String>,
    pub last_used_ago_ms: Option<u64>,
}

#[derive(Debug, Clone)]
struct CacheEntry {
    key: String,
    body: Vec<u8>,
    expires_at: Instant,
    route: String,
    hits: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct CacheStats {
    pub enabled: bool,
    pub ttl_seconds: u64,
    pub entries: usize,
    pub max_entries: usize,
    pub hits: u64,
    pub misses: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct RequestLogEntry {
    pub timestamp_ms: u64,
    pub method: String,
    pub path: String,
    pub status: u16,
    pub latency_ms: u64,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub fallback_attempts: u32,
    pub streamed: bool,
    pub cached: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderStat {
    pub provider: String,
    pub requests: u64,
    pub successes: u64,
    pub failures: u64,
    pub fallbacks: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub last_model: Option<String>,
}

#[derive(Debug, Default)]
struct Counters {
    total_requests: u64,
    chat_requests: u64,
    stream_requests: u64,
    embedding_requests: u64,
    model_list_requests: u64,
    error_requests: u64,
    total_fallbacks: u64,
    total_cache_hits: u64,
    input_tokens: u64,
    output_tokens: u64,
    per_provider: HashMap<String, ProviderStat>,
    per_model: HashMap<String, u64>,
}

pub struct AppState {
    breakers: Mutex<HashMap<String, BreakerState>>,
    cache: Mutex<VecDeque<CacheEntry>>,
    cache_enabled: bool,
    cache_ttl_secs: u64,
    cache_max_entries: usize,
    cache_hits: Mutex<u64>,
    cache_misses: Mutex<u64>,
    request_log: Mutex<VecDeque<RequestLogEntry>>,
    request_log_limit: usize,
    counters: Mutex<Counters>,
    started_at: Instant,
    rate_windows: Mutex<HashMap<String, (Instant, u32)>>,
    rpm_limits: HashMap<String, u32>,
    cooldown_base_ms: u64,
    cooldown_max_ms: u64,
}

impl AppState {
    pub fn new(
        cache_ttl_secs: u64,
        cache_max_entries: usize,
        request_log_limit: usize,
        cooldown_base_ms: u64,
        cooldown_max_ms: u64,
        rpm_limits: HashMap<String, u32>,
    ) -> Self {
        Self {
            breakers: Mutex::new(HashMap::new()),
            cache: Mutex::new(VecDeque::new()),
            cache_enabled: cache_ttl_secs > 0,
            cache_ttl_secs,
            cache_max_entries: cache_max_entries.max(1),
            cache_hits: Mutex::new(0),
            cache_misses: Mutex::new(0),
            request_log: Mutex::new(VecDeque::with_capacity(request_log_limit.min(1000))),
            request_log_limit: request_log_limit.max(1),
            counters: Mutex::new(Counters::default()),
            started_at: Instant::now(),
            rate_windows: Mutex::new(HashMap::new()),
            rpm_limits,
            cooldown_base_ms,
            cooldown_max_ms,
        }
    }

    pub fn uptime_secs(&self) -> u64 {
        self.started_at.elapsed().as_secs()
    }

    // ── Circuit breaker ──
    pub fn is_available(&self, route_key: &str) -> bool {
        let now = Instant::now();
        let map = self.breakers.lock().unwrap();
        map.get(route_key)
            .map(|b| !b.is_open(now))
            .unwrap_or(true)
    }

    pub fn record_success(&self, route_key: &str) {
        let now = Instant::now();
        let mut map = self.breakers.lock().unwrap();
        let entry = map.entry(route_key.to_string()).or_default();
        entry.consecutive_failures = 0;
        entry.open_until = None;
        entry.cooldown_ms = 0;
        entry.total_successes += 1;
        entry.last_used_at = Some(now);
    }

    pub fn record_failure(&self, route_key: &str, reason: &str, retry_after_ms: Option<u64>) {
        let now = Instant::now();
        let mut map = self.breakers.lock().unwrap();
        let entry = map.entry(route_key.to_string()).or_default();
        entry.consecutive_failures = entry.consecutive_failures.saturating_add(1);
        entry.total_failures += 1;
        entry.last_error = Some(reason.chars().take(400).collect());
        entry.last_used_at = Some(now);
        let exp = 1u64 << entry.consecutive_failures.min(6);
        let computed = self
            .cooldown_base_ms
            .saturating_mul(exp)
            .min(self.cooldown_max_ms);
        let cooldown = computed.max(retry_after_ms.unwrap_or(0)).min(self.cooldown_max_ms);
        entry.cooldown_ms = cooldown;
        entry.open_until = Some(now + Duration::from_millis(cooldown));
    }

    pub fn route_health(&self) -> Vec<RouteHealth> {
        let now = Instant::now();
        let map = self.breakers.lock().unwrap();
        let mut list: Vec<RouteHealth> = map
            .iter()
            .map(|(k, v)| RouteHealth {
                route: k.clone(),
                available: !v.is_open(now),
                cooldown_remaining_ms: v
                    .open_until
                    .and_then(|u| u.checked_duration_since(now))
                    .map(|d| d.as_millis() as u64)
                    .unwrap_or(0),
                consecutive_failures: v.consecutive_failures,
                total_failures: v.total_failures,
                total_successes: v.total_successes,
                last_error: v.last_error.clone(),
                last_used_ago_ms: v.last_used_at.map(|t| now.duration_since(t).as_millis() as u64),
            })
            .collect();
        list.sort_by(|a, b| a.route.cmp(&b.route));
        list
    }

    // ── RPM gatekeeping ──
    pub fn allows_rpm(&self, provider: &str) -> bool {
        let limit = match self.rpm_limits.get(provider) {
            Some(l) if *l > 0 => *l,
            _ => return true,
        };
        let now = Instant::now();
        let mut windows = self.rate_windows.lock().unwrap();
        let entry = windows.entry(provider.to_string()).or_insert((now, 0));
        if now.duration_since(entry.0) >= Duration::from_secs(60) {
            entry.0 = now;
            entry.1 = 0;
        }
        if entry.1 >= limit {
            return false;
        }
        entry.1 += 1;
        true
    }

    // ── Response cache ──
    pub fn cache_enabled(&self) -> bool {
        self.cache_enabled
    }

    pub fn cache_get(&self, key: &str) -> Option<(Vec<u8>, String, u64)> {
        if !self.cache_enabled {
            return None;
        }
        let now = Instant::now();
        let mut cache = self.cache.lock().unwrap();
        cache.retain(|e| e.expires_at > now);
        if let Some(pos) = cache.iter().position(|e| e.key == key) {
            {
                let body = cache[pos].body.clone();
                let route = cache[pos].route.clone();
                let hits = {
                    cache[pos].hits += 1;
                    cache[pos].hits
                };
                // Move entry to the back (most recently used)
                if let Some(mut entry) = cache.remove(pos) {
                    entry.hits = hits;
                    cache.push_back(entry);
                }
                *self.cache_hits.lock().unwrap() += 1;
                return Some((body, route, hits));
            }
        }
        *self.cache_misses.lock().unwrap() += 1;
        None
    }

    pub fn cache_put(&self, key: &str, body: Vec<u8>, route: &str) {
        if !self.cache_enabled || body.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut cache = self.cache.lock().unwrap();
        cache.retain(|e| e.expires_at > now && e.key != key);
        cache.push_back(CacheEntry {
            key: key.to_string(),
            body,
            expires_at: now + Duration::from_secs(self.cache_ttl_secs),
            route: route.to_string(),
            hits: 0,
        });
        while cache.len() > self.cache_max_entries {
            cache.pop_front();
        }
    }

    pub fn cache_stats(&self) -> CacheStats {
        let now = Instant::now();
        let cache = self.cache.lock().unwrap();
        CacheStats {
            enabled: self.cache_enabled,
            ttl_seconds: self.cache_ttl_secs,
            entries: cache.iter().filter(|e| e.expires_at > now).count(),
            max_entries: self.cache_max_entries,
            hits: *self.cache_hits.lock().unwrap(),
            misses: *self.cache_misses.lock().unwrap(),
        }
    }

    pub fn cache_clear(&self) -> usize {
        let mut cache = self.cache.lock().unwrap();
        let n = cache.len();
        cache.clear();
        n
    }

    // ── Request log ──
    pub fn log_request(&self, entry: RequestLogEntry) {
        let mut log = self.request_log.lock().unwrap();
        if log.len() >= self.request_log_limit {
            log.pop_front();
        }
        log.push_back(entry);
    }

    pub fn recent_requests(&self, limit: usize) -> Vec<RequestLogEntry> {
        let log = self.request_log.lock().unwrap();
        let skip = log.len().saturating_sub(limit);
        log.iter().skip(skip).cloned().collect()
    }

    // ── Usage counters ──
    pub fn note_request(&self, kind: &str) {
        let mut c = self.counters.lock().unwrap();
        c.total_requests += 1;
        match kind {
            "chat" => c.chat_requests += 1,
            "stream" => {
                c.chat_requests += 1;
                c.stream_requests += 1;
            }
            "embeddings" => c.embedding_requests += 1,
            "models" => c.model_list_requests += 1,
            "error" => c.error_requests += 1,
            _ => {}
        }
    }

    pub fn note_error(&self) {
        self.counters.lock().unwrap().error_requests += 1;
    }

    pub fn note_fallback(&self) {
        self.counters.lock().unwrap().total_fallbacks += 1;
    }

    pub fn note_cache_hit(&self) {
        let mut c = self.counters.lock().unwrap();
        c.total_cache_hits += 1;
        c.total_requests += 1;
        c.chat_requests += 1;
    }

    pub fn note_provider_result(&self, provider: &str, model: &str, ok: bool, fallback: bool) {
        let mut c = self.counters.lock().unwrap();
        let stat = c
            .per_provider
            .entry(provider.to_string())
            .or_insert_with(|| ProviderStat {
                provider: provider.to_string(),
                requests: 0,
                successes: 0,
                failures: 0,
                fallbacks: 0,
                input_tokens: 0,
                output_tokens: 0,
                last_model: None,
            });
        stat.requests += 1;
        if ok {
            stat.successes += 1;
        } else {
            stat.failures += 1;
        }
        if fallback {
            stat.fallbacks += 1;
        }
        stat.last_model = Some(model.to_string());
        *c.per_model.entry(model.to_string()).or_insert(0) += 1;
    }

    pub fn note_tokens(&self, provider: &str, input: u64, output: u64) {
        let mut c = self.counters.lock().unwrap();
        c.input_tokens += input;
        c.output_tokens += output;
        if let Some(stat) = c.per_provider.get_mut(provider) {
            stat.input_tokens += input;
            stat.output_tokens += output;
        }
    }

    pub fn reset_stats(&self) {
        let mut c = self.counters.lock().unwrap();
        *c = Counters::default();
        let mut b = self.breakers.lock().unwrap();
        b.clear();
    }

    pub fn stats_json(&self) -> serde_json::Value {
        let c = self.counters.lock().unwrap();
        let breakers = self.breakers.lock().unwrap();
        let mut providers: Vec<&ProviderStat> = c.per_provider.values().collect();
        providers.sort_by(|a, b| a.provider.cmp(&b.provider));
        serde_json::json!({
            "uptimeSeconds": self.started_at.elapsed().as_secs(),
            "totalRequests": c.total_requests,
            "chatRequests": c.chat_requests,
            "streamRequests": c.stream_requests,
            "embeddingRequests": c.embedding_requests,
            "modelListRequests": c.model_list_requests,
            "errorRequests": c.error_requests,
            "totalFallbacks": c.total_fallbacks,
            "cacheHits": c.total_cache_hits,
            "inputTokens": c.input_tokens,
            "outputTokens": c.output_tokens,
            "providers": providers,
            "models": c.per_model,
            "circuits": breakers.iter().map(|(k, v)| {
                let now = Instant::now();
                serde_json::json!({
                    "route": k,
                    "open": v.is_open(now),
                    "consecutiveFailures": v.consecutive_failures,
                    "totalFailures": v.total_failures,
                    "totalSuccesses": v.total_successes,
                    "lastError": v.last_error,
                })
            }).collect::<Vec<_>>(),
            "timestamp": now_millis(),
        })
    }
}

pub fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
