use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

pub const THEME_TOML_FILE: &str = "theme.toml";
pub const THEME_JSON_FILE: &str = "theme.json";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

/// Color token palette (all values are `#RRGGBB` hex strings).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ThemePalette {
    pub ribbon_bg: String,
    pub bg: String,
    pub bg_elev: String,
    pub bg_hover: String,
    pub bg_active: String,
    pub border: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    pub accent_bright: String,
    pub tag: String,
    pub hl_keyword: String,
    pub hl_string: String,
    pub hl_comment: String,
    pub hl_number: String,
    pub hl_fn: String,
    pub hl_type: String,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self::obsidian_dark()
    }
}

impl ThemePalette {
    pub fn obsidian_dark() -> Self {
        Self {
            ribbon_bg: "#141417".into(),
            bg: "#1e1e22".into(),
            bg_elev: "#18181b".into(),
            bg_hover: "#27272d".into(),
            bg_active: "#2e2545".into(),
            border: "#2c2c34".into(),
            text: "#e8e8ee".into(),
            muted: "#8e8e9e".into(),
            accent: "#8b5cf6".into(),
            accent_bright: "#a78bfa".into(),
            tag: "#a78bfa".into(),
            hl_keyword: "#c084fc".into(),
            hl_string: "#86efac".into(),
            hl_comment: "#6b7280".into(),
            hl_number: "#fbbf24".into(),
            hl_fn: "#60a5fa".into(),
            hl_type: "#2dd4bf".into(),
        }
    }

    pub fn paper_light() -> Self {
        Self {
            ribbon_bg: "#ececf1".into(),
            bg: "#ffffff".into(),
            bg_elev: "#f5f5f7".into(),
            bg_hover: "#e7e7ee".into(),
            bg_active: "#ede9fe".into(),
            border: "#dcdce4".into(),
            text: "#1c1c24".into(),
            muted: "#626273".into(),
            accent: "#6d28d9".into(),
            accent_bright: "#7c3aed".into(),
            tag: "#6d28d9".into(),
            hl_keyword: "#7c3aed".into(),
            hl_string: "#15803d".into(),
            hl_comment: "#64748b".into(),
            hl_number: "#b45309".into(),
            hl_fn: "#1d4ed8".into(),
            hl_type: "#0f766e".into(),
        }
    }

    pub fn nord_dark() -> Self {
        Self {
            ribbon_bg: "#242933".into(),
            bg: "#2e3440".into(),
            bg_elev: "#272c36".into(),
            bg_hover: "#3b4252".into(),
            bg_active: "#434c5e".into(),
            border: "#3b4252".into(),
            text: "#eceff4".into(),
            muted: "#9aa5b8".into(),
            accent: "#88c0d0".into(),
            accent_bright: "#8fbcbb".into(),
            tag: "#b48ead".into(),
            hl_keyword: "#81a1c1".into(),
            hl_string: "#a3be8c".into(),
            hl_comment: "#616e88".into(),
            hl_number: "#b48ead".into(),
            hl_fn: "#88c0d0".into(),
            hl_type: "#ebcb8b".into(),
        }
    }

    pub fn catppuccin_mocha() -> Self {
        Self {
            ribbon_bg: "#11111b".into(),
            bg: "#1e1e2e".into(),
            bg_elev: "#181825".into(),
            bg_hover: "#313244".into(),
            bg_active: "#45475a".into(),
            border: "#313244".into(),
            text: "#cdd6f4".into(),
            muted: "#9399b2".into(),
            accent: "#cba6f7".into(),
            accent_bright: "#b4befe".into(),
            tag: "#f5c2e7".into(),
            hl_keyword: "#cba6f7".into(),
            hl_string: "#a6e3a1".into(),
            hl_comment: "#6c7086".into(),
            hl_number: "#fab387".into(),
            hl_fn: "#89b4fa".into(),
            hl_type: "#f9e2af".into(),
        }
    }
}

/// Shared typography & geometry configuration stored inside `theme.toml` / `theme.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ThemeTypography {
    pub font_sans: String,
    pub font_mono: String,
    pub font_size: f32,
    pub line_height: f32,
    pub border_radius: f32,
}

impl Default for ThemeTypography {
    fn default() -> Self {
        Self {
            font_sans: "-apple-system, BlinkMacSystemFont, \"Inter\", \"Segoe UI\", \"Noto Sans Arabic\", sans-serif".into(),
            font_mono: "Menlo, ui-monospace, \"SF Mono\", \"JetBrains Mono\", monospace".into(),
            font_size: 14.0,
            line_height: 1.7,
            border_radius: 8.0,
        }
    }
}

