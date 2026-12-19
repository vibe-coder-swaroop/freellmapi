use std::collections::HashMap;

#[derive(Debug, Clone)]
pub struct ModelConfig {
    pub id: String,
    pub display_name: String,
    /// Lower is smarter / preferred first.
    pub rank: i32,
    pub context_window: u64,
}

#[derive(Debug, Clone)]
pub struct ProviderConfig {
    pub platform: String,
    pub name: String,
    pub base_url: String,
    pub api_key: String,
    pub models: Vec<ModelConfig>,
    pub embedding_models: Vec<ModelConfig>,
    pub extra_headers: Vec<(String, String)>,
    pub timeout_ms: u64,
    pub max_rpm: Option<u32>,
}

impl ProviderConfig {
    pub fn chat_url(&self) -> String {
        format!("{}/chat/completions", self.base_url.trim_end_matches('/'))
    }
    pub fn embeddings_url(&self) -> String {
        format!("{}/embeddings", self.base_url.trim_end_matches('/'))
    }
}

pub trait EnvSource {
    fn get(&self, key: &str) -> Option<String>;
}

pub struct MapEnv(pub HashMap<String, String>);

impl MapEnv {
    pub fn from_process() -> Self {
        MapEnv(std::env::vars().collect())
    }
}

impl EnvSource for MapEnv {
    fn get(&self, key: &str) -> Option<String> {
        self.0
            .get(key)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub api_keys: Vec<String>,
    pub admin_key: Option<String>,
    pub site_url: String,
    pub providers: Vec<ProviderConfig>,
    pub max_retries: usize,
    pub default_timeout_ms: u64,
    pub total_timeout_ms: u64,
    pub cache_ttl_secs: u64,
    pub cache_max_entries: usize,
    pub cooldown_base_ms: u64,
    pub cooldown_max_ms: u64,
    pub cors_allow_origin: String,
    pub request_log_limit: usize,
}

impl Settings {
    pub fn auth_enabled(&self) -> bool {
        !self.api_keys.is_empty()
    }

    pub fn is_valid_key(&self, candidate: &str) -> bool {
        if self.api_keys.is_empty() {
            return true;
        }
        let candidate_bytes = candidate.as_bytes();
        let mut matched = false;
        for key in &self.api_keys {
            if constant_time_eq(key.as_bytes(), candidate_bytes) {
                matched = true;
            }
        }
        matched
    }

    pub fn is_admin_key(&self, candidate: &str) -> bool {
        match &self.admin_key {
            Some(k) => constant_time_eq(k.as_bytes(), candidate.as_bytes()),
            None => self.is_valid_key(candidate),
        }
    }

    pub fn rpm_limits(&self) -> HashMap<String, u32> {
        let mut out = HashMap::new();
        for p in &self.providers {
            if let Some(rpm) = p.max_rpm {
                out.insert(p.platform.clone(), rpm);
            }
        }
        out
    }
    pub fn from_env<E: EnvSource + ?Sized>(env: &E) -> Self {
        let api_keys = parse_api_keys(env);
        let site_url = env
            .get("NEXT_PUBLIC_SITE_URL")
            .or_else(|| env.get("SITE_URL"))
            .unwrap_or_else(|| "https://freellmapi.workers.dev".to_string());
        let default_timeout_ms = env
            .get("PROVIDER_TIMEOUT_MS")
            .and_then(|v| v.parse().ok())
            .unwrap_or(25_000);

        Settings {
            api_keys,
            admin_key: env.get("ADMIN_KEY"),
            site_url: site_url.clone(),
            providers: crate::providers::load_providers(env, &site_url, default_timeout_ms),
            max_retries: env
                .get("MAX_RETRIES")
                .and_then(|v| v.parse().ok())
                .unwrap_or(6)
                .clamp(1, 20),
            default_timeout_ms,
            total_timeout_ms: env
                .get("TOTAL_TIMEOUT_MS")
                .and_then(|v| v.parse().ok())
                .unwrap_or(60_000),
            cache_ttl_secs: env
                .get("CACHE_TTL_SECONDS")
                .and_then(|v| v.parse().ok())
                .unwrap_or(0),
            cache_max_entries: env
                .get("CACHE_MAX_ENTRIES")
                .and_then(|v| v.parse().ok())
                .unwrap_or(256),
            cooldown_base_ms: env
                .get("COOLDOWN_BASE_MS")
                .and_then(|v| v.parse().ok())
                .unwrap_or(15_000),
            cooldown_max_ms: env
                .get("COOLDOWN_MAX_MS")
                .and_then(|v| v.parse().ok())
                .unwrap_or(300_000),
            cors_allow_origin: env
                .get("ALLOWED_ORIGINS")
                .or_else(|| env.get("CORS_ALLOW_ORIGIN"))
                .unwrap_or_else(|| "*".to_string()),
            request_log_limit: env
                .get("REQUEST_LOG_LIMIT")
                .and_then(|v| v.parse().ok())
                .unwrap_or(100),
        }
    }
}

fn parse_api_keys<E: EnvSource + ?Sized>(env: &E) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    if let Some(multi) = env.get("API_KEYS") {
        for k in multi.split(',') {
            let k = k.trim();
            if !k.is_empty() && !keys.iter().any(|existing| existing == k) {
                keys.push(k.to_string());
            }
        }
    }
    if let Some(single) = env.get("API_KEY") {
        let k = single.trim();
        if !k.is_empty() && !keys.iter().any(|existing| existing == k) {
            keys.push(k.to_string());
        }
    }
    keys
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
