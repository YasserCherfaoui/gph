# `gph` — Graphene Core, CLI & TUI

Lightweight, local-first, cross-platform Markdown knowledge base and Obsidian alternative. All notes stay as plain UTF-8 `.md` files in a local folder, powered by the shared **`gph-core`** Rust library and a bundled SQLite FTS5 index (`.gph/index.db`).

## Polyrepo Map

| Repository | Description |
| --- | --- |
| [`gph-docs`](https://github.com/YasserCherfaoui/gph-docs) | Specifications, ADRs (`001`–`004`), task breakdowns, and **user manuals** |
| **`gph`** *(this repo)* | Shared `gph-core` library crate + `gph` CLI & TUI binary |
| [`gph-gui`](https://github.com/YasserCherfaoui/gph-gui) | Tauri v2 + React/Vite + CodeMirror 6 desktop app |
| [`gph-gpui`](https://github.com/YasserCherfaoui/gph-gpui) | Pure-Rust, zero-WebView GPU-accelerated native desktop app (`gpui`) |

## Workspace Layout

- `crates/gph-core/` — Pure domain library (zero UI/CLI dependencies):
  - `config.rs` — `.gph/config.toml` TOML configuration
  - `vault.rs` — Vault init/open/discover, scanning, safe path resolution, Unicode/Arabic filenames, daily notes
  - `parser.rs` — YAML frontmatter, `pulldown-cmark`, `[[wiki-links]]` (aliases & headings), `#tags` (nested & Unicode)
  - `index.rs` — Bundled SQLite + FTS5 index (`.gph/index.db`), incremental sync, backlinks, tag counts, JSON export
- `src/` — `gph` binary (`cli.rs`, `tui.rs`, `main.rs`)

## Build & Install

```bash
cargo build --release --locked
# Binary: ./target/release/gph (~3.3 MB, stripped + LTO, includes SQLite FTS5)
```

Run tests:

```bash
cargo test --workspace --locked
```

## Quick Start

```bash
# Initialize a vault in ./my-vault
gph init ./my-vault

# Create notes and today's daily note
gph --vault ./my-vault new "Architecture"
gph --vault ./my-vault daily

# Search (FTS5, including Arabic/Unicode)
gph --vault ./my-vault search "markdown"

# Inspect outgoing links & incoming backlinks
gph --vault ./my-vault links "Architecture"

# List all tags with counts
gph --vault ./my-vault tags

# Export index metadata as JSON
gph --vault ./my-vault export --json

# Generate shell completions (bash, zsh, fish, powershell, elvish)
gph completions zsh > ~/.zfunc/_gph

# Launch interactive TUI (inside a vault or with --vault)
gph --vault ./my-vault
```

## TUI Keyboard Shortcuts

| Key | Action |
| --- | --- |
| `j` / `k` or `↑` / `↓` | Navigate note list |
| `Enter` | Open selected note or search result |
| `PageUp` / `PageDown` | Scroll active note |
| `/` | Instant FTS5 search popup |
| `e` | Enter Edit mode (`Ctrl+S` save, `Esc` exit) |
| `n` | Create a new note |
| `d` | Open or create today's daily note |
| `q` | Quit (from Normal mode) |
| `Ctrl+C` | Force quit |

See the full user manual in [`gph-docs/manuals/gph-cli-tui.md`](https://github.com/YasserCherfaoui/gph-docs/blob/main/manuals/gph-cli-tui.md).

## Using `gph-core` in Downstream Apps

```toml
[dependencies]
gph-core = { path = "../gph/crates/gph-core" }
```

## License

MIT
