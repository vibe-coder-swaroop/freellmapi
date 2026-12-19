use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ChatRequest {
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub messages: Vec<Value>,
    #[serde(default)]
    pub temperature: Option<f64>,
    #[serde(default)]
    pub top_p: Option<f64>,
    #[serde(default)]
    pub max_tokens: Option<u32>,
    #[serde(default)]
    pub max_completion_tokens: Option<u32>,
    #[serde(default)]
    pub stream: Option<bool>,
    #[serde(default)]
    pub stop: Option<Value>,
    #[serde(default)]
    pub n: Option<u32>,
    #[serde(default)]
    pub stream_options: Option<Value>,
    #[serde(default)]
    pub response_format: Option<Value>,
    #[serde(default)]
    pub tools: Option<Value>,
    #[serde(default)]
    pub tool_choice: Option<Value>,
    #[serde(default)]
    pub reasoning_effort: Option<Value>,
    #[serde(default)]
    pub seed: Option<i64>,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ChatRequest {
    pub fn parse(body: &[u8]) -> Result<Self, String> {
        serde_json::from_slice::<ChatRequest>(body)
            .map_err(|e| format!("Invalid JSON body: {}", e))
    }

    pub fn is_stream(&self) -> bool {
        self.stream.unwrap_or(false)
    }

    /// Canonical cache key material with volatile fields stripped.
    pub fn cache_material(&self) -> Vec<u8> {
        let mut obj = Map::new();
        obj.insert(
            "model".into(),
            Value::String(self.model.clone().unwrap_or_else(|| "auto".into())),
        );
        obj.insert("messages".into(), Value::Array(self.messages.clone()));
        if let Some(v) = self.temperature {
            obj.insert("temperature".into(), Value::from(v));
        }
        if let Some(v) = self.top_p {
            obj.insert("top_p".into(), Value::from(v));
        }
        if let Some(v) = self.max_tokens {
            obj.insert("max_tokens".into(), Value::from(v));
        }
        if let Some(v) = self.max_completion_tokens {
            obj.insert("max_completion_tokens".into(), Value::from(v));
        }
        if let Some(v) = &self.stop {
            obj.insert("stop".into(), v.clone());
        }
        if let Some(v) = self.n {
            obj.insert("n".into(), Value::from(v));
        }
        if let Some(v) = &self.response_format {
            obj.insert("response_format".into(), v.clone());
        }
        if let Some(v) = &self.tools {
            obj.insert("tools".into(), v.clone());
        }
        if let Some(v) = &self.tool_choice {
            obj.insert("tool_choice".into(), v.clone());
        }
        if let Some(v) = self.seed {
            obj.insert("seed".into(), Value::from(v));
        }
        if let Some(v) = &self.reasoning_effort {
            obj.insert("reasoning_effort".into(), v.clone());
        }
        serde_json::to_vec(&Value::Object(obj)).unwrap_or_default()
    }

    pub fn estimated_input_chars(&self) -> usize {
        messages_text_size(&self.messages)
    }

    /// Build the upstream JSON payload for a specific provider model.
    pub fn upstream_payload(&self, model_id: &str, stream: bool, defaults: &PayloadDefaults) -> Value {
        let mut obj = Map::new();
        for (k, v) in &self.extra {
            obj.insert(k.clone(), v.clone());
        }
        obj.insert("model".into(), Value::String(model_id.to_string()));
        obj.insert("messages".into(), Value::Array(self.messages.clone()));
        obj.insert(
            "temperature".into(),
            Value::from(self.temperature.unwrap_or(defaults.temperature)),
        );
        if let Some(max_tokens) = self
            .max_tokens
            .or(defaults.max_tokens)
            .filter(|_| self.max_completion_tokens.is_none())
        {
            obj.insert("max_tokens".into(), Value::from(max_tokens));
        }
        if let Some(v) = self.top_p {
            obj.insert("top_p".into(), Value::from(v));
        }
        if let Some(v) = self.max_completion_tokens {
            obj.insert("max_completion_tokens".into(), Value::from(v));
        }
        if let Some(v) = &self.stop {
            obj.insert("stop".into(), v.clone());
        }
        if let Some(v) = self.n {
            obj.insert("n".into(), Value::from(v));
        }
        if let Some(v) = &self.stream_options {
            obj.insert("stream_options".into(), v.clone());
        }
        if let Some(v) = &self.response_format {
            obj.insert("response_format".into(), v.clone());
        }
        if let Some(v) = &self.tools {
            obj.insert("tools".into(), v.clone());
        }
        if let Some(v) = &self.tool_choice {
            obj.insert("tool_choice".into(), v.clone());
        }
        if let Some(v) = self.seed {
            obj.insert("seed".into(), Value::from(v));
        }
        if let Some(v) = self.user.clone() {
            obj.insert("user".into(), Value::String(v));
        }
        if let Some(v) = &self.reasoning_effort {
            obj.insert("reasoning_effort".into(), v.clone());
        }
        obj.insert("stream".into(), Value::Bool(stream));
        Value::Object(obj)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PayloadDefaults {
    pub temperature: f64,
    pub max_tokens: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct EmbeddingsRequest {
    #[serde(default)]
    pub model: Option<String>,
    pub input: Value,
    #[serde(default)]
    pub encoding_format: Option<String>,
    #[serde(default)]
    pub dimensions: Option<u32>,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl EmbeddingsRequest {
    pub fn parse(body: &[u8]) -> Result<Self, String> {
        serde_json::from_slice::<EmbeddingsRequest>(body)
            .map_err(|e| format!("Invalid JSON body: {}", e))
    }

    pub fn upstream_payload(&self, model_id: &str) -> Value {
        let mut obj = Map::new();
        for (k, v) in &self.extra {
            obj.insert(k.clone(), v.clone());
        }
        obj.insert("model".into(), Value::String(model_id.to_string()));
        obj.insert("input".into(), self.input.clone());
        if let Some(v) = &self.encoding_format {
            obj.insert("encoding_format".into(), Value::String(v.clone()));
        }
        if let Some(v) = self.dimensions {
            obj.insert("dimensions".into(), Value::from(v));
        }
        if let Some(v) = &self.user {
            obj.insert("user".into(), Value::String(v.clone()));
        }
        Value::Object(obj)
    }

    pub fn cache_material(&self) -> Vec<u8> {
        let mut obj = Map::new();
        obj.insert(
            "model".into(),
            Value::String(self.model.clone().unwrap_or_else(|| "auto".into())),
        );
        obj.insert("input".into(), self.input.clone());
        if let Some(v) = self.dimensions {
            obj.insert("dimensions".into(), Value::from(v));
        }
        serde_json::to_vec(&Value::Object(obj)).unwrap_or_default()
    }
}

pub fn messages_text_size(messages: &[Value]) -> usize {
    let mut total = 0;
    for msg in messages {
        if let Some(content) = msg.get("content") {
            total += value_text_len(content);
        }
    }
    total
}

fn value_text_len(v: &Value) -> usize {
    match v {
        Value::String(s) => s.len(),
        Value::Array(parts) => parts
            .iter()
            .map(|p| {
                p.get("text")
                    .and_then(|t| t.as_str())
                    .map(|s| s.len())
                    .unwrap_or(0)
            })
            .sum(),
        _ => v.to_string().len(),
    }
}

// ── OpenAI response shapes (for docs + helpers) ──

#[derive(Debug, Serialize)]
pub struct ErrorEnvelope {
    pub error: ErrorBody,
}

#[derive(Debug, Serialize)]
pub struct ErrorBody {
    pub message: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

impl ErrorEnvelope {
    pub fn new(message: impl Into<String>, kind: &str) -> Self {
        Self {
            error: ErrorBody {
                message: message.into(),
                kind: kind.to_string(),
                code: None,
            },
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelCard {
    pub id: String,
    pub object: &'static str,
    pub created: u64,
    pub owned_by: String,
    pub name: String,
    pub context_window: Option<u64>,
    pub rank: i32,
    pub provider: String,
    pub capabilities: Vec<&'static str>,
    pub free: bool,
}

pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in bytes {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub fn hex_u64(v: u64) -> String {
    format!("{:016x}", v)
}