/// Portable theme configuration shared by `gph`, `gph-gui`, and `gph-gpui`.
/// Stored at `<vault>/.gph/theme.toml` (or `.gph/theme.json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ThemeConfig {
    pub name: String,
    pub mode: ThemeMode,
    pub dark: ThemePalette,
    pub light: ThemePalette,
    pub typography: ThemeTypography,
}

impl Default for ThemeConfig {
    fn default() -> Self {
        Self {
            name: "Obsidian".into(),
            mode: ThemeMode::Dark,
            dark: ThemePalette::obsidian_dark(),
            light: ThemePalette::paper_light(),
            typography: ThemeTypography::default(),
        }
    }
}

impl ThemeConfig {
    /// Available built-in theme preset names.
    pub fn preset_names() -> &'static [&'static str] {
        &["obsidian", "paper", "nord", "catppuccin"]
    }

    /// Build a `ThemeConfig` from a named preset.
    pub fn from_preset(name: &str) -> Result<Self> {
        let mut cfg = Self::default();
        match name.trim().to_ascii_lowercase().as_str() {
            "obsidian" | "default" => {
                cfg.name = "Obsidian".into();
                cfg.mode = ThemeMode::Dark;
                cfg.dark = ThemePalette::obsidian_dark();
            }
            "paper" | "light" => {
                cfg.name = "Paper Light".into();
                cfg.mode = ThemeMode::Light;
                cfg.light = ThemePalette::paper_light();
            }
            "nord" => {
                cfg.name = "Nord".into();
                cfg.mode = ThemeMode::Dark;
                cfg.dark = ThemePalette::nord_dark();
            }
            "catppuccin" | "mocha" => {
                cfg.name = "Catppuccin Mocha".into();
                cfg.mode = ThemeMode::Dark;
                cfg.dark = ThemePalette::catppuccin_mocha();
            }
            other => bail!("unknown theme preset: {other} (available: obsidian, paper, nord, catppuccin)"),
        }
        Ok(cfg)
    }

    /// Return the currently active palette according to `self.mode`.
    pub fn active_palette(&self) -> &ThemePalette {
        match self.mode {
            ThemeMode::Dark => &self.dark,
            ThemeMode::Light => &self.light,
        }
    }

    /// Load a theme config from a `.toml` or `.json` file.
    pub fn load_from(path: &Path) -> Result<Self> {
        let raw = fs::read_to_string(path)
            .with_context(|| format!("failed to read theme file {}", path.display()))?;
        let is_json = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("json"))
            .unwrap_or(false);
        if is_json {
            serde_json::from_str(&raw)
                .with_context(|| format!("failed to parse JSON theme {}", path.display()))
        } else {
            toml::from_str(&raw)
                .with_context(|| format!("failed to parse TOML theme {}", path.display()))
        }
    }

    /// Save this theme config as `.json` or `.toml` depending on file extension.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create directory {}", parent.display()))?;
        }
        let is_json = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("json"))
            .unwrap_or(false);
        let encoded = if is_json {
            serde_json::to_string_pretty(self).context("failed to serialize theme JSON")?
        } else {
            toml::to_string_pretty(self).context("failed to serialize theme TOML")?
        };
        fs::write(path, encoded)
            .with_context(|| format!("failed to write theme file {}", path.display()))?;
        Ok(())
    }

    /// Load `<vault>/.gph/theme.toml`, falling back to `<vault>/.gph/theme.json`, then default.
    pub fn load_for_vault(vault_root: &Path) -> Self {
        let toml_path = vault_root.join(".gph").join(THEME_TOML_FILE);
        if toml_path.is_file() {
            if let Ok(cfg) = Self::load_from(&toml_path) {
                return cfg;
            }
        }
        let json_path = vault_root.join(".gph").join(THEME_JSON_FILE);
        if json_path.is_file() {
            if let Ok(cfg) = Self::load_from(&json_path) {
                return cfg;
            }
        }
        Self::default()
    }

    /// Default path where UI settings save the vault theme (`<vault>/.gph/theme.toml`).
    pub fn vault_theme_path(vault_root: &Path) -> PathBuf {
        vault_root.join(".gph").join(THEME_TOML_FILE)
    }

    /// Directory containing user-created custom presets (`<vault>/.gph/themes/`).
    pub fn custom_presets_dir(vault_root: &Path) -> PathBuf {
        vault_root.join(".gph").join("themes")
    }

    /// List built-in presets plus any custom presets saved in `<vault>/.gph/themes/`.
    pub fn list_all_presets(vault_root: &Path) -> Vec<String> {
        let mut names: Vec<String> = Self::preset_names()
            .iter()
            .map(|s| s.to_string())
            .collect();
        let dir = Self::custom_presets_dir(vault_root);
        if let Ok(entries) = fs::read_dir(dir) {
            let mut custom = Vec::new();
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase());
                if matches!(ext.as_deref(), Some("toml") | Some("json")) {
                    if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                        let s = stem.to_string();
                        if !names.iter().any(|n| n.eq_ignore_ascii_case(&s)) {
                            custom.push(s);
                        }
                    }
                }
            }
            custom.sort();
            names.extend(custom);
        }
        names
    }

    /// Load a built-in preset by name, or a custom preset from `<vault>/.gph/themes/<name>.toml|json`.
    pub fn load_preset(vault_root: &Path, name: &str) -> Result<Self> {
        if let Ok(builtin) = Self::from_preset(name) {
            return Ok(builtin);
        }
        let slug = crate::vault::sanitize_filename(name);
        let dir = Self::custom_presets_dir(vault_root);
        let toml_path = dir.join(format!("{slug}.toml"));
        if toml_path.is_file() {
            return Self::load_from(&toml_path);
        }
        let json_path = dir.join(format!("{slug}.json"));
        if json_path.is_file() {
            return Self::load_from(&json_path);
        }
        bail!("preset not found: {name}");
    }

    /// Save this configuration as a reusable named preset under `<vault>/.gph/themes/<slug>.toml`
    /// and activate it at `<vault>/.gph/theme.toml`.
    pub fn save_as_preset(&self, vault_root: &Path, preset_name: &str) -> Result<PathBuf> {
        let trimmed = preset_name.trim();
        if trimmed.is_empty() {
            bail!("preset name cannot be empty");
        }
        let slug = crate::vault::sanitize_filename(trimmed)
            .to_ascii_lowercase()
            .replace(' ', "-");
        let mut copy = self.clone();
        copy.name = trimmed.to_string();
        let preset_path = Self::custom_presets_dir(vault_root).join(format!("{slug}.toml"));
        copy.save_to(&preset_path)?;
        copy.save_to(&Self::vault_theme_path(vault_root))?;
        Ok(preset_path)
    }
}

