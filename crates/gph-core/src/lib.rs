//! Shared core library for Graphene (`gph`), a local-first Markdown vault.
//!
//! All vault operations, Markdown/frontmatter/`[[wiki-link]]`/`#tag` parsing,
//! daily notes, and SQLite FTS5 indexing live here so `gph` (CLI/TUI),
//! `gph-gui` (Tauri v2), and `gph-gpui` (GPUI) share a single source of truth.

pub mod config;
pub mod highlight;
pub mod index;
pub mod parser;
pub mod theme;
pub mod vault;

pub use config::VaultConfig;
pub use highlight::{highlight_code, HighlightSpan};
pub use theme::{parse_hex_color, ThemeConfig, ThemeMode, ThemePalette, ThemeTypography};
pub use index::{
    ExportedLink, ExportedNote, Index, LinkEntry, NoteLinks, SearchHit, TagCount, VaultExport,
};
pub use parser::{parse_note, Frontmatter, ParsedNote, WikiLink};
pub use vault::{sanitize_filename, NoteFile, Vault, GPH_DIR};
