use std::fs;
use std::path::{Component, Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{bail, Context, Result};
use chrono::{Local, NaiveDate};
use serde::{Deserialize, Serialize};
use walkdir::WalkDir;

use crate::config::{VaultConfig, CONFIG_FILE};
use crate::outline::rewrite_tag_in_markdown;
use crate::parser::rewrite_wiki_links;

pub const GPH_DIR: &str = ".gph";

/// Per-file summary of rewritten `[[wiki-links]]`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RefactorFileChange {
    pub path: String,
    pub replacements: usize,
}

/// Summary report returned by `Vault::refactor_links` and `Vault::rename_note_with_links`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RefactorReport {
    pub old_path: String,
    pub new_path: String,
    pub total_replacements: usize,
    pub files: Vec<RefactorFileChange>,
}

/// Basic filesystem metadata for a Markdown note in a vault.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NoteFile {
    /// Vault-relative path normalized with forward slashes (e.g. `daily/2026-12-21.md`).
    pub path: String,
    pub size_bytes: u64,
    pub modified_unix: i64,
}

/// Handle to a local-first Graphene Markdown vault.
#[derive(Debug, Clone)]
pub struct Vault {
    root: PathBuf,
    config: VaultConfig,
}

impl Vault {
    /// Initialize a new vault at `path`, creating `.gph/config.toml` if absent.
    /// Existing `.md` files are never modified.
    pub fn init(path: impl AsRef<Path>) -> Result<Self> {
        let root = path.as_ref();
        fs::create_dir_all(root)
            .with_context(|| format!("failed to create vault directory {}", root.display()))?;
        let canonical = root
            .canonicalize()
            .with_context(|| format!("failed to canonicalize {}", root.display()))?;

        let meta_dir = canonical.join(GPH_DIR);
        fs::create_dir_all(&meta_dir)
            .with_context(|| format!("failed to create {}", meta_dir.display()))?;

        let cfg_path = meta_dir.join(CONFIG_FILE);
        let config = if cfg_path.exists() {
            VaultConfig::load_from(&cfg_path)?
        } else {
            let cfg = VaultConfig::default();
            cfg.save_to(&cfg_path)?;
            cfg
        };

        let gitignore_path = canonical.join(".gitignore");
        if !gitignore_path.exists() {
            let _ = fs::write(&gitignore_path, ".gph/index.db*\n");
        }

        Ok(Self {
            root: canonical,
            config,
        })
    }

