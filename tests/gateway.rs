use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use futures_util::StreamExt;

use freellmapi::config::{MapEnv, Settings};
use freellmapi::gateway::Gateway;
use freellmapi::http::{GatewayRequest, GatewayResponse, ResponseBody};
use freellmapi::transport::{
    BoxFuture, HttpTransport, TransportError, UpstreamRequest, UpstreamResponse,
};

/// Deterministic fake upstream that returns canned responses per host and
/// records what was sent to it.
#[derive(Clone, Default)]
struct MockTransport {
    calls: Arc<Mutex<Vec<UpstreamRequest>>>,
    responders: Arc<Mutex<HashMap<String, VecDeque<MockResponse>>>>,
}

#[derive(Clone)]
struct MockResponse {
    status: u16,
    headers: Vec<(String, String)>,
    chunks: Vec<String>,
    error: Option<String>,
}

impl MockResponse {
    fn json(status: u16, body: serde_json::Value) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            chunks: vec![body.to_string()],
            error: None,
        }
    }
    fn sse(status: u16, chunks: Vec<&str>) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), "text/event-stream".into())],
            chunks: chunks.into_iter().map(|s| s.to_string()).collect(),
            error: None,
        }
    }
    fn error(msg: &str) -> Self {
        Self {
            status: 0,
            headers: vec![],
            chunks: vec![],
            error: Some(msg.to_string()),
        }
    }
}

impl MockTransport {
    fn push(&self, host_fragment: &str, response: MockResponse) {
        self.responders
            .lock()
            .unwrap()
            .entry(host_fragment.to_string())
            .or_default()
            .push_back(response);
    }

    fn call_count(&self) -> usize {
        self.calls.lock().unwrap().len()
    }

    fn called_urls(&self) -> Vec<String> {
        self.calls.lock().unwrap().iter().map(|c| c.url.clone()).collect()
    }

    fn last_body(&self) -> serde_json::Value {
        let calls = self.calls.lock().unwrap();
        let last = calls.last().expect("no upstream call recorded");
        serde_json::from_slice(&last.body).unwrap_or(serde_json::Value::Null)
    }
}

impl HttpTransport for MockTransport {
    fn send<'a>(
        &'a self,
        req: UpstreamRequest,
    ) -> BoxFuture<'a, Result<UpstreamResponse, TransportError>> {
        Box::pin(async move {
            self.calls.lock().unwrap().push(req.clone());
            let host = req
                .url
                .split('/')
                .nth(2)
                .unwrap_or("")
                .to_string();
            let response = {
                let mut map = self.responders.lock().unwrap();
                let key = map
                    .keys()
                    .find(|k| host.contains(k.as_str()) || req.url.contains(k.as_str()))
                    .cloned();
                match key.and_then(|k| map.get_mut(&k).and_then(|q| q.pop_front())) {
                    Some(r) => r,
                    None => {
                        return Err(TransportError::new(
                            format!("no mock response registered for {}", req.url),
                            false,
                        ))
                    }
                }
            };
            if let Some(err) = response.error {
                return Err(TransportError::new(err, true));
            }
            let chunks: Vec<Result<Vec<u8>, String>> =
                response.chunks.into_iter().map(|c| Ok(c.into_bytes())).collect();
            let body = futures_util::stream::iter(chunks);
            Ok(UpstreamResponse {
                status: response.status,
                headers: response.headers,
                body: Box::pin(body),
            })
        })
    }
}

fn settings_with(providers: &[(&str, &str, &str, &str)]) -> Settings {
    // providers: (platform, key_env, models spec, base_url)
    let mut env_map: HashMap<String, String> = HashMap::new();
    env_map.insert("API_KEY".into(), "test-key".into());
    env_map.insert("ADMIN_KEY".into(), "admin-key".into());
    env_map.insert("MAX_RETRIES".into(), "4".into());
    env_map.insert("PROVIDER_POLLINATIONS_DISABLED".into(), "true".into());
    for (platform, key, models, base_url) in providers {
        let upper = platform.to_ascii_uppercase();
        if !key.is_empty() {
            env_map.insert(format!("PROVIDER_{}_KEY", upper), key.to_string());
        }
        env_map.insert(format!("PROVIDER_{}_MODELS", upper), models.to_string());
        env_map.insert(format!("PROVIDER_{}_BASE_URL", upper), base_url.to_string());
    }
    let env = MapEnv(env_map);
    Settings::from_env(&env)
}

