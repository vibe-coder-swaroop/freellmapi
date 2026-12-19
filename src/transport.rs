use std::future::Future;
use std::pin::Pin;

use futures_util::Stream;

// Native servers need Send futures; single-threaded Workers use JS-backed !Send types.
#[cfg(not(target_arch = "wasm32"))]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
#[cfg(target_arch = "wasm32")]
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + 'a>>;

#[cfg(not(target_arch = "wasm32"))]
pub type BoxByteStream =
    Pin<Box<dyn Stream<Item = Result<Vec<u8>, String>> + Send>>;
#[cfg(target_arch = "wasm32")]
pub type BoxByteStream =
    Pin<Box<dyn Stream<Item = Result<Vec<u8>, String>>>>;

#[derive(Debug, Clone, Default)]
pub struct UpstreamRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub timeout_ms: u64,
}

pub struct UpstreamResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: BoxByteStream,
}

impl std::fmt::Debug for UpstreamResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UpstreamResponse").field("status", &self.status).field("headers", &self.headers).finish()
    }
}

impl UpstreamResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub async fn collect(mut self, max_bytes: usize) -> Result<(u16, Vec<(String, String)>, Vec<u8>), TransportError> {
        use futures_util::StreamExt;
        let mut out: Vec<u8> = Vec::new();
        while let Some(chunk) = self.body.next().await {
            match chunk {
                Ok(bytes) => {
                    if out.len() + bytes.len() > max_bytes {
                        return Err(TransportError::new("upstream response too large", false));
                    }
                    out.extend_from_slice(&bytes);
                }
                Err(e) => return Err(TransportError::new(e, false)),
            }
        }
        Ok((self.status, self.headers, out))
    }
}

#[derive(Debug, Clone)]
pub struct TransportError {
    pub message: String,
    pub timeout: bool,
}

impl TransportError {
    pub fn new(message: impl Into<String>, timeout: bool) -> Self {
        Self {
            message: message.into(),
            timeout,
        }
    }
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub trait HttpTransport: Send + Sync {
    fn send<'a>(&'a self, req: UpstreamRequest) -> BoxFuture<'a, Result<UpstreamResponse, TransportError>>;
}

#[cfg(target_arch = "wasm32")]
pub trait HttpTransport {
    fn send<'a>(&'a self, req: UpstreamRequest) -> BoxFuture<'a, Result<UpstreamResponse, TransportError>>;
}

pub fn bytes_stream_from_vec(data: Vec<u8>) -> BoxByteStream {
    Box::pin(futures_util::stream::once(async move { Ok(data) }))
}

pub fn empty_stream() -> BoxByteStream {
    Box::pin(futures_util::stream::empty())
}