/// Parse a `#RRGGBB` or `RRGGBB` hex color string into `0xRRGGBB`.
pub fn parse_hex_color(raw: &str) -> Option<u32> {
    let cleaned = raw.trim().trim_start_matches('#');
    if cleaned.len() != 6 {
        return None;
    }
    u32::from_str_radix(cleaned, 16).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn roundtrip_toml_and_json_themes() {
        let dir = tempdir().unwrap();
        let cfg = ThemeConfig::from_preset("catppuccin").unwrap();

        let toml_path = dir.path().join("theme.toml");
        cfg.save_to(&toml_path).unwrap();
        let loaded_toml = ThemeConfig::load_from(&toml_path).unwrap();
        assert_eq!(loaded_toml.name, "Catppuccin Mocha");
        assert_eq!(loaded_toml.dark.accent, cfg.dark.accent);

        let json_path = dir.path().join("theme.json");
        cfg.save_to(&json_path).unwrap();
        let loaded_json = ThemeConfig::load_from(&json_path).unwrap();
        assert_eq!(loaded_json.dark.bg, cfg.dark.bg);
    }

    #[test]
    fn parses_hex_colors_and_rejects_invalid() {
        assert_eq!(parse_hex_color("#8b5cf6"), Some(0x8b5cf6));
        assert_eq!(parse_hex_color("FFFFFF"), Some(0xffffff));
        assert_eq!(parse_hex_color("#fff"), None);
        assert_eq!(parse_hex_color("not-hex"), None);
    }

    #[test]
    fn saves_lists_and_loads_custom_preset() {
        let dir = tempdir().unwrap();
        let mut cfg = ThemeConfig::default();
        cfg.typography.border_radius = 12.0;
        cfg.dark.accent = "#ff5577".into();

        let saved = cfg.save_as_preset(dir.path(), "My Sunset").unwrap();
        assert!(saved.is_file());

        let presets = ThemeConfig::list_all_presets(dir.path());
        assert!(presets.contains(&"my-sunset".to_string()));

        let loaded = ThemeConfig::load_preset(dir.path(), "my-sunset").unwrap();
        assert_eq!(loaded.name, "My Sunset");
        assert_eq!(loaded.typography.border_radius, 12.0);
        assert_eq!(loaded.dark.accent, "#ff5577");
    }
}