fn chat_request(model: &str, stream: bool) -> GatewayRequest {
    let mut headers = vec![("content-type".to_string(), "application/json".to_string())];
    headers.push(("authorization".to_string(), "Bearer test-key".to_string()));
    let body = serde_json::json!({
        "model": model,
        "messages": [{"role": "user", "content": "hi"}],
        "stream": stream,
    });
    GatewayRequest {
        method: "POST".into(),
        path: "/v1/chat/completions".into(),
        query: String::new(),
        headers,
        body: serde_json::to_vec(&body).unwrap(),
    }
}

fn get(path: &str, token: &str) -> GatewayRequest {
    GatewayRequest {
        method: "GET".into(),
        path: path.into(),
        query: String::new(),
        headers: if token.is_empty() {
            vec![]
        } else {
            vec![("authorization".into(), format!("Bearer {}", token))]
        },
        body: vec![],
    }
}

async fn body_of(resp: GatewayResponse) -> String {
    match resp.body {
        ResponseBody::Bytes(b) => String::from_utf8_lossy(&b).into_owned(),
        ResponseBody::Stream(mut s) => {
            let mut out = Vec::new();
            while let Some(chunk) = s.next().await {
                if let Ok(bytes) = chunk {
                    out.extend_from_slice(&bytes);
                }
            }
            String::from_utf8_lossy(&out).into_owned()
        }
        ResponseBody::Empty => String::new(),
    }
}

fn ok_chat_body(model: &str, content: &str) -> serde_json::Value {
    serde_json::json!({
        "id": "chatcmpl-1",
        "object": "chat.completion",
        "created": 1,
        "model": model,
        "choices": [{"index": 0, "message": {"role": "assistant", "content": content}, "finish_reason": "stop"}],
        "usage": {"prompt_tokens": 5, "completion_tokens": 7, "total_tokens": 12}
    })
}

fn build_gateway(settings: Settings, transport: Arc<MockTransport>) -> Gateway {
    Gateway::new(settings, transport)
}

#[tokio::test]
async fn routes_to_highest_rank_and_forwards_payload() {
    let settings = settings_with(&[
        (
            "groq",
            "k1",
            "low|Low Model|20|8192,high|High Model|1|32768",
            "https://mock-groq.test/v1",
        ),
        (
            "cerebras",
            "k2",
            "mid|Mid Model|5|16384",
            "https://mock-cerebras.test/v1",
        ),
    ]);
    let transport = Arc::new(MockTransport::default());
    transport.push("mock-groq", MockResponse::json(200, ok_chat_body("high", "hello!")));
    let gateway = build_gateway(settings, transport.clone());

    let resp = gateway.handle(chat_request("auto", false)).await;
    assert_eq!(resp.status, 200);
    let hdr = |name: &str| {
        resp.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    };
    assert_eq!(hdr("x-routed-via").as_deref(), Some("groq/high"));
    assert_eq!(transport.call_count(), 1);
    assert!(transport.called_urls()[0].starts_with("https://mock-groq.test/v1/chat/completions"));
    let body = transport.last_body();
    assert_eq!(body["model"], "high");
    assert_eq!(body["stream"], false);
    assert_eq!(body["messages"][0]["content"], "hi");
    let parsed: serde_json::Value = serde_json::from_str(&body_of(resp).await).unwrap();
    assert_eq!(parsed["choices"][0]["message"]["content"], "hello!");
}

#[tokio::test]
async fn falls_back_on_429_then_succeeds() {
    let settings = settings_with(&[
        ("groq", "k1", "m1|Model One|1|8192", "https://mock-groq.test/v1"),
        ("cerebras", "k2", "m2|Model Two|2|8192", "https://mock-cerebras.test/v1"),
    ]);
    let transport = Arc::new(MockTransport::default());
    transport.push(
        "mock-groq",
        MockResponse::json(429, serde_json::json!({"error": {"message": "rate limited"}})),
    );
    transport.push("mock-cerebras", MockResponse::json(200, ok_chat_body("m2", "from backup")));
    let gateway = build_gateway(settings, transport.clone());

    let resp = gateway.handle(chat_request("auto", false)).await;
    assert_eq!(resp.status, 200);
    let fallback = resp
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("x-fallback-attempts"))
        .map(|(_, v)| v.clone());
    assert_eq!(fallback.as_deref(), Some("1"));
    let routed = resp
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("x-routed-via"))
        .map(|(_, v)| v.clone());
    assert_eq!(routed.as_deref(), Some("cerebras/m2"));
    assert_eq!(transport.call_count(), 2);
    // first provider is now in cooldown -> next auto request skips straight to cerebras
    transport.push("mock-cerebras", MockResponse::json(200, ok_chat_body("m2", "again")));
    let resp2 = gateway.handle(chat_request("auto", false)).await;
    assert_eq!(resp2.status, 200);
    assert_eq!(transport.call_count(), 3);
}

