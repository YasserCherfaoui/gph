use std::io;
use std::path::PathBuf;

use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::{generate, Shell};

#[derive(Debug, Parser)]
#[command(
    name = "gph",
    version,
    about = "Graphene — lightweight local-first Markdown vault (CLI & TUI)"
)]
pub struct Cli {
    /// Path to the Graphene vault (defaults to nearest parent containing .gph/)
    #[arg(long, global = true, value_name = "PATH")]
    pub vault: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Commands>,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Initialize a new Graphene vault in PATH (defaults to current directory)
    Init {
        #[arg(value_name = "PATH")]
        path: Option<PathBuf>,
    },
    /// Create a new note with the given title
    New {
        #[arg(value_name = "TITLE")]
        title: String,
        /// Optional vault-relative subfolder to create the note in
        #[arg(long, value_name = "FOLDER")]
        folder: Option<String>,
        /// Optional template name or path from templates/ to render
        #[arg(long, value_name = "TEMPLATE")]
        template: Option<String>,
    },
    /// Rename or move a note within the vault (automatically refactors [[wiki-links]])
    Mv {
        #[arg(value_name = "OLD")]
        old: String,
        #[arg(value_name = "NEW")]
        new: String,
        /// Preview which files and links would be updated without modifying disk
        #[arg(long)]
        dry_run: bool,
    },
    /// Delete a note from the vault
    Rm {
        #[arg(value_name = "NOTE")]
        note: String,
    },
    /// Create or open today's daily note
    Daily,
    /// Search the vault with SQLite FTS5
    Search {
        #[arg(value_name = "QUERY")]
        query: String,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Show outgoing links and incoming backlinks for a note
    Links {
        #[arg(value_name = "NOTE")]
        note: String,
    },
    /// List unlinked plain-text mentions of a note across the vault
    Mentions {
        #[arg(value_name = "NOTE")]
        note: String,
    },
    /// List all tags across the vault with note counts
    Tags,
    /// Manage tags (e.g. bulk rename across the vault)
    Tag {
        #[command(subcommand)]
        action: TagAction,
    },
    /// Query notes with the gph-query DSL (e.g. `FROM #rust SORT modified DESC LIMIT 10`)
    Query {
        #[arg(value_name = "DSL")]
        dsl: String,
        /// Output matching rows as JSON
        #[arg(long)]
        json: bool,
    },
    /// Export vault index metadata or render a note to standalone HTML
    Export {
        /// Emit full JSON output
        #[arg(long)]
        json: bool,
        /// Export force-directed graph snapshot (nodes + edges + positions) as JSON
        #[arg(long)]
        graph: bool,
        /// Export a single note to standalone offline HTML5
        #[arg(long, value_name = "NOTE")]
        html: Option<String>,
        /// Use light theme for HTML export
        #[arg(long)]
        light: bool,
    },
    /// Inspect or configure the vault theme (.gph/theme.toml / theme.json)
    Theme {
        #[command(subcommand)]
        action: ThemeAction,
    },
    /// Proofread a note using the configured AI provider (requires `--features ai`)
    #[cfg(feature = "ai")]
    Proofread {
        /// Note path or title
        #[arg(value_name = "NOTE")]
        note: String,
        /// Show structured diff suggestions (default)
        #[arg(long)]
        diff: bool,
        /// Apply all suggested edits directly to the note
        #[arg(long)]
        apply: bool,
    },
    /// Verify factual claims in a note using Gemini grounding or local vault context (`--features ai`)
    #[cfg(feature = "ai")]
    Verify {
        /// Note path or title
        #[arg(value_name = "NOTE")]
        note: String,
        /// Append grounded `## Sources` section to the note
        #[arg(long)]
        citations: bool,
    },
    /// Generate a fenced Mermaid diagram from a plain-language idea (`--features ai`)
    #[cfg(feature = "ai")]
    Mermaid {
        /// Natural-language diagram description
        #[arg(value_name = "IDEA")]
        idea: String,
        /// Target dialect: `flowchart` or `full`
        #[arg(long, default_value = "full")]
        dialect: String,
    },
    /// Ask a question grounded in your vault via FTS5 RAG (`--features ai`)
    #[cfg(feature = "ai")]
    Ask {
        /// Question to ask your vault
        #[arg(value_name = "QUERY")]
        query: String,
        /// Max source notes to retrieve
        #[arg(long, default_value_t = 5)]
        limit: usize,
    },
    /// Suggest missing [[wiki-links]] and existing #tags for a note (`--features ai`)
    #[cfg(feature = "ai")]
    LinksSuggest {
        /// Note path or title
        #[arg(value_name = "NOTE")]
        note: String,
    },
    /// Generate a periodic digest from recent daily notes (`--features ai`)
    #[cfg(feature = "ai")]
    Digest {
        /// Number of recent daily notes to include
        #[arg(long, default_value_t = 7)]
        days: usize,
    },
    /// Generate shell completion scripts
    Completions {
        #[arg(value_enum)]
        shell: Shell,
    },
}

#[derive(Debug, Subcommand)]
pub enum TagAction {
    /// Rename a tag (and nested child tags) across the vault
    Rename {
        #[arg(value_name = "OLD")]
        old: String,
        #[arg(value_name = "NEW")]
        new: String,
        /// Preview which files and occurrences would be updated without modifying disk
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum ThemeAction {
    /// Show active theme settings
    Show {
        /// Output as JSON
        #[arg(long)]
        json: bool,
    },
    /// Write default theme.toml into the vault's .gph/ directory
    Init {
        /// Write theme.json instead of theme.toml
        #[arg(long)]
        json: bool,
    },
    /// Apply a built-in preset (obsidian, paper, nord, catppuccin)
    SetPreset {
        #[arg(value_name = "PRESET")]
        preset: String,
    },
}

pub fn print_completions(shell: Shell) {
    let mut cmd = Cli::command();
    generate(shell, &mut cmd, "gph", &mut io::stdout());
}
