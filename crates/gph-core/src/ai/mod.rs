//! Shared AI provider core for Graphene (`gph`), gated behind the `ai` Cargo feature.
//!
//! Supports both **Gemini** (cloud REST/SSE/grounding) and **Ollama** (local/offline),
//! with strict opt-in semantics, OS keychain credential resolution outside the vault,
//! privacy filtering (`ContextGuard`), and a local SQLite response cache (`AiCache`).

pub mod cache;
pub mod embeddings;
pub mod gemini;
pub mod guard;
pub mod mermaid;
pub mod ollama;
pub mod rag;
pub mod synthesis;
pub mod verify;
pub mod writing;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};

pub use cache::AiCache;
pub use gemini::GeminiClient;
pub use guard::ContextGuard;
pub use ollama::OllamaClient;

/// Available AI backends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum AiProviderKind {
    #[default]
    None,
    Gemini,
    Ollama,
}

impl AiProviderKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::None => "Disabled",
            Self::Gemini => "Gemini",
            Self::Ollama => "Ollama (Local)",
        }
    }
}

/// Logical AI tasks used for per-task provider/model routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiTask {
    Proofread,
    Rewrite,
    Summarize,
    Tag,
    FactCheck,
    Mermaid,
    Chat,
    Embed,
}

impl AiTask {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Proofread => "proofread",
            Self::Rewrite => "rewrite",
            Self::Summarize => "summarize",
            Self::Tag => "tag",
            Self::FactCheck => "fact_check",
            Self::Mermaid => "mermaid",
            Self::Chat => "chat",
            Self::Embed => "embed",
        }
    }
}

/// Per-task routing override entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TaskRoute {
    pub provider: AiProviderKind,
    pub model: Option<String>,
}

/// Global AI configuration stored outside the vault at `~/.config/gph/config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AiConfig {
    pub default_provider: AiProviderKind,
    pub gemini_fast_model: String,
    pub gemini_deep_model: String,
    pub gemini_embed_model: String,
    /// Optional fallback API key in global user config (never stored inside `<vault>/.gph/`).
    pub gemini_api_key: Option<String>,
    pub ollama_base_url: String,
    pub ollama_model: String,
    pub ollama_embed_model: String,
    pub cache_enabled: bool,
    pub grounding_default: bool,
    pub ai_ignore: Vec<String>,
    pub routes: BTreeMap<String, TaskRoute>,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            default_provider: AiProviderKind::None,
            gemini_fast_model: "gemini-2.5-flash".to_string(),
            gemini_deep_model: "gemini-2.5-pro".to_string(),
            gemini_embed_model: "text-embedding-004".to_string(),
            gemini_api_key: None,
            ollama_base_url: "http://localhost:11434".to_string(),
            ollama_model: "llama3.2".to_string(),
            ollama_embed_model: "nomic-embed-text".to_string(),
            cache_enabled: true,
            grounding_default: false,
            ai_ignore: vec!["private/**".to_string(), "secrets/**".to_string()],
            routes: BTreeMap::new(),
        }
    }
}

/// Lightweight status summary safe to expose to UI / WebView layers (never contains API keys).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiStatus {
    pub provider: AiProviderKind,
    pub configured: bool,
    pub gemini_key_present: bool,
    pub model: String,
    pub cache_enabled: bool,
    pub ollama_base_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct GlobalConfigFile {
    #[serde(default)]
    ai: AiConfig,
}

impl AiConfig {
    /// Global user configuration path (`~/.config/gph/config.toml` or platform equivalent).
    pub fn global_path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("gph").join("config.toml"))
    }

    pub fn load_global() -> Self {
        let Some(path) = Self::global_path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        toml::from_str::<GlobalConfigFile>(&raw)
            .map(|f| f.ai)
            .unwrap_or_else(|_| toml::from_str::<AiConfig>(&raw).unwrap_or_default())
    }

    pub fn save_global(&self) -> Result<PathBuf> {
        let path = Self::global_path().ok_or_else(|| anyhow!("No platform config directory"))?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let wrapped = GlobalConfigFile { ai: self.clone() };
        let body = toml::to_string_pretty(&wrapped)?;
        fs::write(&path, body)?;
        Ok(path)
    }

    /// Resolve which `(provider, model)` should execute `task`.
    pub fn route_for(&self, task: AiTask) -> (AiProviderKind, String) {
        if let Some(route) = self.routes.get(task.as_key()) {
            let model = route
                .model
                .clone()
                .unwrap_or_else(|| self.default_model_for(route.provider, task));
            return (route.provider, model);
        }
        let model = self.default_model_for(self.default_provider, task);
        (self.default_provider, model)
    }

    pub fn default_model_for(&self, provider: AiProviderKind, task: AiTask) -> String {
        match provider {
            AiProviderKind::None => String::new(),
            AiProviderKind::Gemini => match task {
                AiTask::Embed => self.gemini_embed_model.clone(),
                AiTask::FactCheck | AiTask::Chat => self.gemini_deep_model.clone(),
                _ => self.gemini_fast_model.clone(),
            },
            AiProviderKind::Ollama => match task {
                AiTask::Embed => self.ollama_embed_model.clone(),
                _ => self.ollama_model.clone(),
            },
        }
    }

    pub fn status(&self) -> AiStatus {
        let gemini_key_present = resolve_gemini_api_key(self).is_some();
        let configured = match self.default_provider {
            AiProviderKind::None => false,
            AiProviderKind::Gemini => gemini_key_present,
            AiProviderKind::Ollama => !self.ollama_base_url.trim().is_empty(),
        };
        AiStatus {
            provider: self.default_provider,
            configured,
            gemini_key_present,
            model: self.default_model_for(self.default_provider, AiTask::Chat),
            cache_enabled: self.cache_enabled,
            ollama_base_url: self.ollama_base_url.clone(),
        }
    }
}