#[tokio::test]
async fn returns_503_when_all_providers_fail() {
    let settings = settings_with(&[
        ("groq", "k1", "m1|Model One|1|8192", "https://mock-groq.test/v1"),
        ("cerebras", "k2", "m2|Model Two|2|8192", "https://mock-cerebras.test/v1"),
    ]);
    let transport = Arc::new(MockTransport::default());
    transport.push("mock-groq", MockResponse::error("timeout"));
    transport.push("mock-cerebras", MockResponse::json(503, serde_json::json!({"error": {"message": "down"}})));
    let gateway = build_gateway(settings, transport.clone());

    let resp = gateway.handle(chat_request("auto", false)).await;
    assert_eq!(resp.status, 503);
    let parsed: serde_json::Value = serde_json::from_str(&body_of(resp).await).unwrap();
    assert_eq!(parsed["error"]["type"], "provider_unavailable_error");
    assert_eq!(transport.call_count(), 2);
}

#[tokio::test]
async fn rejects_bad_auth_and_missing_messages() {
    let settings = settings_with(&[("groq", "k1", "m1|Model One|1|8192", "https://mock-groq.test/v1")]);
    let transport = Arc::new(MockTransport::default());
    let gateway = build_gateway(settings, transport);

    let mut req = chat_request("auto", false);
    req.headers.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
    let resp = gateway.handle(req).await;
    assert_eq!(resp.status, 401);

    let mut req = chat_request("auto", false);
    req.headers.push(("authorization".into(), "Bearer wrong".into()));
    // remove valid key header by replacing
    let body = serde_json::json!({"model": "auto", "messages": []});
    req.body = serde_json::to_vec(&body).unwrap();
    let resp = gateway.handle(req).await;
    assert_eq!(resp.status, 400);
}

#[tokio::test]
async fn specific_model_selection_and_provider_pinning() {
    let settings = settings_with(&[
        ("groq", "k1", "m1|Model One|1|8192", "https://mock-groq.test/v1"),
        ("cerebras", "k2", "m2|Model Two|2|8192", "https://mock-cerebras.test/v1"),
    ]);
    let transport = Arc::new(MockTransport::default());
    transport.push("mock-cerebras", MockResponse::json(200, ok_chat_body("m2", "pinned")));
    let gateway = build_gateway(settings, transport.clone());

    let resp = gateway.handle(chat_request("m2", false)).await;
    assert_eq!(resp.status, 200);
    assert!(transport.called_urls()[0].contains("mock-cerebras"));

    transport.push("mock-groq", MockResponse::json(200, ok_chat_body("m1", "prefixed")));
    let resp = gateway.handle(chat_request("freellmapi/m1@groq", false)).await;
    assert_eq!(resp.status, 200);
    assert!(transport.called_urls()[1].contains("mock-groq"));

    let resp = gateway.handle(chat_request("does-not-exist", false)).await;
    assert_eq!(resp.status, 404);
}

#[tokio::test]
async fn streaming_passthrough_and_done_injection() {
    let settings = settings_with(&[("groq", "k1", "m1|Model One|1|8192", "https://mock-groq.test/v1")]);
    let transport = Arc::new(MockTransport::default());
    transport.push(
        "mock-groq",
        MockResponse::sse(
            200,
            vec![
                "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
                "data: {\"choices\":[{\"delta\":{\"content\":\"lo\"}}]}\n\n",
            ],
        ),
    );
    let gateway = build_gateway(settings, transport.clone());

    let resp = gateway.handle(chat_request("auto", true)).await;
    assert_eq!(resp.status, 200);
    let hdr = |name: &str| {
        resp.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.clone())
    };
    assert!(hdr("content-type").unwrap().contains("text/event-stream"));
    assert_eq!(hdr("x-routed-via").as_deref(), Some("groq/m1"));
    let body = body_of(resp).await;
    assert!(body.contains("\"Hel\""));
    assert!(body.contains("\"lo\""));
    assert!(body.trim_end().ends_with("data: [DONE]"));
    let sent = transport.last_body();
    assert_eq!(sent["stream"], true);
}

