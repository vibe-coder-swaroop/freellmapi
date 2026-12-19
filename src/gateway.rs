use std::sync::Arc;

use serde_json::{json, Map, Value};

use crate::config::Settings;
use crate::http::{body_bytes, GatewayRequest, GatewayResponse, ResponseBody};
use crate::router::{candidate_routes, list_models, prioritize, route_cards, Route};
use crate::sse::SseStream;
use crate::state::{now_millis, AppState, RequestLogEntry};
use crate::transport::{HttpTransport, UpstreamRequest, UpstreamResponse};
use crate::types::{
    fnv1a64, hex_u64, ChatRequest, EmbeddingsRequest, PayloadDefaults,
};

pub const VERSION: &str = crate::VERSION;
const MODEL_PREFIX: &str = "freellmapi/";

pub struct Gateway {
    pub settings: Settings,
    pub state: Arc<AppState>,
    pub transport: Arc<dyn HttpTransport>,
}

impl Gateway {
    pub fn new(settings: Settings, transport: Arc<dyn HttpTransport>) -> Self {
        let state = Arc::new(AppState::new(
            settings.cache_ttl_secs,
            settings.cache_max_entries,
            settings.request_log_limit,
            settings.cooldown_base_ms,
            settings.cooldown_max_ms,
            settings.rpm_limits(),
        ));
        Self {
            settings,
            state,
            transport,
        }
    }

