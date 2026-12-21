use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::vault::GPH_DIR;

pub const BOOKMARKS_FILE: &str = "bookmarks.toml";

/// Saved bookmarks (pinned notes and starred search queries) stored in `.gph/bookmarks.toml`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Bookmarks {
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub searches: Vec<String>,
}

impl Bookmarks {
    pub fn vault_path(vault_root: &Path) -> PathBuf {
        vault_root.join(GPH_DIR).join(BOOKMARKS_FILE)
    }

    pub fn load_for_vault(vault_root: &Path) -> Self {
        let path = Self::vault_path(vault_root);
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        toml::from_str(&raw).unwrap_or_default()
    }

    pub fn save_for_vault(&self, vault_root: &Path) -> Result<PathBuf> {
        let path = Self::vault_path(vault_root);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        let encoded = toml::to_string_pretty(self).context("failed to serialize bookmarks")?;
        fs::write(&path, encoded)
            .with_context(|| format!("failed to write {}", path.display()))?;
        Ok(path)
    }

    pub fn is_note_pinned(&self, rel_path: &str) -> bool {
        self.notes.iter().any(|p| p == rel_path)
    }

    /// Toggle a note's pinned state. Returns `true` if now pinned.
    pub fn toggle_note(&mut self, rel_path: &str) -> bool {
        if let Some(pos) = self.notes.iter().position(|p| p == rel_path) {
            self.notes.remove(pos);
            false
        } else {
            self.notes.push(rel_path.to_string());
            true
        }
    }

    pub fn add_search(&mut self, query: &str) {
        let q = query.trim();
        if !q.is_empty() && !self.searches.iter().any(|s| s == q) {
            self.searches.push(q.to_string());
        }
    }

    pub fn remove_search(&mut self, query: &str) {
        self.searches.retain(|s| s != query);
    }
}
