//! Shared core library for Graphene (`gph`), a local-first Markdown vault.
//!
//! All vault operations, Markdown/frontmatter/`[[wiki-link]]`/`#tag` parsing,
//! daily notes, and SQLite FTS5 indexing live here so `gph` (CLI/TUI),
//! `gph-gui` (Tauri v2), and `gph-gpui` (GPUI) share a single source of truth.

#[cfg(feature = "ai")]
pub mod ai;
pub mod bookmarks;
pub mod canvas;
pub mod config;
pub mod embeds;
pub mod export;
pub mod graph;
pub mod highlight;
pub mod index;
pub mod outline;
pub mod parser;
pub mod query;
pub mod templates;
pub mod theme;
pub mod vault;

pub use bookmarks::{Bookmarks, BOOKMARKS_FILE};
pub use canvas::{render_canvas_svg, CanvasEdge, CanvasFile, CanvasNode};
pub use config::VaultConfig;
pub use embeds::{
    classify_embed, parse_embeds, resolve_embed_path, resolve_transclusion, EmbedKind, EmbedRef,
};
pub use export::export_note_html;
pub use graph::{render_graph_svg, GraphEdge, GraphNode, GraphSnapshot};
pub use query::{parse_query, QueryRow, QuerySort, QuerySpec};
pub use highlight::{highlight_code, HighlightSpan};
pub use outline::{
    build_tag_tree, extract_headings, rewrite_tag_in_markdown, HeadingItem, TagTreeNode,
};
pub use templates::{
    list_templates, load_and_render_template, parse_frontmatter_properties,
    remove_frontmatter_property, render_template, set_frontmatter_property, FrontmatterProperty,
    TemplateInfo,
};
pub use theme::{parse_hex_color, ThemeConfig, ThemeMode, ThemePalette, ThemeTypography};
pub use index::{
    ExportedLink, ExportedNote, Index, LinkEntry, MentionHit, NoteLinks, SearchHit, TagCount,
    VaultExport,
};
pub use parser::{
    linkify_mention, parse_note, rewrite_wiki_links, Frontmatter, ParsedNote, WikiLink,
};
pub use vault::{sanitize_filename, NoteFile, RefactorFileChange, RefactorReport, Vault, GPH_DIR};