    pub async fn handle(&self, req: GatewayRequest) -> GatewayResponse {
        let started = web_time::Instant::now();
        let method = req.method.to_ascii_uppercase();
        let path = normalize_path(&req.path);

        if method == "OPTIONS" {
            return GatewayResponse {
                status: 204,
                headers: vec![],
                body: ResponseBody::Empty,
            }
            .with_headers(self.cors_headers(&req));
        }

        let mut response = self.dispatch(&method, &path, &req).await;
        let cors = self.cors_headers(&req);
        response = response.with_headers(cors);
        response = response.with_header("X-FreeLLMAPI-Version", VERSION);

        // Access log everything except static assets and the dashboard shell.
        if path.starts_with("/v1/") || path.starts_with("/api/") {
            let latency = started.elapsed().as_millis() as u64;
            let provider = response
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("x-routed-via"))
                .map(|(_, v)| v.clone());
            let fallback_attempts = response
                .headers
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case("x-fallback-attempts"))
                .and_then(|(_, v)| v.parse().ok())
                .unwrap_or(0);
            let cached = response
                .headers
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("x-cache") && v == "HIT");
            let model = provider
                .as_deref()
                .and_then(|p| p.split_once('/').map(|(_, m)| m.to_string()));
            self.state.log_request(RequestLogEntry {
                timestamp_ms: now_millis(),
                method: method.clone(),
                path: path.to_string(),
                status: response.status,
                latency_ms: latency,
                provider: provider.as_deref().and_then(|p| p.split_once('/')).map(|(a, _)| a.to_string()),
                model,
                fallback_attempts,
                streamed: response
                    .headers
                    .iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v.contains("event-stream")),
                cached,
                error: if response.status >= 400 {
                    Some(format!("HTTP {}", response.status))
                } else {
                    None
                },
            });
        }

        response
    }

    fn cors_headers(&self, req: &GatewayRequest) -> Vec<(String, String)> {
        let origin = req.header("origin").unwrap_or("*");
        let allowed = &self.settings.cors_allow_origin;
        let allow_origin = if allowed == "*" {
            "*".to_string()
        } else if allowed
            .split(',')
            .any(|o| o.trim().eq_ignore_ascii_case(origin))
        {
            origin.to_string()
        } else {
            allowed.split(',').next().unwrap_or("*").trim().to_string()
        };
        vec![
            ("access-control-allow-origin".into(), allow_origin),
            (
                "access-control-allow-methods".into(),
                "GET, POST, PUT, DELETE, OPTIONS".into(),
            ),
            (
                "access-control-allow-headers".into(),
                "Authorization, Content-Type, X-API-Key, HTTP-Referer, X-Title".into(),
            ),
            ("access-control-max-age".into(), "86400".into()),
            (
                "access-control-expose-headers".into(),
                "X-Routed-Via, X-Fallback-Attempts, X-Cache, X-Request-Id, X-FreeLLMAPI-Version".into(),
            ),
        ]
    }

    async fn dispatch(&self, method: &str, path: &str, req: &GatewayRequest) -> GatewayResponse {
        match (method, path) {
            ("GET", "/v1/models") | ("GET", "/models") => self.handle_models(req),
            ("GET", "/v1/models/") => self.handle_models(req),
            ("POST", "/v1/chat/completions") | ("POST", "/chat/completions") => {
                self.handle_chat(req).await
            }
            ("POST", "/v1/completions") | ("POST", "/completions") => {
                self.handle_legacy_completion(req).await
            }
            ("POST", "/v1/embeddings") | ("POST", "/embeddings") => {
                self.handle_embeddings(req).await
            }
            ("GET", "/api/health") | ("GET", "/health") | ("GET", "/healthz") => {
                self.handle_health(req)
            }
            ("GET", "/api/info") | ("GET", "/api/status") => self.handle_info(req),
            ("GET", "/api/routes") => self.handle_routes(req),
            ("GET", "/api/stats") => self.handle_stats(req),
            ("GET", "/api/requests") => self.handle_requests(req),
            ("GET", "/api/providers") => self.handle_providers(req),
            ("GET", "/api/cache") => self.handle_cache_get(req),
            ("DELETE", "/api/cache") => self.handle_cache_clear(req),
            ("POST", "/api/admin/reset") => self.handle_admin_reset(req),
            ("GET", "/") | ("GET", "/index.html") => self.handle_index(req),
            ("GET", "/docs") | ("GET", "/docs.html") => self.handle_index(req),
            ("GET", p) if p.starts_with("/static/") || p == "/favicon.svg" || p == "/app.js" || p == "/styles.css" => {
                self.handle_static(p)
            }
            _ => {
                if path.starts_with("/v1/") || path.starts_with("/api/") {
                    GatewayResponse::error(404, format!("Unknown endpoint: {} {}", method, path), "invalid_request_error")
                } else {
                    self.handle_index(req)
                }
            }
        }
    }

    // ── Auth helper ──
    fn require_auth(&self, req: &GatewayRequest) -> Option<GatewayResponse> {
        if !self.settings.auth_enabled() {
            return None;
        }
        let token = req.bearer_token().unwrap_or_default();
        if token.is_empty() || !self.settings.is_valid_key(&token) {
            return Some(GatewayResponse::error(
                401,
                "Invalid or missing API key. Send Authorization: Bearer <API_KEY>",
                "authentication_error",
            ));
        }
        None
    }

    // ── GET /v1/models ──
    fn handle_models(&self, req: &GatewayRequest) -> GatewayResponse {
        if let Some(resp) = self.require_auth(req) {
            return resp;
        }
        self.state.note_request("models");
        let cards = list_models(&self.settings, &self.state);
        let mut data: Vec<Value> = vec![json!({
            "id": "auto",
            "object": "model",
            "created": 0,
            "owned_by": "freellmapi",
            "name": "Auto (router picks the best available model)",
            "context_window": Value::Null,
            "provider": "router",
            "capabilities": ["chat", "streaming", "auto"],
            "free": true,
        })];
        data.push(json!({
            "id": "freellmapi/auto",
            "object": "model",
            "created": 0,
            "owned_by": "freellmapi",
            "name": "Auto (alias)",
            "context_window": Value::Null,
            "provider": "router",
            "capabilities": ["chat", "streaming", "auto"],
            "free": true,
        }));
        let total_models = cards.len();
        for card in cards {
            data.push(serde_json::to_value(card).unwrap_or(Value::Null));
        }
        GatewayResponse::json(200, &json!({"object": "list", "data": data}))
            .with_header("X-Total-Models", total_models.to_string())
    }

    // ── Health / info ──
    fn handle_health(&self, _req: &GatewayRequest) -> GatewayResponse {
        let providers: Vec<Value> = self
            .settings
            .providers
            .iter()
            .map(|p| {
                json!({
                    "platform": p.platform,
                    "name": p.name,
                    "models": p.models.len(),
                    "embeddingModels": p.embedding_models.len(),
                    "configured": true,
                })
            })
            .collect();
        let total_models: usize = self
            .settings
            .providers
            .iter()
            .map(|p| p.models.len() + p.embedding_models.len())
            .sum();
        let health = self.state.route_health();
        let unhealthy = health.iter().filter(|h| !h.available).count();
        GatewayResponse::json(
            200,
            &json!({
                "status": "ok",
                "version": VERSION,
                "runtime": if cfg!(target_arch = "wasm32") { "cloudflare-worker" } else { "native" },
                "providers": providers,
                "totalProviders": providers.len(),
                "totalModels": total_models,
                "openCircuits": unhealthy,
                "uptimeSeconds": self.state.uptime_secs(),
                "authEnabled": self.settings.auth_enabled(),
                "cache": self.state.cache_stats(),
                "timestamp": now_millis(),
            }),
        )
    }

    fn handle_info(&self, _req: &GatewayRequest) -> GatewayResponse {
        GatewayResponse::json(
            200,
            &json!({
                "name": "FreeLLMAPI",
                "version": VERSION,
                "description": "OpenAI-compatible multi-provider LLM gateway with automatic fallback",
                "endpoints": [
                    {"method": "POST", "path": "/v1/chat/completions", "description": "Chat completions (streaming & non-streaming)"},
                    {"method": "POST", "path": "/v1/embeddings", "description": "Text embeddings"},
                    {"method": "POST", "path": "/v1/completions", "description": "Legacy text completions"},
                    {"method": "GET", "path": "/v1/models", "description": "List available models sorted by rank"},
                    {"method": "GET", "path": "/api/health", "description": "Health check"},
                    {"method": "GET", "path": "/api/routes", "description": "All provider+model routes"},
                    {"method": "GET", "path": "/api/stats", "description": "Usage statistics and circuit state"},
                    {"method": "GET", "path": "/api/requests", "description": "Recent request log"},
                    {"method": "GET", "path": "/api/cache", "description": "Cache stats"},
                    {"method": "DELETE", "path": "/api/cache", "description": "Clear response cache"},
                ],
                "routing": {
                    "models": ["auto", "<model-id>", "<provider>:<model-id>", "<model-id>@<provider>"],
                },
                "emptyResponse": "If all providers fail, returns 503 (or an SSE error event for streams) with the X-Fallback-Attempts header.",
                "runtime": if cfg!(target_arch = "wasm32") { "cloudflare-worker" } else { "native" },
            }),
        )
    }

    fn handle_routes(&self, req: &GatewayRequest) -> GatewayResponse {
        if let Some(resp) = self.require_auth(req) {
            return resp;
        }
        GatewayResponse::json(200, &json!({"object": "list", "data": route_cards(&self.settings)}))
    }

    fn handle_providers(&self, req: &GatewayRequest) -> GatewayResponse {
        if let Some(resp) = self.require_auth(req) {
            return resp;
        }
        let providers: Vec<Value> = self
            .settings
            .providers
            .iter()
            .map(|p| {
                json!({
                    "platform": p.platform,
                    "name": p.name,
                    "baseUrl": p.base_url,
                    "timeoutMs": p.timeout_ms,
                    "maxRpm": p.max_rpm,
                    "models": p.models.iter().map(|m| json!({
                        "id": m.id,
                        "name": m.display_name,
                        "rank": m.rank,
                        "contextWindow": m.context_window,
                    })).collect::<Vec<_>>(),
                    "embeddingModels": p.embedding_models.iter().map(|m| json!({
                        "id": m.id,
                        "name": m.display_name,
                        "rank": m.rank,
                        "contextWindow": m.context_window,
                    })).collect::<Vec<_>>(),
                    "hasKey": !p.api_key.is_empty() && p.api_key != "local",
                })
            })
            .collect();
        GatewayResponse::json(200, &json!({"providers": providers}))
    }

    // ── Stats / admin ──
    fn handle_stats(&self, req: &GatewayRequest) -> GatewayResponse {
        if let Some(resp) = self.require_admin(req) {
            return resp;
        }
        GatewayResponse::json(200, &self.state.stats_json())
    }

    fn handle_requests(&self, req: &GatewayRequest) -> GatewayResponse {
        if let Some(resp) = self.require_admin(req) {
            return resp;
        }
        let limit = req
            .query_param("limit")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(50)
            .min(500);
        GatewayResponse::json(
            200,
            &json!({
                "object": "list",
                "data": self.state.recent_requests(limit),
            }),
        )
    }

    fn handle_cache_get(&self, req: &GatewayRequest) -> GatewayResponse {
        if let Some(resp) = self.require_admin(req) {
            return resp;
        }
        GatewayResponse::json(200, &serde_json::to_value(self.state.cache_stats()).unwrap_or(Value::Null))
    }

    fn handle_cache_clear(&self, req: &GatewayRequest) -> GatewayResponse {
        if let Some(resp) = self.require_admin(req) {
            return resp;
        }
        let n = self.state.cache_clear();
        GatewayResponse::json(200, &json!({"cleared": n}))
    }

    fn handle_admin_reset(&self, req: &GatewayRequest) -> GatewayResponse {
        if let Some(resp) = self.require_admin(req) {
            return resp;
        }
        self.state.reset_stats();
        GatewayResponse::json(200, &json!({"reset": true}))
    }

    fn require_admin(&self, req: &GatewayRequest) -> Option<GatewayResponse> {
        if !self.settings.auth_enabled() {
            return None;
        }
        let token = req.bearer_token().unwrap_or_default();
        if token.is_empty() || !self.settings.is_admin_key(&token) {
            return Some(GatewayResponse::error(
                401,
                "Admin authorization required",
                "authentication_error",
            ));
        }
        None
    }

    // ── Static / dashboard ──
    fn handle_index(&self, _req: &GatewayRequest) -> GatewayResponse {
        GatewayResponse::html(include_str!("../static/index.html"))
    }

    fn handle_static(&self, path: &str) -> GatewayResponse {
        let name = path.trim_start_matches('/').trim_start_matches("static/");
        let (content, ctype) = match name {
            "app.js" => (include_str!("../static/app.js"), "application/javascript; charset=utf-8"),
            "styles.css" => (include_str!("../static/styles.css"), "text/css; charset=utf-8"),
            "favicon.svg" => (include_str!("../static/favicon.svg"), "image/svg+xml"),
            _ => return GatewayResponse::error(404, "Not found", "invalid_request_error"),
        };
        GatewayResponse::text(200, ctype, content.to_string())
            .with_header("Cache-Control", "public, max-age=3600")
    }
}

