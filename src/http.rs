use crate::transport::BoxByteStream;

pub const VERSION: &str = "2.0.0";

#[derive(Debug, Clone)]
pub struct GatewayRequest {
    pub method: String,
    pub path: String,
    pub query: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl GatewayRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub fn query_param(&self, name: &str) -> Option<String> {
        for pair in self.query.split('&') {
            let mut it = pair.splitn(2, '=');
            let key = it.next().unwrap_or("");
            if percent_decode(key) == name {
                return Some(percent_decode(it.next().unwrap_or("")));
            }
        }
        None
    }

    pub fn bearer_token(&self) -> Option<String> {
        if let Some(auth) = self.header("authorization") {
            let trimmed = auth.trim();
            if trimmed.len() >= 7 && trimmed[..7].eq_ignore_ascii_case("bearer ") {
                return Some(trimmed[7..].trim().to_string());
            }
            return Some(trimmed.to_string());
        }
        if let Some(key) = self.header("x-api-key") {
            return Some(key.trim().to_string());
        }
        self.query_param("key").or_else(|| self.query_param("api_key"))
    }
}

pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                if let (Some(hi), Some(lo)) = (hi, lo) {
                    out.push((hi * 16 + lo) as u8);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub enum ResponseBody {
    Bytes(Vec<u8>),
    Stream(BoxByteStream),
    Empty,
}

pub struct GatewayResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: ResponseBody,
}

impl GatewayResponse {
    pub fn json(status: u16, value: &serde_json::Value) -> Self {
        let bytes = serde_json::to_vec(value).unwrap_or_else(|_| b"{}".to_vec());
        Self {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: ResponseBody::Bytes(bytes),
        }
    }

    pub fn error(status: u16, message: impl Into<String>, kind: &str) -> Self {
        let message = message.into();
        Self::json(
            status,
            &serde_json::json!({"error": {"message": message, "type": kind}}),
        )
    }

    pub fn text(status: u16, content_type: &str, content: String) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), content_type.to_string())],
            body: ResponseBody::Bytes(content.into_bytes()),
        }
    }

    pub fn html(content: &str) -> Self {
        Self::text(200, "text/html; charset=utf-8", content.to_string())
    }

    pub fn with_header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers
            .retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        self.headers.push((name.to_string(), value.into()));
        self
    }

    pub fn with_headers(mut self, extra: Vec<(String, String)>) -> Self {
        for (k, v) in extra {
            self = self.with_header(&k, v);
        }
        self
    }
}

pub fn json_error_value(message: &str, kind: &str) -> serde_json::Value {
    serde_json::json!({"error": {"message": message, "type": kind}})
}

pub fn body_bytes(body: &ResponseBody) -> &[u8] {
    match body {
        ResponseBody::Bytes(b) => b,
        _ => &[],
    }
}
