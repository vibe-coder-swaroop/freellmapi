# FreeLLMAPI — Rust + Cloudflare Workers Edition

An **OpenAI-compatible LLM API gateway** written in Rust that routes requests across
free-tier providers with automatic fallback, circuit breaking, response caching and
observability. It runs either as a **Cloudflare Worker** (serverless WASM) or as a
**native server** (axum + reqwest) from the same codebase.

---

## Highlights

- **OpenAI-compatible API** — `/v1/chat/completions` (streaming SSE + non-streaming),
  `/v1/embeddings`, `/v1/completions` (legacy shim), `/v1/models`
- **Multi-provider routing** — OpenRouter, Google Gemini, Groq, Cerebras, SambaNova,
  Mistral, Cloudflare Workers AI, GitHub Models, NVIDIA NIM, Hugging Face, Chutes,
  Hyperbolic, Nebius, Ollama, Pollinations, plus any custom OpenAI-compatible endpoint
- **Automatic fallback** — retries the next best provider on 429/5xx/timeouts.
  Non-retryable request errors (e.g. 400) are surfaced immediately.
- **Smart ranking** — every model has a rank (lower = smarter). `model: "auto"` picks the
  best healthy route; pin a model with `id`, `provider:id`, `id@provider` or `freellmapi/<id>`
- **Circuit breaker** — per-route exponential cooldown after repeated failures, so dead
  or throttled providers are skipped until they recover
- **Response cache** — optional TTL + LRU cache for non-streaming chat/embeddings requests
- **Streaming** — faithful SSE passthrough, `[DONE]` injection, error chunk on mid-stream
  failure, usage extraction
- **Rate limiting** — optional per-provider client-side RPM cap
- **Auth** — single key (`API_KEY`), multiple keys (`API_KEYS`), separate `ADMIN_KEY`
- **Observability** — `/api/health`, `/api/stats`, `/api/requests`, `/api/cache`,
  `/api/routes`, response headers `X-Routed-Via`, `X-Fallback-Attempts`, `X-Cache`, `X-Request-Id`
- **Built-in dashboard** — zero-dependency chat UI, live provider/circuit/request dashboard
  and API docs served at `/`
- **Zero database** — all configuration comes from environment variables / Worker secrets
- **One core, two runtimes** — `freellmapi` library + thin native and Workers entrypoints

---

## Endpoints

| Method | Path | Description |
|--------|------|-------------|
| `POST` | `/v1/chat/completions` | Chat completions (streaming SSE or JSON) |
| `POST` | `/v1/embeddings` | Embeddings with fallback |
| `POST` | `/v1/completions` | Legacy text completion shim |
| `GET`  | `/v1/models` | Models sorted by rank |
| `GET`  | `/api/health` | Status, providers, cache, circuit health |
| `GET`  | `/api/info` | Gateway capabilities and endpoints |
| `GET`  | `/api/routes` | Every provider + model route with rank |
| `GET`  | `/api/providers` | Provider configuration (keys never exposed) |
| `GET`  | `/api/stats` | Usage counters, per-provider stats, circuits (admin) |
| `GET`  | `/api/requests?limit=50` | Recent request log (admin) |
| `GET`  | `/api/cache` | Cache statistics (admin) |
| `DELETE` | `/api/cache` | Clear cache (admin) |
| `POST` | `/api/admin/reset` | Reset counters + circuits (admin) |
| `GET`  | `/` | Chat UI, dashboard and docs |

Streams emit `data: [DONE]` even if upstream omits it. If every provider fails before
headers are sent, the gateway returns `503` with a JSON error and `X-Fallback-Attempts`.
During a stream, a mid-stream upstream error emits an SSE error chunk followed by `[DONE]`.

### Model selection syntax

| `model` value | Behavior |
|--------------|----------|
| `auto` (or omitted) | Ranked fallback across all healthy chat routes |
| `llama-3.3-70b-versatile` | That model, first matching provider (rank order) |
| `groq:llama-3.3-70b-versatile` | Pinned to provider `groq` |
| `llama-3.3-70b-versatile@groq` | Pinned to provider `groq` |
| `freellmapi/auto` | Accepted alias of `auto` |

---

## Providers

Any provider is enabled when its key env var is set. Override models with
`PROVIDER_<NAME>_MODELS="id|Display Name|rank|context_window,..."` and endpoints with
`PROVIDER_<NAME>_BASE_URL`.

