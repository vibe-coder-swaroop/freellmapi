#![cfg(not(target_arch = "wasm32"))]

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue, Response, StatusCode};
use axum::response::IntoResponse;
use axum::Router;
use futures_util::StreamExt;
use tower_http::cors::CorsLayer;

use freellmapi::config::{MapEnv, Settings};
use freellmapi::gateway::Gateway;
use freellmapi::http::{GatewayRequest, GatewayResponse, ResponseBody};
use freellmapi::transport::{
    BoxFuture, HttpTransport, TransportError, UpstreamRequest, UpstreamResponse,
};

pub struct ReqwestTransport {
    client: reqwest::Client,
}

impl ReqwestTransport {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .pool_idle_timeout(Duration::from_secs(60))
            .build()
            .expect("failed to build HTTP client");
        Self { client }
    }
}

impl Default for ReqwestTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpTransport for ReqwestTransport {
    fn send<'a>(
        &'a self,
        req: UpstreamRequest,
    ) -> BoxFuture<'a, Result<UpstreamResponse, TransportError>> {
        Box::pin(async move {
            let mut builder = self.client.post(&req.url).body(req.body.clone());
            for (k, v) in &req.headers {
                builder = builder.header(k, v);
            }
            let timeout_ms = req.timeout_ms.clamp(1000, 300_000);
            let sent =
                tokio::time::timeout(Duration::from_millis(timeout_ms), builder.send()).await;
            let resp = match sent {
                Ok(Ok(r)) => r,
                Ok(Err(e)) => {
                    let is_timeout = e.is_timeout();
                    return Err(TransportError::new(e.to_string(), is_timeout));
                }
                Err(_) => {
                    return Err(TransportError::new(
                        format!("upstream request timed out after {}ms", timeout_ms),
                        true,
                    ))
                }
            };
            let status = resp.status().as_u16();
            let headers: Vec<(String, String)> = resp
                .headers()
                .iter()
                .filter_map(|(k, v)| v.to_str().ok().map(|s| (k.to_string(), s.to_string())))
                .collect();
            let byte_stream = resp
                .bytes_stream()
                .map(|item| item.map(|b| b.to_vec()).map_err(|e| e.to_string()));
            Ok(UpstreamResponse {
                status,
                headers,
                body: Box::pin(byte_stream),
            })
        })
    }
}

async fn convert_request(req: Request) -> GatewayRequest {
    let method = req.method().to_string();
    let uri = req.uri().clone();
    let path = uri.path().to_string();
    let query = uri.query().unwrap_or("").to_string();
    let headers: Vec<(String, String)> = req
        .headers()
        .iter()
        .filter_map(|(k, v)| v.to_str().ok().map(|s| (k.to_string(), s.to_string())))
        .collect();
    let body = axum::body::to_bytes(req.into_body(), 32 * 1024 * 1024)
        .await
        .map(|b| b.to_vec())
        .unwrap_or_default();
    GatewayRequest {
        method,
        path,
        query,
        headers,
        body,
    }
}

fn convert_response(resp: GatewayResponse) -> Response<Body> {
    let mut builder = Response::builder().status(
        StatusCode::from_u16(resp.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
    );
    for (k, v) in resp.headers {
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(k.as_bytes()),
            HeaderValue::from_str(&v),
        ) {
            builder = builder.header(name, value);
        }
    }
    let body = match resp.body {
        ResponseBody::Bytes(bytes) => Body::from(bytes),
        ResponseBody::Empty => Body::empty(),
        ResponseBody::Stream(stream) => {
            let mapped = stream.map(|chunk| {
                chunk
                    .map(bytes::Bytes::from)
                    .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))
            });
            Body::from_stream(mapped)
        }
    };
    builder
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

async fn handler(
    axum::extract::State(gateway): axum::extract::State<Arc<Gateway>>,
    req: Request,
) -> Response<Body> {
    let gateway_req = convert_request(req).await;
    let resp = gateway.handle(gateway_req).await;
    convert_response(resp)
}

#[tokio::main]
async fn main() {
    let env = MapEnv::from_process();
    let settings = Settings::from_env(&env);
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3001);
    let host = std::env::var("HOST").unwrap_or_else(|_| "0.0.0.0".to_string());

    let transport = Arc::new(ReqwestTransport::new());
    let gateway = Arc::new(Gateway::new(settings, transport));

    let app = Router::new()
        .fallback(handler)
        .layer(CorsLayer::permissive())
        .with_state(gateway);

    let addr = format!("{}:{}", host, port);
    let listener = tokio::net::TcpListener::bind(&addr)
        .await
        .unwrap_or_else(|e| panic!("failed to bind {}: {}", addr, e));
    println!(
        "FreeLLMAPI {} listening on http://{}",
        freellmapi::VERSION,
        addr
    );
    axum::serve(listener, app).await.expect("server error");
}
