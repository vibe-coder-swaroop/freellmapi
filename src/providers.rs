use crate::config::{EnvSource, ModelConfig, ProviderConfig};

const OPENROUTER_MODELS: &str = "minimax/minimax-m2.5:free|MiniMax M2.5|1|196608,qwen/qwen3-coder:free|Qwen3 Coder|2|262144,openai/gpt-oss-120b:free|GPT-OSS 120B|3|131072,google/gemma-4-31b-it:free|Gemma 4 31B|10|262144,meta-llama/llama-3.3-70b-instruct:free|Llama 3.3 70B|15|131072";
const GOOGLE_MODELS: &str = "gemini-2.5-flash|Gemini 2.5 Flash|5|1048576,gemini-2.5-flash-lite|Gemini 2.5 Flash-Lite|20|1048576";
const GOOGLE_EMBEDDINGS: &str = "gemini-embedding-001|Gemini Embedding 001|1|2048";
const GROQ_MODELS: &str = "llama-3.3-70b-versatile|Llama 3.3 70B|12|131072,llama-3.1-8b-instant|Llama 3.1 8B|25|131072";
const CEREBRAS_MODELS: &str = "qwen-3-235b-a22b-instruct-2507|Qwen3 235B|4|8192";
const SAMBANOVA_MODELS: &str = "DeepSeek-V3.2|DeepSeek V3.2|3|131072,Meta-Llama-3.3-70B-Instruct|Llama 3.3 70B|14|8192";
const MISTRAL_MODELS: &str = "mistral-large-latest|Mistral Large 3|8|131072,codestral-latest|Codestral|11|32000";
const MISTRAL_EMBEDDINGS: &str = "mistral-embed|Mistral Embed|1|8192";
const CLOUDFLARE_MODELS: &str = "@cf/meta/llama-3.3-70b-instruct-fp8-fast|Llama 3.3 70B CF|16|131072";
const CLOUDFLARE_EMBEDDINGS: &str = "@cf/baai/bge-large-en-v1.5|BGE Large EN CF|3|512";
const GITHUB_MODELS: &str = "gpt-4o|GPT-4o|18|8000";
const GITHUB_EMBEDDINGS: &str = "text-embedding-3-small|Text Embedding 3 Small|2|8192";
const NVIDIA_MODELS: &str = "deepseek-ai/deepseek-v3.1|DeepSeek V3.1 NIM|4|131072,qwen/qwen3-235b-a22b|Qwen3 235B NIM|6|131072,meta/llama-3.3-70b-instruct|Llama 3.3 70B NIM|13|131072";
const NVIDIA_EMBEDDINGS: &str = "nvidia/nv-embedqa-e5-v5|NVIDIA Embed QA|1|512";
const HUGGINGFACE_MODELS: &str = "deepseek-ai/DeepSeek-V3.1|DeepSeek V3.1 HF|5|131072,Qwen/Qwen3-235B-A22B-Instruct-2507|Qwen3 235B HF|7|131072";
const CHUTES_MODELS: &str = "deepseek-ai/DeepSeek-V3.1|DeepSeek V3.1 Chutes|5|131072";
const HYPERBOLIC_MODELS: &str = "Qwen/Qwen3-235B-A22B-Instruct-2507|Qwen3 235B Hyperbolic|9|131072";
const NEBIUS_MODELS: &str = "deepseek-ai/DeepSeek-V3.1|DeepSeek V3.1 Nebius|6|131072";
const OLLAMA_MODELS: &str = "llama3.2|Llama 3.2 (Ollama)|50|8192";
const OLLAMA_EMBEDDINGS: &str = "nomic-embed-text|Nomic Embed Text|5|8192";
const POLLINATIONS_MODELS: &str = "openai|OpenAI (Pollinations)|30|32000";

struct ProviderSeed<'a> {
    platform: &'a str,
    name: &'a str,
    key_env: &'a [&'a str],
    default_base_url: &'a str,
    default_models: &'a str,
    default_embedding_models: &'a str,
    extra_headers: Vec<(String, String)>,
    require_key: bool,
}