| Provider | Key variable | Default models |
|----------|--------------|----------------|
| OpenRouter | `PROVIDER_OPENROUTER_KEY` | MiniMax M2.5, Qwen3 Coder, GPT-OSS 120B, Gemma 4 31B, Llama 3.3 70B |
| Google Gemini | `PROVIDER_GOOGLE_KEY` | Gemini 2.5 Flash, Flash-Lite (+ embedding) |
| Groq | `PROVIDER_GROQ_KEY` | Llama 3.3 70B, Llama 3.1 8B |
| Cerebras | `PROVIDER_CEREBRAS_KEY` | Qwen3 235B |
| SambaNova | `PROVIDER_SAMBANOVA_KEY` | DeepSeek V3.2, Llama 3.3 70B |
| Mistral | `PROVIDER_MISTRAL_KEY` | Mistral Large 3, Codestral (+ embedding) |
| Cloudflare Workers AI | `PROVIDER_CLOUDFLARE_KEY` (`account_id:token`) | Llama 3.3 70B FP8 (+ BGE embedding) |
| GitHub Models | `PROVIDER_GITHUB_KEY` | GPT-4o (+ text-embedding-3-small) |
| NVIDIA NIM | `PROVIDER_NVIDIA_KEY` | DeepSeek V3.1, Qwen3 235B, Llama 3.3 70B (+ embed) |
| Hugging Face | `PROVIDER_HUGGINGFACE_KEY` | DeepSeek V3.1, Qwen3 235B |
| Chutes | `PROVIDER_CHUTES_KEY` | DeepSeek V3.1 |
| Hyperbolic | `PROVIDER_HYPERBOLIC_KEY` | Qwen3 235B |
| Nebius | `PROVIDER_NEBIUS_KEY` | DeepSeek V3.1 |
| Ollama (local) | `PROVIDER_OLLAMA_BASE_URL` or `PROVIDER_OLLAMA_KEY` | llama3.2 (+ nomic-embed-text) |
| Pollinations | none (disable with `PROVIDER_POLLINATIONS_DISABLED=1`) | OpenAI |
| Custom | `CUSTOM_PROVIDERS` | any OpenAI-compatible endpoint |

`CUSTOM_PROVIDERS` format (semicolon-separated):
```
platform|Name|base_url|api_key|model_id|Display Name|rank|context_window
```

---

## Run on Cloudflare Workers

The Worker entrypoint lives in `worker/` and reuses the same Rust core (`freellmapi`).

### Prerequisites
- Rust + `wasm32-unknown-unknown` target: `rustup target add wasm32-unknown-unknown`
- Wrangler: `npm install -g wrangler`
- `worker-build`: `cargo install worker-build`

### Local dev
```bash
cd worker
wrangler dev
```
`wrangler dev` runs the build command in `worker/wrangler.toml`
(`cargo install -q worker-build && worker-build --release`) and serves on
`http://localhost:8787`. Provide keys via `worker/.dev.vars`:
```env
API_KEY=change-me
PROVIDER_GROQ_KEY=...
CACHE_TTL_SECONDS=30
```

### Deploy
```bash
cd worker
wrangler secret put API_KEY
wrangler secret put PROVIDER_GROQ_KEY     # repeat per provider you use
wrangler deploy
```

Worker notes:
- Secrets/vars are read at request time from the Worker `env`; set them with `wrangler secret put`
  or `[vars]` in `wrangler.toml` / `.dev.vars`.
- Upstream calls use the Worker global `fetch` with an `AbortController` timeout.
- Circuit breaker and cache state are in-memory per isolate (Workers are stateless across isolates).
- Streaming responses use `ReadableStream` from the Workers runtime.

---

## Run natively

```bash
cargo build --release --bin freellmapi-server
cp .env.example .env    # add your keys
set -a; . ./.env; set +a
./target/release/freellmapi-server
# listening on http://0.0.0.0:3001
```

`PORT` and `HOST` configure the bind address. The native server uses axum + reqwest
(rustls) and supports true concurrent streaming.

### Tests
```bash
cargo test              # 13 gateway integration tests with a deterministic mock transport
```

---

## Configuration reference

