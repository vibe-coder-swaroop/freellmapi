use crate::config::{ModelConfig, ProviderConfig, Settings};
use crate::state::AppState;
use crate::types::ModelCard;

#[derive(Debug, Clone)]
pub struct Route {
    pub provider_index: usize,
    pub model: ModelConfig,
    pub is_embedding: bool,
}

impl Route {
    pub fn key(&self, settings: &Settings) -> String {
        let p = &settings.providers[self.provider_index];
        format!("{}:{}", p.platform, self.model.id)
    }
    pub fn provider<'a>(&self, settings: &'a Settings) -> &'a ProviderConfig {
        &settings.providers[self.provider_index]
    }
}

/// Spawns a list of routes honoring `model@provider` / `provider/model` syntax,
/// the special `auto` selector, and pinned models.
pub fn candidate_routes(settings: &Settings, requested: Option<&str>, embedding: bool) -> Vec<Route> {
    let requested = requested.map(str::trim).filter(|s| !s.is_empty());
    let is_auto = requested
        .map(|m| m.eq_ignore_ascii_case("auto"))
        .unwrap_or(true);

    let mut all: Vec<Route> = Vec::new();
    for (idx, provider) in settings.providers.iter().enumerate() {
        let models = if embedding {
            &provider.embedding_models
        } else {
            &provider.models
        };
        for m in models {
            all.push(Route {
                provider_index: idx,
                model: m.clone(),
                is_embedding: embedding,
            });
        }
        // Ensure an explicitly requested model still resolves against chat models
        // when it appears only there (e.g. embedding requests for a chat model
        // are invalid, so intentionally no cross-listing).
    }

    if is_auto {
        all.sort_by_key(|r| r.model.rank);
        return all;
    }

    let requested = requested.unwrap();

    // provider:model or model@provider selectors
    let (match_model, match_provider): (String, Option<String>) =
        if let Some((provider, model)) = requested.split_once(':') {
            if settings.providers.iter().any(|p| p.platform.eq_ignore_ascii_case(provider)) {
                (model.to_string(), Some(provider.to_ascii_lowercase()))
            } else {
                (requested.to_string(), None)
            }
        } else if let Some((model, provider)) = requested.rsplit_once('@') {
            if settings.providers.iter().any(|p| p.platform.eq_ignore_ascii_case(provider)) {
                (model.to_string(), Some(provider.to_ascii_lowercase()))
            } else {
                (requested.to_string(), None)
            }
        } else {
            (requested.to_string(), None)
        };

    let mut matches: Vec<Route> = all
        .into_iter()
        .filter(|r| {
            if r.model.id != match_model && !r.model.id.eq_ignore_ascii_case(&match_model) {
                return false;
            }
            match &match_provider {
                Some(p) => r.provider(settings).platform.eq_ignore_ascii_case(p),
                None => true,
            }
        })
        .collect();

    // Also accept a display-name style selector or the synthetic provider-prefixed id.
    if matches.is_empty() {
        let mut fallback: Vec<Route> = Vec::new();
        for (idx, provider) in settings.providers.iter().enumerate() {
            let models = if embedding {
                &provider.embedding_models
            } else {
                &provider.models
            };
            for m in models {
                if m.display_name.eq_ignore_ascii_case(requested) {
                    fallback.push(Route {
                        provider_index: idx,
                        model: m.clone(),
                        is_embedding: embedding,
                    });
                }
            }
        }
        matches = fallback;
    }

    matches.sort_by_key(|r| r.model.rank);
    matches
}

/// Drop routes whose circuit is open or whose provider is over its RPM budget.
/// If everything is blocked, return the routes sorted by soonest recovery
/// (we still attempt them as a last resort so users get an answer whenever
/// possible).
pub fn prioritize(mut routes: Vec<Route>, settings: &Settings, state: &AppState) -> Vec<Route> {
    let now_ok: Vec<Route> = routes
        .iter()
        .filter(|r| {
            let key = r.key(settings);
            state.is_available(&key)
        })
        .cloned()
        .collect();
    if !now_ok.is_empty() {
        return now_ok;
    }
    // All blocked: keep original rank order; fallback loop will still try.
    routes.sort_by_key(|r| r.model.rank);
    routes.drain(..).collect()
}

pub fn list_models(settings: &Settings, state: &AppState) -> Vec<ModelCard> {
    let mut cards: Vec<ModelCard> = Vec::new();
    for provider in &settings.providers {
        for m in &provider.models {
            let route_key = format!("{}:{}", provider.platform, m.id);
            let _available = state.is_available(&route_key);
            cards.push(ModelCard {
                id: m.id.clone(),
                object: "model",
                created: 0,
                owned_by: provider.platform.clone(),
                name: m.display_name.clone(),
                context_window: Some(m.context_window),
                rank: m.rank,
                provider: provider.name.clone(),
                capabilities: vec!["chat", "completions", "streaming"],
                free: true,
            });
        }
        for m in &provider.embedding_models {
            cards.push(ModelCard {
                id: m.id.clone(),
                object: "model",
                created: 0,
                owned_by: provider.platform.clone(),
                name: m.display_name.clone(),
                context_window: Some(m.context_window),
                rank: m.rank,
                provider: provider.name.clone(),
                capabilities: vec!["embeddings"],
                free: true,
            });
        }
    }
    cards.sort_by_key(|c| c.rank);
    cards
}

pub fn route_cards(settings: &Settings) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for provider in &settings.providers {
        for m in &provider.models {
            out.push(serde_json::json!({
                "platform": provider.platform,
                "provider": provider.name,
                "model": m.id,
                "displayName": m.display_name,
                "rank": m.rank,
                "contextWindow": m.context_window,
                "kind": "chat",
            }));
        }
        for m in &provider.embedding_models {
            out.push(serde_json::json!({
                "platform": provider.platform,
                "provider": provider.name,
                "model": m.id,
                "displayName": m.display_name,
                "rank": m.rank,
                "contextWindow": m.context_window,
                "kind": "embeddings",
            }));
        }
    }
    out.sort_by(|a, b| {
        let rank_a = a["rank"].as_i64().unwrap_or(99);
        let rank_b = b["rank"].as_i64().unwrap_or(99);
        rank_a.cmp(&rank_b)
    });
    out
}