fn normalize_path(path: &str) -> &str {
    if path == "/" {
        return path;
    }
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        "/"
    } else {
        trimmed
    }
}

fn resolve_model_id(raw: Option<&str>) -> Option<&str> {
    let raw = raw?.trim();
    let raw = raw.strip_prefix(MODEL_PREFIX).unwrap_or(raw);
    Some(raw)
}

impl Gateway {
    pub(crate) async fn handle_chat(&self, req: &GatewayRequest) -> GatewayResponse {
        if let Some(resp) = self.require_auth(req) {
            return resp;
        }
        let parsed = match ChatRequest::parse(&req.body) {
            Ok(c) => c,
            Err(e) => return GatewayResponse::error(400, e, "invalid_request_error"),
        };
        if parsed.messages.is_empty() {
            return GatewayResponse::error(400, "Messages array is required", "invalid_request_error");
        }
        let stream = parsed.is_stream();
        self.state.note_request(if stream { "stream" } else { "chat" });

        let requested = resolve_model_id(parsed.model.as_deref());
        let max_context = self.max_model_context(requested, false);

        // ── Response cache (non-streaming only) ──
        let cache_key = if !stream && self.state.cache_enabled() {
            let mut mat = parsed.cache_material();
            if let Some(max) = parsed.max_tokens {
                mat.extend_from_slice(&max.to_le_bytes());
            }
            Some(format!("chat:{}", hex_u64(fnv1a64(&mat))))
        } else {
            None
        };
        if let Some(key) = &cache_key {
            if let Some((body, route, _hits)) = self.state.cache_get(key) {
                self.state.note_cache_hit();
                return GatewayResponse {
                    status: 200,
                    headers: vec![
                        ("content-type".into(), "application/json".into()),
                        ("x-cache".into(), "HIT".into()),
                        ("x-routed-via".into(), route),
                    ],
                    body: ResponseBody::Bytes(body),
                };
            }
        }

        let routes = prioritize(
            candidate_routes(&self.settings, requested, false),
            &self.settings,
            &self.state,
        );
        if routes.is_empty() {
            return GatewayResponse::error(
                404,
                match requested {
                    Some(m) => format!("No route available for model '{}'. Use /v1/models to list supported models, or 'auto'.", m),
                    None => "No providers are configured. Set at least one PROVIDER_*_KEY environment variable.".to_string(),
                },
                "model_not_found",
            );
        }

        let mut attempts = 0usize;
        let mut last_error = String::from("All providers failed");
        let max_retries = self.settings.max_retries.min(routes.len().max(1));

        for route in routes.iter().take(max_retries) {
            let provider = route.provider(&self.settings);
            let route_key = route.key(&self.settings);
            let _ = max_context;

            if attempts > 0 {
                self.state.note_fallback();
            }

            let payload = parsed.upstream_payload(
                &route.model.id,
                stream,
                &PayloadDefaults {
                    temperature: 0.7,
                    max_tokens: Some(2048),
                },
            );
            let body_bytes = serde_json::to_vec(&payload).unwrap_or_default();
            let mut headers = vec![
                ("authorization".to_string(), format!("Bearer {}", provider.api_key)),
                ("content-type".to_string(), "application/json".to_string()),
                ("accept".to_string(), if stream { "text/event-stream".to_string() } else { "application/json".to_string() }),
                ("user-agent".to_string(), format!("FreeLLMAPI/{}", VERSION)),
                ("x-request-id".to_string(), req.header("x-request-id").map(str::to_string).unwrap_or_else(|| format!("req_{}", hex_u64(fnv1a64(&req.body) ^ now_millis())) )),
            ];
            for (k, v) in &provider.extra_headers {
                headers.push((k.to_lowercase(), v.clone()));
            }

            let upstream_req = UpstreamRequest {
                url: provider.chat_url(),
                headers,
                body: body_bytes,
                timeout_ms: provider.timeout_ms.min(self.settings.total_timeout_ms),
            };

            let result = self.transport.send(upstream_req).await;
            attempts += 1;

            match result {
                Ok(upstream) if upstream.status == 200 && stream => {
                    let response = self.build_stream_response(route, upstream, attempts, provider.platform.clone(), requested.is_none());
                    if let Some(key) = &cache_key {
                        let _ = key;
                    }
                    return response;
                }
                Ok(upstream) if upstream.status == 200 => {
                    let (_status, _headers, bytes) = match upstream.collect(8 * 1024 * 1024).await {
                        Ok(v) => v,
                        Err(e) => {
                            self.state.record_failure(&route_key, &e.message, None);
                            self.state.note_provider_result(&provider.platform, &route.model.id, false, attempts > 1);
                            last_error = e.message;
                            continue;
                        }
                    };
                    if let Some(key) = &cache_key {
                        self.state.cache_put(key, bytes.clone(), &format!("{}/{}", provider.platform, route.model.id));
                    }
                    self.state.record_success(&route_key);
                    self.state.note_provider_result(&provider.platform, &route.model.id, true, attempts > 1);
                    if let Some(usage) = extract_usage(&bytes) {
                        self.state.note_tokens(&provider.platform, usage.0, usage.1);
                    }
                    let mut resp = GatewayResponse {
                        status: 200,
                        headers: vec![("content-type".into(), "application/json".into())],
                        body: ResponseBody::Bytes(bytes),
                    };
                    resp = resp.with_header("X-Routed-Via", format!("{}/{}", provider.platform, route.model.id));
                    if attempts > 1 {
                        resp = resp.with_header("X-Fallback-Attempts", (attempts - 1).to_string());
                    }
                    return resp;
                }
                Ok(upstream) => {
                    let retry_after = upstream
                        .header("retry-after")
                        .and_then(|v| v.parse::<u64>().ok())
                        .map(|secs| secs.saturating_mul(1000));
                    let status = upstream.status;
                    let (_, _, err_bytes) = match upstream.collect(256 * 1024).await {
                        Ok(v) => v,
                        Err(_) => (status, vec![], Vec::new()),
                    };
                    let err_text = String::from_utf8_lossy(&err_bytes);
                    let detail = summarize_upstream_error(status, &err_text);
                    let retryable = is_retryable_status(status);
                    self.state.record_failure(&route_key, &detail, retry_after);
                    self.state.note_provider_result(&provider.platform, &route.model.id, false, attempts > 1);
                    last_error = format!("{}: {}", provider.platform, detail);
                    if retryable {
                        continue;
                    }
                    // Non-retryable (e.g. 400 invalid request): surface the provider message.
                    self.state.note_error();
                    return GatewayResponse::json(
                        if status >= 400 && status < 500 { status } else { 502 },
                        &json!({
                            "error": {
                                "message": format!("Provider error ({}): {}", provider.name, detail),
                                "type": "provider_error",
                                "code": format!("upstream_{}", status),
                            }
                        }),
                    )
                    .with_header("X-Routed-Via", format!("{}/{}", provider.platform, route.model.id))
                    .with_header("X-Fallback-Attempts", (attempts - 1).to_string());
                }
                Err(err) => {
                    self.state.record_failure(&route_key, &err.message, None);
                    self.state.note_provider_result(&provider.platform, &route.model.id, false, attempts > 1);
                    last_error = format!("{}: {}", provider.platform, err.message);
                    continue;
                }
            }
        }

        self.state.note_error();
        GatewayResponse::json(
            503,
            &json!({
                "error": {
                    "message": format!("All providers failed after {} attempts. Last error: {}", attempts, last_error),
                    "type": "provider_unavailable_error",
                }
            }),
        )
        .with_header("X-Fallback-Attempts", attempts.saturating_sub(1).to_string())
    }