    /// Open an existing vault directory (must exist).
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let root = path.as_ref();
        if !root.is_dir() {
            bail!("vault directory does not exist: {}", root.display());
        }
        let canonical = root
            .canonicalize()
            .with_context(|| format!("failed to canonicalize {}", root.display()))?;
        let cfg_path = canonical.join(GPH_DIR).join(CONFIG_FILE);
        let config = VaultConfig::load_from(&cfg_path)?;
        Ok(Self {
            root: canonical,
            config,
        })
    }

    /// Discover the nearest enclosing vault by walking up parent directories looking for `.gph/`.
    pub fn discover(start: impl AsRef<Path>) -> Result<Self> {
        let start_path = start.as_ref();
        let mut current = if start_path.is_file() {
            start_path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| start_path.to_path_buf())
        } else {
            start_path.to_path_buf()
        };

        current = current
            .canonicalize()
            .with_context(|| format!("failed to canonicalize {}", current.display()))?;

        loop {
            if current.join(GPH_DIR).is_dir() {
                return Self::open(&current);
            }
            if !current.pop() {
                bail!(
                    "no Graphene vault (.gph/) found starting from {}",
                    start_path.display()
                );
            }
        }
    }

    /// Root directory of the vault.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Path to the `.gph/` metadata directory inside the vault.
    pub fn meta_dir(&self) -> PathBuf {
        self.root.join(GPH_DIR)
    }

    /// Path to the SQLite index file inside `.gph/index.db`.
    pub fn index_db_path(&self) -> PathBuf {
        self.meta_dir().join("index.db")
    }

    /// Loaded vault configuration.
    pub fn config(&self) -> &VaultConfig {
        &self.config
    }

    /// Safely resolve a vault-relative path, rejecting directory traversal.
    pub fn resolve_path(&self, rel_path: &str) -> Result<PathBuf> {
        let normalized = rel_path.replace('\\', "/");
        let p = Path::new(&normalized);
        if p.is_absolute() {
            bail!("absolute paths are not allowed inside vault: {rel_path}");
        }
        let mut out = self.root.clone();
        for comp in p.components() {
            match comp {
                Component::Normal(seg) => out.push(seg),
                Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    bail!("path escapes vault root: {rel_path}");
                }
            }
        }
        Ok(out)
    }

    /// Recursively list all `.md` files in the vault, sorted by normalized relative path.
    pub fn scan_notes(&self) -> Result<Vec<NoteFile>> {
        let ignored = &self.config.ignored_dirs;
        let mut notes = Vec::new();

        let walker = WalkDir::new(&self.root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                if entry.depth() == 0 {
                    return true;
                }
                if entry.file_type().is_dir() {
                    let name = entry.file_name().to_string_lossy();
                    return !ignored.iter().any(|d| d == name.as_ref());
                }
                true
            });

        for entry in walker {
            let entry = entry.with_context(|| "error while scanning vault directory")?;
            if !entry.file_type().is_file() {
                continue;
            }
            let ext = entry
                .path()
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_ascii_lowercase());
            if ext.as_deref() != Some("md") {
                continue;
            }

            let rel = entry
                .path()
                .strip_prefix(&self.root)
                .with_context(|| format!("failed to strip vault root from {}", entry.path().display()))?;
            let rel_str = normalize_rel_path(rel);
            let meta = entry
                .metadata()
                .with_context(|| format!("failed to read metadata for {}", entry.path().display()))?;
            let modified_unix = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);

            notes.push(NoteFile {
                path: rel_str,
                size_bytes: meta.len(),
                modified_unix,
            });
        }

        notes.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(notes)
    }

    /// Recursively list all `.canvas` JSON Canvas v1.0 files in the vault.
    pub fn scan_canvases(&self) -> Result<Vec<NoteFile>> {
        let ignored = &self.config.ignored_dirs;
        let mut out = Vec::new();
        let walker = WalkDir::new(&self.root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| {
                if entry.depth() == 0 {
                    return true;
                }
                if entry.file_type().is_dir() {
                    let name = entry.file_name().to_string_lossy();
                    return !ignored.iter().any(|d| d == name.as_ref());
                }
                true
            });
        for entry in walker.flatten() {
            if !entry.file_type().is_file() {
                continue;
            }
            let is_canvas = entry
                .path()
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("canvas"));
            if !is_canvas {
                continue;
            }
            if let Ok(rel) = entry.path().strip_prefix(&self.root) {
                let meta = entry.metadata().ok();
                out.push(NoteFile {
                    path: normalize_rel_path(rel),
                    size_bytes: meta.as_ref().map_or(0, |m| m.len()),
                    modified_unix: meta
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |d| d.as_secs() as i64),
                });
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }

    /// Read a note's raw UTF-8 contents.
    pub fn read_note(&self, rel_path: &str) -> Result<String> {
        let abs = self.resolve_path(rel_path)?;
        fs::read_to_string(&abs)
            .with_context(|| format!("failed to read note {}", abs.display()))
    }

    /// Write raw UTF-8 content to a vault-relative note path, creating parent directories if needed.
    pub fn write_note(&self, rel_path: &str, content: &str) -> Result<()> {
        let abs = self.resolve_path(rel_path)?;
        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create directory {}", parent.display()))?;
        }
        fs::write(&abs, content)
            .with_context(|| format!("failed to write note {}", abs.display()))?;
        Ok(())
    }

    /// Create a new note from `title` in the vault root with a clean H1 heading.
    /// Returns the vault-relative path. Errors if the target file already exists.
    pub fn create_note(&self, title: &str) -> Result<String> {
        self.create_note_in("", title)
    }

    /// Create a new note from `title` inside `folder` (empty string for vault root).
    /// Returns the vault-relative path. Errors if the target file already exists.
    pub fn create_note_in(&self, folder: &str, title: &str) -> Result<String> {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            bail!("note title cannot be empty");
        }
        let stem = sanitize_filename(trimmed);
        let dir = folder.trim().replace('\\', "/");
        let dir = dir.trim_matches('/');
        let rel_path = if dir.is_empty() {
            format!("{stem}.md")
        } else {
            format!("{dir}/{stem}.md")
        };
        let abs = self.resolve_path(&rel_path)?;
        if abs.exists() {
            bail!("note already exists: {rel_path}");
        }
        let content = format!("# {trimmed}\n\n");
        self.write_note(&rel_path, &content)?;
        Ok(rel_path)
    }

    /// Safely rename or move a note within the vault, preventing overwrites and path escapes.
    /// Automatically appends `.md` to `new_path` if missing.
    pub fn rename_note(&self, old_path: &str, new_path: &str) -> Result<String> {
        let old_abs = self.resolve_path(old_path)?;
        if !old_abs.is_file() {
            bail!("note does not exist: {old_path}");
        }
        let mut target = new_path.trim().replace('\\', "/");
        if target.is_empty() {
            bail!("destination path cannot be empty");
        }
        if !target.to_ascii_lowercase().ends_with(".md") {
            target.push_str(".md");
        }
        let new_abs = self.resolve_path(&target)?;
        if new_abs == old_abs {
            return Ok(normalize_rel_path(old_abs.strip_prefix(&self.root)?));
        }
        if new_abs.exists() {
            bail!("destination note already exists: {target}");
        }
        if let Some(parent) = new_abs.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create directory {}", parent.display()))?;
        }
        fs::rename(&old_abs, &new_abs).with_context(|| {
            format!("failed to rename {} to {}", old_abs.display(), new_abs.display())
        })?;
        Ok(normalize_rel_path(new_abs.strip_prefix(&self.root)?))
    }

    /// Rename/move a note and automatically rewrite matching `[[wiki-links]]` across the vault.
    /// When `dry_run` is `true`, no files are renamed or modified — only the planned report is returned.
    pub fn rename_note_with_links(
        &self,
        old_path: &str,
        new_path: &str,
        dry_run: bool,
    ) -> Result<(String, RefactorReport)> {
        let mut target = new_path.trim().replace('\\', "/");
        if target.is_empty() {
            bail!("destination path cannot be empty");
        }
        if !target.to_ascii_lowercase().ends_with(".md") {
            target.push_str(".md");
        }
        let final_path = if dry_run {
            let old_abs = self.resolve_path(old_path)?;
            if !old_abs.is_file() {
                bail!("note does not exist: {old_path}");
            }
            let _ = self.resolve_path(&target)?;
            target
        } else {
            self.rename_note(old_path, &target)?
        };
        let report = self.refactor_links(old_path, &final_path, dry_run)?;
        Ok((final_path, report))
    }

    /// Rewrite matching `[[wiki-links]]` from `old_path` to `new_path` across all vault notes.
    pub fn refactor_links(
        &self,
        old_path: &str,
        new_path: &str,
        dry_run: bool,
    ) -> Result<RefactorReport> {
        let notes = self.scan_notes()?;
        let mut files = Vec::new();
        let mut total_replacements = 0usize;

        for note in notes {
            let raw = self.read_note(&note.path)?;
            let (updated, count) = rewrite_wiki_links(&raw, old_path, new_path);
            if count > 0 {
                if !dry_run {
                    self.write_note(&note.path, &updated)?;
                }
                total_replacements += count;
                files.push(RefactorFileChange {
                    path: note.path,
                    replacements: count,
                });
            }
        }

        Ok(RefactorReport {
            old_path: old_path.replace('\\', "/"),
            new_path: new_path.replace('\\', "/"),
            total_replacements,
            files,
        })
    }

    /// Rename inline `#old_tag` (and nested `#old_tag/...` children) across all vault notes.
    pub fn rename_tag(
        &self,
        old_tag: &str,
        new_tag: &str,
        dry_run: bool,
    ) -> Result<RefactorReport> {
        let notes = self.scan_notes()?;
        let mut files = Vec::new();
        let mut total_replacements = 0usize;

        for note in notes {
            let raw = self.read_note(&note.path)?;
            let (updated, count) = rewrite_tag_in_markdown(&raw, old_tag, new_tag);
            if count > 0 {
                if !dry_run {
                    self.write_note(&note.path, &updated)?;
                }
                total_replacements += count;
                files.push(RefactorFileChange {
                    path: note.path,
                    replacements: count,
                });
            }
        }

        Ok(RefactorReport {
            old_path: old_tag.to_string(),
            new_path: new_tag.to_string(),
            total_replacements,
            files,
        })
    }

    /// Save binary attachment bytes into `attachments_dir`, deduplicating the filename if needed.
    /// Returns the vault-relative path (e.g. `attachments/screenshot-1.png`).
    pub fn save_attachment(&self, bytes: &[u8], suggested_name: &str) -> Result<String> {
        let dir_rel = self.config.attachments_dir.trim_matches('/');
        let raw_name = Path::new(suggested_name)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("attachment.bin");
        let stem = Path::new(raw_name)
            .file_stem()
            .and_then(|s| s.to_str())
            .map(sanitize_filename)
            .unwrap_or_else(|| "attachment".to_string());
        let ext = Path::new(raw_name)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("");

        let make_rel = |suffix: Option<usize>| -> String {
            let fname = match (suffix, ext.is_empty()) {
                (None, true) => stem.clone(),
                (None, false) => format!("{stem}.{ext}"),
                (Some(n), true) => format!("{stem}-{n}"),
                (Some(n), false) => format!("{stem}-{n}.{ext}"),
            };
            if dir_rel.is_empty() {
                fname
            } else {
                format!("{dir_rel}/{fname}")
            }
        };

        let mut rel = make_rel(None);
        let mut n = 1usize;
        while self.resolve_path(&rel)?.exists() {
            rel = make_rel(Some(n));
            n += 1;
        }
        let abs = self.resolve_path(&rel)?;
        if let Some(parent) = abs.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        fs::write(&abs, bytes)
            .with_context(|| format!("failed to write attachment {}", abs.display()))?;
        Ok(rel)
    }

    /// Delete a note inside the vault. Errors if it does not exist.
    pub fn delete_note(&self, rel_path: &str) -> Result<()> {
        let abs = self.resolve_path(rel_path)?;
        if !abs.is_file() {
            bail!("note does not exist: {rel_path}");
        }
        fs::remove_file(&abs).with_context(|| format!("failed to delete {}", abs.display()))?;
        Ok(())
    }

    /// Return the vault-relative path for a daily note on `date`.
    pub fn daily_note_path(&self, date: NaiveDate) -> String {
        let stem = date.format(&self.config.daily_format).to_string();
        let dir = self.config.daily_dir.trim_matches('/');
        if dir.is_empty() {
            format!("{stem}.md")
        } else {
            format!("{dir}/{stem}.md")
        }
    }

    /// Ensure today's (or the specified date's) daily note exists, creating it if needed.
    /// Returns `(rel_path, created)`.
    pub fn ensure_daily_note(&self, date: Option<NaiveDate>) -> Result<(String, bool)> {
        let target_date = date.unwrap_or_else(|| Local::now().date_naive());
        let rel_path = self.daily_note_path(target_date);
        let abs = self.resolve_path(&rel_path)?;
        if abs.exists() {
            return Ok((rel_path, false));
        }
        let heading = target_date.format(&self.config.daily_format).to_string();
        let content = self
            .config
            .daily_template
            .as_deref()
            .and_then(|tpl| crate::templates::load_and_render_template(self, tpl, &heading).ok())
            .unwrap_or_else(|| format!("# {heading}\n\n"));
        self.write_note(&rel_path, &content)?;
        Ok((rel_path, true))
    }
}

