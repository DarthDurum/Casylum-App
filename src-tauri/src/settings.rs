//! Non-secret app settings, stored as JSON in the app config directory.
//! API keys never live here: see `keys.rs`.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum PermissionMode {
    /// Ask before every edit and command.
    #[default]
    Ask,
    /// Apply file edits automatically, ask before commands.
    AutoEdit,
    /// Never ask.
    FullAuto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub provider: String,
    pub model: String,
    pub permission_mode: PermissionMode,
    /// "dark", "light" or "system".
    pub theme: String,
    /// Colour theme id; each has a dark and a light variant.
    pub palette: String,
    /// How hard the model thinks: "off", "low", "medium", "high", "xhigh" or "max".
    /// Each provider maps it to what its API takes.
    pub thinking: String,
    pub ollama_base_url: String,
    pub custom_base_url: String,
    pub lmstudio_base_url: String,
    /// Base URLs the user set for other providers whose address can change
    /// (local servers, account-specific endpoints), by provider id.
    pub provider_urls: BTreeMap<String, String>,
    pub recent_projects: Vec<String>,
    /// Skills switched off, as "<scope>:<name>".
    pub disabled_skills: Vec<String>,
    /// Download updates in the background and install them on quit.
    pub auto_update: bool,
    /// Models hidden from the model picker, as "<provider>:<model>".
    pub disabled_models: Vec<String>,
    /// OpenAI-compatible endpoints the user added and named.
    pub custom_providers: Vec<CustomProvider>,
    /// Token saving, for Claude models. Cache the whole conversation, not
    /// only the system prompt, so each turn rereads it at the cache price.
    pub prompt_cache: bool,
    /// Minutes to keep a chat's cache warm after a reply (0 = off), by
    /// resending the last request with `max_tokens: 0` just before it expires.
    pub cache_keepalive_min: u32,
    /// What to do when a chat grows long: "off", "clear_tools" (drop old
    /// tool output on the server) or "compact" (summarize older turns).
    pub long_context: String,
    /// Input tokens at which `long_context` kicks in (50,000 at least).
    pub long_context_at: u32,
    /// Chat text size: "small", "default", "large" or "larger".
    pub chat_text: String,
    /// Have the model go on by itself when a reply hits its output limit.
    pub auto_continue: bool,
}

/// A user-added OpenAI-compatible provider. Its key lives in the keychain
/// under `id`, like any other provider's.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct CustomProvider {
    /// Stable id, "custom-<something>". Never shown.
    pub id: String,
    pub name: String,
    pub base_url: String,
    /// Model ids to offer when the endpoint can't list its models.
    pub models: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            provider: "anthropic".into(),
            model: "claude-opus-5-5".into(),
            permission_mode: PermissionMode::Ask,
            theme: "dark".into(),
            palette: "casylum".into(),
            thinking: "high".into(),
            ollama_base_url: "http://localhost:11434/v1".into(),
            custom_base_url: String::new(),
            lmstudio_base_url: "http://localhost:1234/v1".into(),
            provider_urls: BTreeMap::new(),
            recent_projects: vec![],
            disabled_skills: vec![],
            auto_update: true,
            disabled_models: vec![],
            custom_providers: vec![],
            prompt_cache: true,
            cache_keepalive_min: 15,
            long_context: "off".into(),
            long_context_at: 150_000,
            chat_text: "default".into(),
            auto_continue: true,
        }
    }
}

impl Settings {
    /// A user-set base URL by its settings field name.
    /// The address the user set for provider `id`, stored in `field`.
    pub fn base_url(&self, id: &str, field: &str) -> String {
        match field {
            "provider_urls" => self.provider_urls.get(id).cloned().unwrap_or_default(),
            "ollama_base_url" => self.ollama_base_url.clone(),
            "lmstudio_base_url" => self.lmstudio_base_url.clone(),
            "custom_base_url" => self.custom_base_url.clone(),
            _ => String::new(),
        }
    }
}

pub fn data_dir() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join("casylum");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn path() -> PathBuf {
    data_dir().join("settings.json")
}

pub fn load() -> Settings {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(s: &Settings) -> anyhow::Result<()> {
    let tmp = path().with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(s)?)?;
    std::fs::rename(tmp, path())?;
    Ok(())
}
