use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

pub const CONFIG_FILE: &str = "config.toml";

/// Configuration stored in `<vault>/.gph/config.toml`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct VaultConfig {
    /// Vault-relative directory where daily notes are stored.
    pub daily_dir: String,
    /// `chrono` date format string for daily note filenames (without `.md`).
    pub daily_format: String,
    /// Vault-relative directory containing reusable Markdown templates.
    pub templates_dir: String,
    /// Optional template path or stem applied when creating new daily notes.
    pub daily_template: Option<String>,
    /// Vault-relative directory where pasted/dropped media attachments are saved.
    pub attachments_dir: String,
    /// Directory names ignored when scanning the vault.
    pub ignored_dirs: Vec<String>,
}

impl Default for VaultConfig {
    fn default() -> Self {
        Self {
            daily_dir: "daily".to_string(),
            daily_format: "%Y-%m-%d".to_string(),
            templates_dir: "templates".to_string(),
            daily_template: None,
            attachments_dir: "attachments".to_string(),
            ignored_dirs: vec![
                ".git".to_string(),
                ".gph".to_string(),
                ".obsidian".to_string(),
                "node_modules".to_string(),
            ],
        }
    }
}

impl VaultConfig {
    /// Load configuration from `path`, falling back to defaults if missing.
    pub fn load_from(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read config at {}", path.display()))?;
        let cfg: Self = toml::from_str(&raw)
            .with_context(|| format!("failed to parse TOML config at {}", path.display()))?;
        Ok(cfg)
    }

    /// Save configuration as formatted TOML to `path`.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create directory {}", parent.display()))?;
        }
        let encoded = toml::to_string_pretty(self).context("failed to serialize vault config")?;
        fs::write(path, encoded)
            .with_context(|| format!("failed to write config to {}", path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn roundtrip_default_config() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let cfg = VaultConfig::default();
        cfg.save_to(&path).unwrap();
        let loaded = VaultConfig::load_from(&path).unwrap();
        assert_eq!(cfg, loaded);
    }

    #[test]
    fn missing_config_returns_default() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("nonexistent.toml");
        let loaded = VaultConfig::load_from(&path).unwrap();
        assert_eq!(loaded, VaultConfig::default());
    }
}