    fn max_model_context(&self, requested: Option<&str>, embedding: bool) -> Option<u64> {
        let routes = candidate_routes(&self.settings, requested, embedding);
        routes.first().map(|r| r.model.context_window)
    }

    fn build_stream_response(
        &self,
        route: &Route,
        upstream: UpstreamResponse,
        attempts: usize,
        platform: String,
        _auto: bool,
    ) -> GatewayResponse {
        let state = self.state.clone();
        let state_on_finish = self.state.clone();
        let route_key = route.key(&self.settings);
        let model_id = route.model.id.clone();
        let platform_for_usage = platform.clone();
        let platform_for_finish = platform.clone();
        let route_key_finish = route_key.clone();
        let stream = SseStream::new(upstream.body)
            .on_usage(move |input, output| {
                state.note_tokens(&platform_for_usage, input, output);
            })
            .on_finish(move || {
                state_on_finish.record_success(&route_key_finish);
            });
        self.state.note_provider_result(&platform_for_finish, &model_id, true, attempts > 1);
        let mut resp = GatewayResponse {
            status: 200,
            headers: vec![
                ("content-type".into(), "text/event-stream".into()),
                ("cache-control".into(), "no-cache".into()),
                ("connection".into(), "keep-alive".into()),
                ("x-accel-buffering".into(), "no".into()),
            ],
            body: ResponseBody::Stream(Box::pin(stream)),
        };
        resp = resp.with_header(
            "X-Routed-Via",
            format!("{}/{}", platform, model_id),
        );
        if attempts > 1 {
            resp = resp.with_header("X-Fallback-Attempts", (attempts - 1).to_string());
        }
        resp
    }
}

