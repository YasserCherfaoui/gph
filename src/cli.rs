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
    },
    /// Rename or move a note within the vault
    Mv {
        #[arg(value_name = "OLD")]
        old: String,
        #[arg(value_name = "NEW")]
        new: String,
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
    /// List all tags across the vault with note counts
    Tags,
    /// Export vault index metadata
    Export {
        /// Emit full JSON output
        #[arg(long)]
        json: bool,
    },
    /// Generate shell completion scripts
    Completions {
        #[arg(value_enum)]
        shell: Shell,
    },
}

pub fn print_completions(shell: Shell) {
    let mut cmd = Cli::command();
    generate(shell, &mut cmd, "gph", &mut io::stdout());
}