/// Normalize a relative filesystem path to forward slashes.
pub fn normalize_rel_path(path: &Path) -> String {
    let mut parts = Vec::new();
    for comp in path.components() {
        if let Component::Normal(s) = comp {
            parts.push(s.to_string_lossy().into_owned());
        }
    }
    parts.join("/")
}

/// Sanitize a note title into a safe cross-platform filename stem, preserving Unicode (Arabic, etc.).
pub fn sanitize_filename(title: &str) -> String {
    let mut out = String::with_capacity(title.len());
    for ch in title.trim().chars() {
        if matches!(ch, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control() {
            out.push('-');
        } else {
            out.push(ch);
        }
    }
    let cleaned = out.trim().trim_matches('.').trim().to_string();
    if cleaned.is_empty() {
        "untitled".to_string()
    } else {
        cleaned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn init_and_discover_from_nested_dir() {
        let dir = tempdir().unwrap();
        let vault = Vault::init(dir.path()).unwrap();
        let nested = dir.path().join("projects").join("sub");
        fs::create_dir_all(&nested).unwrap();

        let discovered = Vault::discover(&nested).unwrap();
        assert_eq!(discovered.root(), vault.root());
        assert!(vault.meta_dir().join("config.toml").exists());
    }

    #[test]
    fn scan_ignores_gph_and_git_dirs() {
        let dir = tempdir().unwrap();
        let vault = Vault::init(dir.path()).unwrap();
        vault.write_note("hello.md", "# Hello\n").unwrap();
        vault.write_note("folder/nested.md", "# Nested\n").unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".git/README.md"), "ignored").unwrap();
        fs::write(dir.path().join(".gph/internal.md"), "ignored").unwrap();

        let files = vault.scan_notes().unwrap();
        let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, vec!["folder/nested.md", "hello.md"]);
    }

    #[test]
    fn unicode_and_arabic_note_creation() {
        let dir = tempdir().unwrap();
        let vault = Vault::init(dir.path()).unwrap();
        let rel = vault.create_note("ملاحظة اليوم 🚀").unwrap();
        assert_eq!(rel, "ملاحظة اليوم 🚀.md");
        let content = vault.read_note(&rel).unwrap();
        assert!(content.contains("ملاحظة اليوم 🚀"));
    }

    #[test]
    fn traversal_path_is_rejected() {
        let dir = tempdir().unwrap();
        let vault = Vault::init(dir.path()).unwrap();
        assert!(vault.resolve_path("../escape.md").is_err());
        assert!(vault.resolve_path("/etc/passwd").is_err());
    }

    #[test]
    fn daily_note_is_idempotent() {
        let dir = tempdir().unwrap();
        let vault = Vault::init(dir.path()).unwrap();
        let date = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        let (path1, created1) = vault.ensure_daily_note(Some(date)).unwrap();
        let (path2, created2) = vault.ensure_daily_note(Some(date)).unwrap();
        assert_eq!(path1, "daily/2026-12-21.md");
        assert_eq!(path1, path2);
        assert!(created1);
        assert!(!created2);
    }

    #[test]
    fn create_in_rename_and_delete_note() {
        let dir = tempdir().unwrap();
        let vault = Vault::init(dir.path()).unwrap();
        let created = vault.create_note_in("projects/app", "Roadmap").unwrap();
        assert_eq!(created, "projects/app/Roadmap.md");

        let renamed = vault.rename_note(&created, "archive/Old Roadmap").unwrap();
        assert_eq!(renamed, "archive/Old Roadmap.md");
        assert!(vault.read_note(&renamed).unwrap().contains("Roadmap"));
        assert!(vault.resolve_path(&created).unwrap().exists() == false);

        assert!(vault.rename_note(&renamed, "../escape").is_err());

        vault.delete_note(&renamed).unwrap();
        assert!(!vault.resolve_path(&renamed).unwrap().exists());
    }
}
