use std::pin::Pin;
use std::task::{Context, Poll};

use futures_util::Stream;
use serde_json::Value;

use crate::transport::BoxByteStream;

/// Pass-through SSE stream wrapper that:
/// - detects the `[DONE]` sentinel and appends one if upstream omitted it
/// - extracts token usage from `data:` chunks and reports it on completion
/// - emits a fallback error chunk if the upstream errors mid-stream
pub struct SseStream {
    inner: BoxByteStream,
    buffer: Vec<u8>,
    saw_done: bool,
    finished: bool,
    usage: Option<(u64, u64)>,
    on_usage: Option<Box<dyn FnMut(u64, u64) + Send>>,
    on_finish: Option<Box<dyn FnMut() + Send>>,
}

impl SseStream {
    pub fn new(inner: BoxByteStream) -> Self {
        Self {
            inner,
            buffer: Vec::new(),
            saw_done: false,
            finished: false,
            usage: None,
            on_usage: None,
            on_finish: None,
        }
    }

    pub fn on_usage(mut self, cb: impl FnMut(u64, u64) + Send + 'static) -> Self {
        self.on_usage = Some(Box::new(cb));
        self
    }

    pub fn on_finish(mut self, cb: impl FnMut() + Send + 'static) -> Self {
        self.on_finish = Some(Box::new(cb));
        self
    }

    fn scan_lines(&mut self) {
        while let Some(pos) = self.buffer.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.buffer.drain(..=pos).collect();
            let line_str = String::from_utf8_lossy(&line);
            let trimmed = line_str.trim();
            if let Some(data) = trimmed.strip_prefix("data:") {
                let data = data.trim();
                if data == "[DONE]" {
                    self.saw_done = true;
                    continue;
                }
                if let Ok(value) = serde_json::from_str::<Value>(data) {
                    if let Some(usage) = value.get("usage") {
                        let input = usage
                            .get("prompt_tokens")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0);
                        let output = usage
                            .get("completion_tokens")
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0);
                        if input > 0 || output > 0 {
                            let (cur_in, cur_out) = self.usage.unwrap_or((0, 0));
                            self.usage = Some((cur_in + input, cur_out + output));
                        }
                    }
                }
            }
        }
    }

    fn flush_usage(&mut self) {
        if let Some((input, output)) = self.usage.take() {
            if let Some(cb) = self.on_usage.as_mut() {
                cb(input, output);
            }
        }
    }
}

impl Stream for SseStream {
    type Item = Result<Vec<u8>, String>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.finished {
            return Poll::Ready(None);
        }
        loop {
            match Pin::new(&mut self.inner).poll_next(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Some(Ok(chunk))) => {
                    if chunk.is_empty() {
                        continue;
                    }
                    self.buffer.extend_from_slice(&chunk);
                    self.scan_lines();
                    return Poll::Ready(Some(Ok(chunk)));
                }
                Poll::Ready(Some(Err(err))) => {
                    self.finished = true;
                    self.flush_usage();
                    if let Some(cb) = self.on_finish.as_mut() {
                        cb();
                    }
                    let err_chunk = format!(
                        "data: {}\n\ndata: [DONE]\n\n",
                        serde_json::json!({"error": {"message": format!("Upstream stream error: {}", err), "type": "upstream_error"}})
                    );
                    return Poll::Ready(Some(Ok(err_chunk.into_bytes())));
                }
                Poll::Ready(None) => {
                    self.finished = true;
                    self.flush_usage();
                    if let Some(cb) = self.on_finish.as_mut() {
                        cb();
                    }
                    if !self.saw_done {
                        let tail = if !self.buffer.is_empty()
                            && !self.buffer.ends_with(b"\n")
                        {
                            "\n\ndata: [DONE]\n\n"
                        } else {
                            "data: [DONE]\n\n"
                        };
                        let mut out = Vec::new();
                        if !self.buffer.is_empty() {
                            out.extend_from_slice(&self.buffer);
                            self.buffer.clear();
                        }
                        out.extend_from_slice(tail.as_bytes());
                        return Poll::Ready(Some(Ok(out)));
                    }
                    return Poll::Ready(None);
                }
            }
        }
    }
}