| Variable | Default | Purpose |
|----------|---------|---------|
| `API_KEY` / `API_KEYS` | _(empty = open)_ | Bearer token(s), comma separated |
| `ADMIN_KEY` | falls back to API key | Admin endpoints authorization |
| `PROVIDER_<NAME>_KEY` | — | Provider credentials |
| `PROVIDER_<NAME>_MODELS` | built-in | `id\|name\|rank\|context` comma separated |
| `PROVIDER_<NAME>_EMBEDDING_MODELS` | built-in | Embedding models per provider |
| `PROVIDER_<NAME>_BASE_URL` | provider default | Override endpoint (enables local/mock/testing) |
| `PROVIDER_<NAME>_TIMEOUT_MS` | `PROVIDER_TIMEOUT_MS` (25000) | Per-provider timeout |
| `PROVIDER_<NAME>_RPM` | unlimited | Per-provider requests-per-minute cap |
| `CUSTOM_PROVIDERS` | — | Extra OpenAI-compatible providers |
| `MAX_RETRIES` | 6 | Max providers tried per request |
| `TOTAL_TIMEOUT_MS` | 60000 | Upper bound on a provider call |
| `CACHE_TTL_SECONDS` | 0 (off) | Response cache TTL |
| `CACHE_MAX_ENTRIES` | 256 | Cache size cap |
| `COOLDOWN_BASE_MS` / `COOLDOWN_MAX_MS` | 15000 / 300000 | Circuit breaker cooldown |
| `ALLOWED_ORIGINS` | `*` | CORS origin allowance |
| `REQUEST_LOG_LIMIT` | 100 | Ring buffer for `/api/requests` |
| `NEXT_PUBLIC_SITE_URL` / `SITE_URL` | — | Sent as `HTTP-Referer` to OpenRouter |
| `PROVIDER_POLLINATIONS_DISABLED` | false | Turn off the keyless provider |

---

## How routing works

1. Resolve requested model into an ordered list of routes (`model` → provider+model pairs),
   sorted by rank for `auto`.
2. Drop routes with an open circuit breaker.
3. For each route up to `MAX_RETRIES`:
   - send the chat/embedding payload with `Authorization: Bearer <provider key>`
   - on success: reset circuit, record tokens/provider stats, return (or stream) the response
   - on retryable failure (401/403/404/408/409/425/429/5xx/timeout): open circuit with
     exponential cooldown (honoring `Retry-After`) and move to the next route
   - on non-retryable 4xx: return the provider message immediately
4. If all routes fail: `503` with the last error and `X-Fallback-Attempts`.

---

## Project layout

```
src/
├── lib.rs          # crate exports
├── config.rs       # Settings, env parsing, auth, constant-time comparison
├── providers.rs    # provider/model catalog + env loading
├── types.rs        # OpenAI request/response shapes, cache-key hashing
├── router.rs       # route resolution, prioritization, model list
├── state.rs        # circuit breaker, cache, RPM limiter, stats, request log
├── transport.rs    # HttpTransport trait + boxed stream types
├── http.rs         # runtime-neutral request/response types
├── sse.rs          # SSE passthrough wrapper
├── gateway.rs      # all route handlers and fallback loop
└── bin/server.rs   # native axum server + reqwest transport

worker/
├── Cargo.toml
├── wrangler.toml
└── src/lib.rs      # #[event(fetch)] Worker entrypoint + fetch transport

static/
├── index.html      # chat + dashboard + docs shell
├── app.js          # vanilla JS UI (streaming chat, dashboard, markdown)
├── styles.css
└── favicon.svg

tests/gateway.rs    # integration tests with mock transport
```

---

## Using with OpenAI SDKs

```python
from openai import OpenAI
client = OpenAI(base_url="https://YOUR-WORKER.workers.dev/v1", api_key="YOUR_API_KEY")
resp = client.chat.completions.create(
    model="auto",
    messages=[{"role": "user", "content": "Hello!"}],
    stream=True,
)
for chunk in resp:
    print(chunk.choices[0].delta.content or "", end="")
```

```bash
curl https://YOUR-WORKER.workers.dev/v1/chat/completions \
  -H "Authorization: Bearer YOUR_API_KEY" \
  -H "Content-Type: application/json" \
  -d '{"model":"auto","messages":[{"role":"user","content":"Hello!"}]}'
```

## License

MIT