pub fn load_providers<E: EnvSource + ?Sized>(
    env: &E,
    site_url: &str,
    default_timeout_ms: u64,
) -> Vec<ProviderConfig> {
    let mut providers = Vec::new();

    register_provider(
        env,
        &mut providers,
        default_timeout_ms,
        ProviderSeed {
            platform: "openrouter",
            name: "OpenRouter",
            key_env: &["PROVIDER_OPENROUTER_KEY"],
            default_base_url: "https://openrouter.ai/api/v1",
            default_models: OPENROUTER_MODELS,
            default_embedding_models: "",
            extra_headers: vec![
                ("HTTP-Referer".to_string(), site_url.to_string()),
                ("X-Title".to_string(), "FreeLLMAPI".to_string()),
            ],
            require_key: true,
        },
    );
    register_provider(env, &mut providers, default_timeout_ms, ProviderSeed {
        platform: "google",
        name: "Google",
        key_env: &["PROVIDER_GOOGLE_KEY", "PROVIDER_GEMINI_KEY"],
        default_base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        default_models: GOOGLE_MODELS,
        default_embedding_models: GOOGLE_EMBEDDINGS,
        extra_headers: vec![],
        require_key: true,
    });
    register_provider(env, &mut providers, default_timeout_ms, ProviderSeed {
        platform: "groq",
        name: "Groq",
        key_env: &["PROVIDER_GROQ_KEY"],
        default_base_url: "https://api.groq.com/openai/v1",
        default_models: GROQ_MODELS,
        default_embedding_models: "",
        extra_headers: vec![],
        require_key: true,
    });
    register_provider(env, &mut providers, default_timeout_ms, ProviderSeed {
        platform: "cerebras",
        name: "Cerebras",
        key_env: &["PROVIDER_CEREBRAS_KEY"],
        default_base_url: "https://api.cerebras.ai/v1",
        default_models: CEREBRAS_MODELS,
        default_embedding_models: "",
        extra_headers: vec![],
        require_key: true,
    });
    register_provider(env, &mut providers, default_timeout_ms, ProviderSeed {
        platform: "sambanova",
        name: "SambaNova",
        key_env: &["PROVIDER_SAMBANOVA_KEY"],
        default_base_url: "https://api.sambanova.ai/v1",
        default_models: SAMBANOVA_MODELS,
        default_embedding_models: "",
        extra_headers: vec![],
        require_key: true,
    });
    register_provider(env, &mut providers, default_timeout_ms, ProviderSeed {
        platform: "mistral",
        name: "Mistral",
        key_env: &["PROVIDER_MISTRAL_KEY"],
        default_base_url: "https://api.mistral.ai/v1",
        default_models: MISTRAL_MODELS,
        default_embedding_models: MISTRAL_EMBEDDINGS,
        extra_headers: vec![],
        require_key: true,
    });
    register_cloudflare(env, &mut providers, default_timeout_ms);
    register_provider(env, &mut providers, default_timeout_ms, ProviderSeed {
        platform: "github",
        name: "GitHub Models",
        key_env: &["PROVIDER_GITHUB_KEY"],
        default_base_url: "https://models.github.ai/inference",
        default_models: GITHUB_MODELS,
        default_embedding_models: GITHUB_EMBEDDINGS,
        extra_headers: vec![],
        require_key: true,
    });
    register_provider(env, &mut providers, default_timeout_ms, ProviderSeed {
        platform: "nvidia",
        name: "NVIDIA NIM",
        key_env: &["PROVIDER_NVIDIA_KEY"],
        default_base_url: "https://integrate.api.nvidia.com/v1",
        default_models: NVIDIA_MODELS,
        default_embedding_models: NVIDIA_EMBEDDINGS,
        extra_headers: vec![],
        require_key: true,
    });
    register_provider(env, &mut providers, default_timeout_ms, ProviderSeed {
        platform: "huggingface",
        name: "Hugging Face",
        key_env: &["PROVIDER_HUGGINGFACE_KEY", "PROVIDER_HF_KEY"],
        default_base_url: "https://router.huggingface.co/v1",
        default_models: HUGGINGFACE_MODELS,
        default_embedding_models: "",
        extra_headers: vec![],
        require_key: true,
    });
    register_provider(env, &mut providers, default_timeout_ms, ProviderSeed {
        platform: "chutes",
        name: "Chutes",
        key_env: &["PROVIDER_CHUTES_KEY"],
        default_base_url: "https://llm.chutes.ai/v1",
        default_models: CHUTES_MODELS,
        default_embedding_models: "",
        extra_headers: vec![],
        require_key: true,
    });
    register_provider(env, &mut providers, default_timeout_ms, ProviderSeed {
        platform: "hyperbolic",
        name: "Hyperbolic",
        key_env: &["PROVIDER_HYPERBOLIC_KEY"],
        default_base_url: "https://api.hyperbolic.xyz/v1",
        default_models: HYPERBOLIC_MODELS,
        default_embedding_models: "",
        extra_headers: vec![],
        require_key: true,
    });
    register_provider(env, &mut providers, default_timeout_ms, ProviderSeed {
        platform: "nebius",
        name: "Nebius",
        key_env: &["PROVIDER_NEBIUS_KEY"],
        default_base_url: "https://api.studio.nebius.com/v1",
        default_models: NEBIUS_MODELS,
        default_embedding_models: "",
        extra_headers: vec![],
        require_key: true,
    });
    register_provider(env, &mut providers, default_timeout_ms, ProviderSeed {
        platform: "ollama",
        name: "Ollama",
        key_env: &["PROVIDER_OLLAMA_KEY"],
        default_base_url: "http://localhost:11434/v1",
        default_models: OLLAMA_MODELS,
        default_embedding_models: OLLAMA_EMBEDDINGS,
        extra_headers: vec![],
        require_key: false,
    });

    let pollinations_disabled = env
        .get("PROVIDER_POLLINATIONS_DISABLED")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    if !pollinations_disabled {
        providers.push(ProviderConfig {
            platform: "pollinations".to_string(),
            name: "Pollinations".to_string(),
            base_url: env
                .get("PROVIDER_POLLINATIONS_BASE_URL")
                .unwrap_or_else(|| "https://text.pollinations.ai/openai/v1".to_string())
                .trim_end_matches('/')
                .to_string(),
            api_key: env
                .get("PROVIDER_POLLINATIONS_KEY")
                .unwrap_or_else(|| "pollinations-free".to_string()),
            models: parse_models_or_default(
                env.get("PROVIDER_POLLINATIONS_MODELS").as_deref(),
                POLLINATIONS_MODELS,
            ),
            embedding_models: parse_models_or_default(
                env.get("PROVIDER_POLLINATIONS_EMBEDDING_MODELS").as_deref(),
                "",
            ),
            extra_headers: vec![],
            timeout_ms: env
                .get("PROVIDER_POLLINATIONS_TIMEOUT_MS")
                .and_then(|v| v.parse().ok())
                .unwrap_or(default_timeout_ms),
            max_rpm: env
                .get("PROVIDER_POLLINATIONS_RPM")
                .and_then(|v| v.parse().ok()),
        });
    }

    // CUSTOM_PROVIDERS="platform|Name|base_url|api_key|model_id|Display Name|rank|ctx;..."
    if let Some(custom) = env.get("CUSTOM_PROVIDERS") {
        for spec in custom.split(';') {
            let parts: Vec<&str> = spec.trim().split('|').map(|p| p.trim()).collect();
            if parts.len() < 8 {
                continue;
            }
            providers.push(ProviderConfig {
                platform: parts[0].to_string(),
                name: parts[1].to_string(),
                base_url: parts[2].trim_end_matches('/').to_string(),
                api_key: parts[3].to_string(),
                models: vec![ModelConfig {
                    id: parts[4].to_string(),
                    display_name: parts[5].to_string(),
                    rank: parts[6].parse().unwrap_or(99),
                    context_window: parts[7].parse().unwrap_or(8192),
                }],
                embedding_models: vec![],
                extra_headers: vec![],
                timeout_ms: default_timeout_ms,
                max_rpm: None,
            });
        }
    }

    providers
}