#[tokio::test]
async fn streaming_falls_back_before_headers_are_sent() {
    let settings = settings_with(&[
        ("groq", "k1", "m1|Model One|1|8192", "https://mock-groq.test/v1"),
        ("cerebras", "k2", "m2|Model Two|2|8192", "https://mock-cerebras.test/v1"),
    ]);
    let transport = Arc::new(MockTransport::default());
    transport.push("mock-groq", MockResponse::json(429, serde_json::json!({"error":{"message":"limit"}})));
    transport.push(
        "mock-cerebras",
        MockResponse::sse(
            200,
            vec!["data: {\"choices\":[{\"delta\":{\"content\":\"backup\"}}]}\n\n", "data: [DONE]\n\n"],
        ),
    );
    let gateway = build_gateway(settings, transport.clone());

    let resp = gateway.handle(chat_request("auto", true)).await;
    assert_eq!(resp.status, 200);
    let body = body_of(resp).await;
    assert!(body.contains("backup"));
    assert_eq!(transport.call_count(), 2);
}

#[tokio::test]
async fn response_cache_serves_repeat_requests() {
    let mut env_map: HashMap<String, String> = HashMap::new();
    env_map.insert("API_KEY".into(), "test-key".into());
    env_map.insert("CACHE_TTL_SECONDS".into(), "60".into());
    env_map.insert("PROVIDER_POLLINATIONS_DISABLED".into(), "true".into());
    env_map.insert("PROVIDER_GROQ_KEY".into(), "k".into());
    env_map.insert("PROVIDER_GROQ_MODELS".into(), "m1|Model One|1|8192".into());
    env_map.insert("PROVIDER_GROQ_BASE_URL".into(), "https://mock-groq.test/v1".into());
    let settings = Settings::from_env(&MapEnv(env_map));
    let transport = Arc::new(MockTransport::default());
    transport.push("mock-groq", MockResponse::json(200, ok_chat_body("m1", "cached answer")));
    let gateway = build_gateway(settings, transport.clone());

    let resp1 = gateway.handle(chat_request("auto", false)).await;
    assert_eq!(resp1.status, 200);
    let resp2 = gateway.handle(chat_request("auto", false)).await;
    assert_eq!(resp2.status, 200);
    assert_eq!(transport.call_count(), 1, "second call must be served from cache");
    let cache_hdr = resp2
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("x-cache"))
        .map(|(_, v)| v.clone());
    assert_eq!(cache_hdr.as_deref(), Some("HIT"));
}

#[tokio::test]
async fn embeddings_route_and_embedding_cache_key_shape() {
    let mut env_map = HashMap::new();
    env_map.insert("API_KEY".into(), "test-key".into());
    env_map.insert("PROVIDER_POLLINATIONS_DISABLED".into(), "true".into());
    env_map.insert("PROVIDER_MISTRAL_KEY".into(), "k".into());
    env_map.insert("PROVIDER_MISTRAL_MODELS".into(), "chat-model|Chat|1|8192".into());
    env_map.insert("PROVIDER_MISTRAL_EMBEDDING_MODELS".into(), "embed-1|Embed One|1|8192".into());
    env_map.insert("PROVIDER_MISTRAL_BASE_URL".into(), "https://mock-mistral.test/v1".into());
    let settings = Settings::from_env(&MapEnv(env_map));
    let transport = Arc::new(MockTransport::default());
    transport.push(
        "mock-mistral",
        MockResponse::json(200, serde_json::json!({"object": "list", "data": [{"embedding": [0.1, 0.2], "index": 0}], "model": "embed-1"})),
    );
    let gateway = build_gateway(settings, transport.clone());

    let body = serde_json::json!({"model": "embed-1", "input": "hello"});
    let req = GatewayRequest {
        method: "POST".into(),
        path: "/v1/embeddings".into(),
        query: String::new(),
        headers: vec![
            ("authorization".into(), "Bearer test-key".into()),
            ("content-type".into(), "application/json".into()),
        ],
        body: serde_json::to_vec(&body).unwrap(),
    };
    let resp = gateway.handle(req).await;
    assert_eq!(resp.status, 200);
    assert!(transport.called_urls()[0].ends_with("/embeddings"));
    let resp_body: serde_json::Value = serde_json::from_str(&body_of(resp).await).unwrap();
    assert_eq!(resp_body["data"][0]["embedding"][0], 0.1);
}