pub fn is_retryable_status(status: u16) -> bool {
    matches!(
        status,
        401 | 403 | 404 | 408 | 409 | 425 | 429 | 500 | 502 | 503 | 504 | 520 | 521 | 522 | 523 | 524 | 529
    )
}

fn summarize_upstream_error(status: u16, body: &str) -> String {
    let parsed = serde_json::from_str::<Value>(body).ok();
    let message = parsed
        .as_ref()
        .and_then(|v| {
            v.pointer("/error/message")
                .and_then(|m| m.as_str())
                .or_else(|| v.get("message").and_then(|m| m.as_str()))
                .or_else(|| v.get("detail").and_then(|m| m.as_str()))
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| body.chars().take(240).collect::<String>());
    if message.is_empty() {
        format!("HTTP {}", status)
    } else {
        format!("HTTP {}: {}", status, message)
    }
}

impl Gateway {
    pub(crate) async fn handle_embeddings(&self, req: &GatewayRequest) -> GatewayResponse {
        if let Some(resp) = self.require_auth(req) {
            return resp;
        }
        let parsed = match EmbeddingsRequest::parse(&req.body) {
            Ok(e) => e,
            Err(e) => return GatewayResponse::error(400, e, "invalid_request_error"),
        };
        if parsed.input.is_null() {
            return GatewayResponse::error(400, "Input is required", "invalid_request_error");
        }
        self.state.note_request("embeddings");
        let requested = resolve_model_id(parsed.model.as_deref());

        let cache_key = if self.state.cache_enabled() {
            Some(format!("emb:{}", hex_u64(fnv1a64(&parsed.cache_material()))))
        } else {
            None
        };
        if let Some(key) = &cache_key {
            if let Some((body, route, _)) = self.state.cache_get(key) {
                self.state.note_cache_hit();
                return GatewayResponse {
                    status: 200,
                    headers: vec![
                        ("content-type".into(), "application/json".into()),
                        ("x-cache".into(), "HIT".into()),
                        ("x-routed-via".into(), route),
                    ],
                    body: ResponseBody::Bytes(body),
                };
            }
        }

        let routes = prioritize(
            candidate_routes(&self.settings, requested, true),
            &self.settings,
            &self.state,
        );
        if routes.is_empty() {
            return GatewayResponse::error(
                404,
                match requested {
                    Some(m) => format!("No embedding route for model '{}'.", m),
                    None => "No embedding-capable providers configured.".to_string(),
                },
                "model_not_found",
            );
        }

        let max_attempts = self.settings.max_retries.min(routes.len().max(1));
        let mut attempts = 0usize;
        let mut last_error = String::from("All providers failed");

        for route in routes.iter().take(max_attempts) {
            let provider = route.provider(&self.settings);
            let route_key = route.key(&self.settings);
            if attempts > 0 {
                self.state.note_fallback();
            }
            let payload = parsed.upstream_payload(&route.model.id);
            let body = serde_json::to_vec(&payload).unwrap_or_default();
            let mut headers = vec![
                ("authorization".to_string(), format!("Bearer {}", provider.api_key)),
                ("content-type".to_string(), "application/json".to_string()),
                ("user-agent".to_string(), format!("FreeLLMAPI/{}", VERSION)),
            ];
            for (k, v) in &provider.extra_headers {
                headers.push((k.to_lowercase(), v.clone()));
            }
            let upstream_req = UpstreamRequest {
                url: provider.embeddings_url(),
                headers,
                body,
                timeout_ms: provider.timeout_ms.min(self.settings.total_timeout_ms),
            };
            let result = self.transport.send(upstream_req).await;
            attempts += 1;
            match result {
                Ok(upstream) if upstream.status == 200 => {
                    let bytes = match upstream.collect(16 * 1024 * 1024).await {
                        Ok((_, _, b)) => b,
                        Err(e) => {
                            self.state.record_failure(&route_key, &e.message, None);
                            last_error = e.message;
                            continue;
                        }
                    };
                    self.state.record_success(&route_key);
                    self.state.note_provider_result(&provider.platform, &route.model.id, true, attempts > 1);
                    if let Some(key) = &cache_key {
                        self.state.cache_put(key, bytes.clone(), &format!("{}/{}", provider.platform, route.model.id));
                    }
                    let mut resp = GatewayResponse {
                        status: 200,
                        headers: vec![("content-type".into(), "application/json".into())],
                        body: ResponseBody::Bytes(bytes),
                    };
                    resp = resp.with_header("X-Routed-Via", format!("{}/{}", provider.platform, route.model.id));
                    if attempts > 1 {
                        resp = resp.with_header("X-Fallback-Attempts", (attempts - 1).to_string());
                    }
                    return resp;
                }
                Ok(upstream) => {
                    let status = upstream.status;
                    let (_, _, err_bytes) = match upstream.collect(256 * 1024).await {
                        Ok(v) => v,
                        Err(_) => (status, vec![], Vec::new()),
                    };
                    let detail = summarize_upstream_error(status, &String::from_utf8_lossy(&err_bytes));
                    self.state.record_failure(&route_key, &detail, None);
                    self.state.note_provider_result(&provider.platform, &route.model.id, false, attempts > 1);
                    last_error = format!("{}: {}", provider.platform, detail);
                    if is_retryable_status(status) {
                        continue;
                    }
                    return GatewayResponse::json(
                        if (400..500).contains(&status) { status } else { 502 },
                        &json!({"error": {"message": format!("Provider error ({}): {}", provider.name, detail), "type": "provider_error"}}),
                    );
                }
                Err(err) => {
                    self.state.record_failure(&route_key, &err.message, None);
                    last_error = format!("{}: {}", provider.platform, err.message);
                    continue;
                }
            }
        }
        self.state.note_error();
        GatewayResponse::json(
            503,
            &json!({"error": {"message": format!("All embedding providers failed after {} attempts. Last error: {}", attempts, last_error), "type": "provider_unavailable_error"}}),
        )
    }

    /// Legacy `/v1/completions` shim: wraps the prompt as a user message and
    /// re-shapes the chat response into a text-completion response.
    pub(crate) async fn handle_legacy_completion(&self, req: &GatewayRequest) -> GatewayResponse {
        if let Some(resp) = self.require_auth(req) {
            return resp;
        }
        let body: Value = match serde_json::from_slice(&req.body) {
            Ok(v) => v,
            Err(e) => return GatewayResponse::error(400, format!("Invalid JSON body: {}", e), "invalid_request_error"),
        };
        let model = body
            .get("model")
            .and_then(|m| m.as_str())
            .unwrap_or("auto")
            .to_string();
        let prompt = body
            .get("prompt")
            .map(prompt_to_text)
            .unwrap_or_default();
        if prompt.trim().is_empty() {
            return GatewayResponse::error(400, "prompt is required", "invalid_request_error");
        }
        let stream = body.get("stream").and_then(|v| v.as_bool()).unwrap_or(false);
        let max_tokens = body.get("max_tokens").and_then(|v| v.as_u64()).map(|v| v as u32);
        let temperature = body.get("temperature").and_then(|v| v.as_f64());

        // Reuse the chat path but rewrite the response envelope for completions.
        let mut synthetic = GatewayRequest {
            method: "POST".into(),
            path: "/v1/chat/completions".into(),
            query: String::new(),
            headers: req.headers.clone(),
            body: Vec::new(),
        };
        // Apply the completion request directly by constructing a chat body.
        let mut chat_body = Map::new();
        chat_body.insert("model".into(), Value::String(model));
        chat_body.insert("messages".into(), json!([{"role": "user", "content": prompt}]));
        if let Some(m) = max_tokens {
            chat_body.insert("max_tokens".into(), json!(m));
        }
        if let Some(t) = temperature {
            chat_body.insert("temperature".into(), json!(t));
        }
        chat_body.insert("stream".into(), Value::Bool(stream));
        synthetic.body = serde_json::to_vec(&Value::Object(chat_body)).unwrap_or_default();

        if stream {
            return self.handle_chat(&synthetic).await;
        }

        let response = self.handle_chat(&synthetic).await;
        if response.status != 200 {
            return response;
        }
        let bytes = body_bytes(&response.body).to_vec();
        let out = match serde_json::from_slice::<Value>(&bytes) {
            Ok(v) => v,
            Err(_) => return response,
        };
        // Convert chat -> completion shape.
        let mut choices = Vec::new();
        if let Some(arr) = out.get("choices").and_then(|c| c.as_array()) {
            for (idx, choice) in arr.iter().enumerate() {
                let text = choice
                    .pointer("/message/content")
                    .and_then(|c| c.as_str())
                    .unwrap_or("")
                    .to_string();
                choices.push(json!({
                    "text": text,
                    "index": idx,
                    "logprobs": Value::Null,
                    "finish_reason": choice.get("finish_reason").cloned().unwrap_or(json!("stop")),
                }));
            }
        }
        let completed = json!({
            "id": out.get("id").cloned().unwrap_or(json!(format!("cmpl-{}", now_millis()))),
            "object": "text_completion",
            "created": out.get("created").cloned().unwrap_or(json!(now_millis() / 1000)),
            "model": out.get("model").cloned().unwrap_or(json!("auto")),
            "choices": choices,
            "usage": out.get("usage").cloned().unwrap_or(json!({"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0})),
        });
        let mut resp = GatewayResponse::json(200, &completed);
        for (k, v) in &response.headers {
            if k.eq_ignore_ascii_case("x-routed-via") || k.eq_ignore_ascii_case("x-fallback-attempts") || k.eq_ignore_ascii_case("x-cache") {
                resp = resp.with_header(k, v.clone());
            }
        }
        resp
    }
}

fn prompt_to_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Array(items) => items
            .iter()
            .map(|i| i.as_str().map(|s| s.to_string()).unwrap_or_else(|| i.to_string()))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => v.to_string(),
    }
}

fn extract_usage(body: &[u8]) -> Option<(u64, u64)> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let usage = value.get("usage")?;
    let input = usage.get("prompt_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
    let output = usage.get("completion_tokens").and_then(|v| v.as_u64()).unwrap_or(0);
    if input == 0 && output == 0 {
        None
    } else {
        Some((input, output))
    }
}