/// A single AI generation request.
#[derive(Debug, Clone, Default)]
pub struct AiRequest {
    pub system: Option<String>,
    pub prompt: String,
    pub model: String,
    pub json_schema: Option<serde_json::Value>,
    pub enable_grounding: bool,
    pub temperature: Option<f32>,
}

/// Grounding citation returned by supported providers (e.g. Gemini Google Search grounding).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GroundingSource {
    pub title: String,
    pub url: String,
}

/// Completed AI response.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiResponse {
    pub text: String,
    pub model: String,
    pub provider: AiProviderKind,
    pub cached: bool,
    pub sources: Vec<GroundingSource>,
}

/// Common provider trait implemented by both `GeminiClient` and `OllamaClient`.
pub trait AiProvider: Send + Sync {
    fn kind(&self) -> AiProviderKind;
    fn generate(&self, req: &AiRequest) -> Result<AiResponse>;
    fn stream(&self, req: &AiRequest, on_chunk: &mut dyn FnMut(&str)) -> Result<AiResponse>;
    fn embed(&self, texts: &[String], model: &str) -> Result<Vec<Vec<f32>>>;
}

const KEYRING_SERVICE: &str = "gph-graphene";
const KEYRING_USER: &str = "gemini-api-key";

/// Resolve Gemini API key strictly outside the vault:
/// 1. `GEMINI_API_KEY` env var
/// 2. OS keychain (`keyring`)
/// 3. Global user config (`~/.config/gph/config.toml`)
pub fn resolve_gemini_api_key(cfg: &AiConfig) -> Option<String> {
    if let Ok(env_key) = std::env::var("GEMINI_API_KEY") {
        let trimmed = env_key.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
        if let Ok(pw) = entry.get_password() {
            let trimmed = pw.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    cfg.gemini_api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

/// Store the Gemini API key in the OS keychain.
pub fn store_gemini_api_key_in_keychain(api_key: &str) -> Result<()> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER)?;
    entry.set_password(api_key.trim())?;
    Ok(())
}

/// Construct the configured provider for `task`. Returns `Err` if disabled or missing credentials.
pub fn build_provider(cfg: &AiConfig, task: AiTask) -> Result<(Box<dyn AiProvider>, String)> {
    let (kind, model) = cfg.route_for(task);
    match kind {
        AiProviderKind::None => Err(anyhow!("AI is disabled. Configure Gemini or Ollama in Settings.")),
        AiProviderKind::Gemini => {
            let key = resolve_gemini_api_key(cfg)
                .ok_or_else(|| anyhow!("Missing Gemini API key (set GEMINI_API_KEY or store in OS keychain)."))?;
            Ok((Box::new(GeminiClient::new(key)), model))
        }
        AiProviderKind::Ollama => Ok((Box::new(OllamaClient::new(cfg.ollama_base_url.clone())), model)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_routing() {
        let mut cfg = AiConfig::default();
        assert_eq!(cfg.default_provider, AiProviderKind::None);
        cfg.default_provider = AiProviderKind::Gemini;
        cfg.routes.insert(
            AiTask::Proofread.as_key().to_string(),
            TaskRoute {
                provider: AiProviderKind::Ollama,
                model: Some("qwen2.5:7b".to_string()),
            },
        );
        let (p, m) = cfg.route_for(AiTask::Proofread);
        assert_eq!(p, AiProviderKind::Ollama);
        assert_eq!(m, "qwen2.5:7b");

        let (p2, m2) = cfg.route_for(AiTask::FactCheck);
        assert_eq!(p2, AiProviderKind::Gemini);
        assert_eq!(m2, cfg.gemini_deep_model);

        let toml_str = toml::to_string_pretty(&GlobalConfigFile { ai: cfg.clone() }).unwrap();
        let parsed: GlobalConfigFile = toml::from_str(&toml_str).unwrap();
        assert_eq!(parsed.ai.default_provider, AiProviderKind::Gemini);
        assert_eq!(parsed.ai.routes.len(), 1);
    }

    #[test]
    fn resolve_key_prefers_global_config_fallback() {
        if std::env::var("GEMINI_API_KEY").is_ok() {
            return;
        }
        let cfg = AiConfig {
            gemini_api_key: Some("test-fallback-key".to_string()),
            ..Default::default()
        };
        let resolved = resolve_gemini_api_key(&cfg);
        assert!(resolved.is_some());
    }
}
