//! Per-user settings in `%APPDATA%\ProcForge\settings.json` (never in the project folder,
//! so the OpenRouter key can't end up in a commit).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const DEFAULT_OLLAMA: &str = "http://127.0.0.1:11434";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Settings {
    pub ollama_host: String,
    /// Builder model ("qwen3:8b" or "openrouter:vendor/model"); empty = pick automatically.
    pub model: String,
    /// Picture-reading model; empty = pick an installed local vision model.
    pub vision_model: String,
    pub openrouter_key: String,
    /// Cloud models the user added from the catalogue.
    pub remote_models: Vec<String>,
    pub copilot_open: bool,
    /// Most recent first.
    pub recent_files: Vec<String>,
    /// "auto" (compact for local models), "compact" or "full".
    pub prompt_mode: String,
    /// Optional fast model for small edits; empty = use the builder for everything.
    pub fast_model: String,
    /// OpenRouter spending limit per session in USD (0 = no limit).
    pub budget_usd: f64,
    /// The MCP server inside the app (off unless the user turns it on).
    pub mcp_enabled: bool,
    pub mcp_port: u16,
    pub mcp_token: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            ollama_host: DEFAULT_OLLAMA.into(),
            model: String::new(),
            vision_model: String::new(),
            openrouter_key: String::new(),
            remote_models: vec!["openrouter:anthropic/claude-haiku-4.5".into()],
            copilot_open: true,
            recent_files: Vec::new(),
            prompt_mode: "auto".into(),
            fast_model: String::new(),
            budget_usd: 1.0,
            mcp_enabled: false,
            mcp_port: 3917,
            mcp_token: String::new(),
        }
    }
}

pub fn path() -> PathBuf {
    if let Ok(p) = std::env::var("PF_SETTINGS") {
        return PathBuf::from(p);
    }
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("ProcForge").join("settings.json")
}

impl Settings {
    pub fn load() -> Settings {
        std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let p = path();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        crate::io::write_atomic(&p, text.as_bytes()).map_err(|e| format!("could not save settings: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_tolerates_missing_fields() {
        let s: Settings = serde_json::from_str(r#"{"model":"qwen3:8b"}"#).unwrap();
        assert_eq!(s.ollama_host, DEFAULT_OLLAMA);
        assert_eq!(s.model, "qwen3:8b");
        let back: Settings = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        assert!(path().ends_with("settings.json"));
    }
}