fn register_provider<E: EnvSource + ?Sized>(
    env: &E,
    providers: &mut Vec<ProviderConfig>,
    default_timeout_ms: u64,
    seed: ProviderSeed<'_>,
) {
    let upper = seed.platform.to_ascii_uppercase();
    let base_url_override = env
        .get(&format!("PROVIDER_{}_BASE_URL", upper))
        .or_else(|| env.get(&format!("PROVIDER_{}_URL", upper)));
    let mut api_key: Option<String> = None;
    for key_name in seed.key_env {
        if key_name.ends_with("_URL") {
            continue;
        }
        if let Some(v) = env.get(key_name) {
            api_key = Some(v);
            break;
        }
    }
    if seed.require_key && api_key.is_none() {
        return;
    }
    if !seed.require_key && api_key.is_none() && base_url_override.is_none() {
        return;
    }
    let base_url = base_url_override.unwrap_or_else(|| seed.default_base_url.to_string());
    let models = parse_models_or_default(
        env.get(&format!("PROVIDER_{}_MODELS", upper)).as_deref(),
        seed.default_models,
    );
    let embedding_models = parse_models_or_default(
        env.get(&format!("PROVIDER_{}_EMBEDDING_MODELS", upper))
            .or_else(|| env.get(&format!("PROVIDER_{}_EMBED_MODELS", upper)))
            .as_deref(),
        seed.default_embedding_models,
    );
    if models.is_empty() && embedding_models.is_empty() {
        return;
    }
    providers.push(ProviderConfig {
        platform: seed.platform.to_string(),
        name: seed.name.to_string(),
        base_url: base_url.trim_end_matches('/').to_string(),
        api_key: api_key.unwrap_or_else(|| "local".to_string()),
        models,
        embedding_models,
        extra_headers: seed.extra_headers,
        timeout_ms: env
            .get(&format!("PROVIDER_{}_TIMEOUT_MS", upper))
            .and_then(|v| v.parse().ok())
            .unwrap_or(default_timeout_ms),
        max_rpm: env
            .get(&format!("PROVIDER_{}_RPM", upper))
            .and_then(|v| v.parse().ok()),
    });
}