#[tokio::test]
async fn legacy_completions_are_reshaped() {
    let settings = settings_with(&[("groq", "k1", "m1|Model One|1|8192", "https://mock-groq.test/v1")]);
    let transport = Arc::new(MockTransport::default());
    transport.push("mock-groq", MockResponse::json(200, ok_chat_body("m1", "completion text")));
    let gateway = build_gateway(settings, transport.clone());

    let body = serde_json::json!({"model": "auto", "prompt": "once upon a time"});
    let req = GatewayRequest {
        method: "POST".into(),
        path: "/v1/completions".into(),
        query: String::new(),
        headers: vec![("authorization".into(), "Bearer test-key".into())],
        body: serde_json::to_vec(&body).unwrap(),
    };
    let resp = gateway.handle(req).await;
    assert_eq!(resp.status, 200);
    let parsed: serde_json::Value = serde_json::from_str(&body_of(resp).await).unwrap();
    assert_eq!(parsed["object"], "text_completion");
    assert_eq!(parsed["choices"][0]["text"], "completion text");
}

#[tokio::test]
async fn models_and_health_endpoints_reflect_configured_providers() {
    let settings = settings_with(&[
        ("groq", "k1", "m1|Model One|1|8192", "https://mock-groq.test/v1"),
        ("cerebras", "k2", "m2|Model Two|2|8192", "https://mock-cerebras.test/v1"),
    ]);
    let transport = Arc::new(MockTransport::default());
    let gateway = build_gateway(settings, transport);

    let resp = gateway.handle(get("/v1/models", "test-key")).await;
    assert_eq!(resp.status, 200);
    let parsed: serde_json::Value = serde_json::from_str(&body_of(resp).await).unwrap();
    let ids: Vec<&str> = parsed["data"].as_array().unwrap().iter().filter_map(|m| m["id"].as_str()).collect();
    assert!(ids.contains(&"auto"));
    assert!(ids.contains(&"m1"));
    assert!(ids.contains(&"m2"));
    assert_eq!(ids[2], "m1", "models are sorted by rank");

    let resp = gateway.handle(get("/api/health", "")).await;
    assert_eq!(resp.status, 200);
    let health: serde_json::Value = serde_json::from_str(&body_of(resp).await).unwrap();
    assert_eq!(health["status"], "ok");
    assert_eq!(health["totalModels"], 2);
    assert_eq!(health["totalProviders"], 2);
}

#[tokio::test]
async fn admin_endpoints_require_admin_key_when_auth_enabled() {
    let settings = settings_with(&[("groq", "k1", "m1|Model One|1|8192", "https://mock-groq.test/v1")]);
    let transport = Arc::new(MockTransport::default());
    let gateway = build_gateway(settings, transport);

    let resp = gateway.handle(get("/api/stats", "")).await;
    assert_eq!(resp.status, 401);
    let resp = gateway.handle(get("/api/stats", "test-key")).await;
    assert_eq!(resp.status, 401, "regular API key is not an admin key");
    let resp = gateway.handle(get("/api/stats", "admin-key")).await;
    assert_eq!(resp.status, 200);
}

#[tokio::test]
async fn non_retryable_400_is_surfaced_without_fallback() {
    let settings = settings_with(&[
        ("groq", "k1", "m1|Model One|1|8192", "https://mock-groq.test/v1"),
        ("cerebras", "k2", "m2|Model Two|2|8192", "https://mock-cerebras.test/v1"),
    ]);
    let transport = Arc::new(MockTransport::default());
    transport.push(
        "mock-groq",
        MockResponse::json(400, serde_json::json!({"error": {"message": "bad parameter"}})),
    );
    let gateway = build_gateway(settings, transport.clone());

    let resp = gateway.handle(chat_request("auto", false)).await;
    assert_eq!(resp.status, 400);
    assert_eq!(transport.call_count(), 1);
    let parsed: serde_json::Value = serde_json::from_str(&body_of(resp).await).unwrap();
    assert!(parsed["error"]["message"].as_str().unwrap().contains("bad parameter"));
  }
