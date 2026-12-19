use std::sync::Arc;
use futures_util::StreamExt;
use wasm_bindgen::JsCast;

use freellmapi::config::{EnvSource, Settings};
use freellmapi::gateway::{Gateway, VERSION};
use freellmapi::http::{GatewayRequest, GatewayResponse, ResponseBody};
use freellmapi::transport::{
    BoxFuture, HttpTransport, TransportError, UpstreamRequest, UpstreamResponse,
};
use worker::*;

/// Reads Worker vars/secrets lazily from the JS `env` object.
#[derive(Clone)]
struct WorkerEnv {
    env: Env,
}

impl EnvSource for WorkerEnv {
    fn get(&self, key: &str) -> Option<String> {
        self.env
            .var(key)
            .ok()
            .map(|v| v.to_string())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    }
}

/// Cloudflare fetch-based transport. Requests are issued with the global
/// Worker `fetch` so they keep the edge runtime's connection pooling.
struct WorkerTransport;

impl HttpTransport for WorkerTransport {
    fn send<'a>(
        &'a self,
        req: UpstreamRequest,
    ) -> BoxFuture<'a, Result<UpstreamResponse, TransportError>> {
        Box::pin(async move {
            let headers = Headers::new();
            for (k, v) in &req.headers {
                headers
                    .set(k, v)
                    .map_err(|e| TransportError::new(e.to_string(), false))?;
            }
            let mut init = RequestInit::new();
            init.with_method(Method::Post);
            init.with_headers(headers);
            let wide = js_sys::Uint8Array::from(req.body.as_slice());
            init.with_body(Some(wide.into()));

            let timeout_ms = req.timeout_ms.clamp(1_000, 30_000);
            let controller = worker::AbortController::default();
            let signal = controller.signal();
            schedule_abort(controller, timeout_ms);

            let request = Request::new_with_init(&req.url, &init).map_err(|e| {
                TransportError::new(format!("failed to build request: {}", e), false)
            })?;
            let fetch = Fetch::Request(request);
            let response = fetch
                .send_with_signal(&signal)
                .await
                .map_err(|e| TransportError::new(e.to_string(), false))?;

            let status = response.status_code();
            let headers_out: Vec<(String, String)> = response
                .headers()
                .entries()
                .map(|(k, v)| (k, v))
                .collect();
            let mut response = response;
            let body = response
                .stream()
                .map_err(|e| TransportError::new(e.to_string(), false))?;
            let stream = futures_util::stream::unfold(body, |mut byte_stream| async move {
                use futures_util::StreamExt;
                match byte_stream.next().await {
                    Some(Ok(chunk)) => Some((Ok(chunk), byte_stream)),
                    Some(Err(e)) => Some((Err(e.to_string()), byte_stream)),
                    None => None,
                }
            });
            Ok(UpstreamResponse {
                status,
                headers: headers_out,
                body: Box::pin(stream),
            })
        })
    }
}

fn schedule_abort(controller: worker::AbortController, timeout_ms: u64) {
    let cb = wasm_bindgen::closure::Closure::once_into_js(move || {
        controller.abort();
    });
    let global = js_sys::global();
    if let Ok(set_timeout) = js_sys::Reflect::get(&global, &"setTimeout".into())
        .and_then(|f| f.dyn_into::<js_sys::Function>())
    {
        let _ = set_timeout.call2(&global, &cb, &(timeout_ms as i32).into());
    }
}

fn respond(resp: GatewayResponse) -> Result<Response> {
    let mut builder = Response::builder().with_status(resp.status);
    for (k, v) in &resp.headers {
        builder = builder.with_header(k, v)?;
    }
    let out = match resp.body {
        ResponseBody::Bytes(bytes) => builder.fixed(bytes),
        ResponseBody::Empty => builder.empty(),
        ResponseBody::Stream(stream) => {
            let mapped = stream.map(|chunk| -> std::result::Result<Vec<u8>, worker::Error> {
                chunk.map_err(worker::Error::RustError)
            });
            Response::from_stream(mapped)?
        }
    };
    Ok(out)
}

async fn handle(mut req: Request, env: Env) -> Result<Response> {
    let url = req.url()?;
    let method = req.method().to_string();
    let path = url.path().to_string();
    let query = url.query().unwrap_or("").to_string();
    let headers: Vec<(String, String)> = req.headers().entries().map(|(k, v)| (k, v)).collect();
    let body = req.bytes().await.unwrap_or_default();

    let source = WorkerEnv { env: env.clone() };
    let settings = Settings::from_env(&source);
    let gateway = Gateway::new(settings, Arc::new(WorkerTransport));

    let gateway_req = GatewayRequest {
        method,
        path,
        query,
        headers,
        body,
    };
    let resp = gateway.handle(gateway_req).await;
    respond(resp)
}

#[event(fetch)]
pub async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    console_error_panic_hook::set_once();
    match handle(req, env).await {
        Ok(resp) => Ok(resp),
        Err(err) => {
            worker::console_error!("FreeLLMAPI worker error: {}", err);
            let body = serde_json::json!({
                "error": {
                    "message": format!("Internal worker error: {}", err),
                    "type": "server_error"
                },
                "version": VERSION
            });
            Response::builder()
                .with_status(500)
                .with_header("content-type", "application/json")?
                .ok(body.to_string())
        }
    }
}