fn register_cloudflare<E: EnvSource + ?Sized>(
    env: &E,
    providers: &mut Vec<ProviderConfig>,
    default_timeout_ms: u64,
) {
    let raw = match env
        .get("PROVIDER_CLOUDFLARE_KEY")
        .or_else(|| env.get("PROVIDER_CLOUDFLARE_API_TOKEN"))
    {
        Some(v) => v,
        None => return,
    };
    let (account, token) = match raw.split_once(':') {
        Some((acct, tok)) => (acct.to_string(), tok.to_string()),
        None => (
            env.get("PROVIDER_CLOUDFLARE_ACCOUNT_ID")
                .unwrap_or_default(),
            raw.clone(),
        ),
    };
    if account.is_empty() || token.is_empty() {
        return;
    }
    let base_url = env
        .get("PROVIDER_CLOUDFLARE_BASE_URL")
        .unwrap_or_else(|| {
            format!(
                "https://api.cloudflare.com/client/v4/accounts/{}/ai/v1",
                account
            )
        });
    providers.push(ProviderConfig {
        platform: "cloudflare".to_string(),
        name: "Cloudflare".to_string(),
        base_url: base_url.trim_end_matches('/').to_string(),
        api_key: token,
        models: parse_models_or_default(
            env.get("PROVIDER_CLOUDFLARE_MODELS").as_deref(),
            CLOUDFLARE_MODELS,
        ),
        embedding_models: parse_models_or_default(
            env.get("PROVIDER_CLOUDFLARE_EMBEDDING_MODELS").as_deref(),
            CLOUDFLARE_EMBEDDINGS,
        ),
        extra_headers: vec![],
        timeout_ms: env
            .get("PROVIDER_CLOUDFLARE_TIMEOUT_MS")
            .and_then(|v| v.parse().ok())
            .unwrap_or(default_timeout_ms),
        max_rpm: env
            .get("PROVIDER_CLOUDFLARE_RPM")
            .and_then(|v| v.parse().ok()),
    });
}

pub fn parse_models_or_default(env_str: Option<&str>, default_spec: &str) -> Vec<ModelConfig> {
    let spec = env_str.unwrap_or(default_spec);
    spec.split(',')
        .filter_map(|entry| {
            let entry = entry.trim();
            if entry.is_empty() {
                return None;
            }
            let parts: Vec<&str> = entry.split('|').map(|p| p.trim()).collect();
            if parts.is_empty() || parts[0].is_empty() {
                return None;
            }
            Some(ModelConfig {
                id: parts[0].to_string(),
                display_name: parts
                    .get(1)
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| parts[0].to_string()),
                rank: parts.get(2).and_then(|s| s.parse().ok()).unwrap_or(99),
                context_window: parts.get(3).and_then(|s| s.parse().ok()).unwrap_or(8192),
            })
        })
        .collect()
}
