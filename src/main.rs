mod cli;
mod tui;

use std::path::{Path, PathBuf};

use anyhow::Result;
use clap::Parser;
use gph_core::{Index, ThemeConfig, Vault};

use crate::cli::{Cli, Commands, ThemeAction};

fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        None => {
            let vault = open_vault(cli.vault.as_deref())?;
            let index = Index::open_and_sync(&vault)?;
            tui::run(vault, index)
        }
        Some(Commands::Init { path }) => {
            let target = path.unwrap_or_else(|| PathBuf::from("."));
            let vault = Vault::init(&target)?;
            let _ = Index::open_and_sync(&vault)?;
            println!("Initialized Graphene vault at {}", vault.root().display());
            Ok(())
        }
        Some(Commands::New {
            title,
            folder,
            template,
        }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let rel_path = match folder.as_deref() {
                Some(dir) => vault.create_note_in(dir, &title)?,
                None => vault.create_note(&title)?,
            };
            if let Some(tpl) = template.as_deref() {
                let rendered = gph_core::load_and_render_template(&vault, tpl, &title)?;
                vault.write_note(&rel_path, &rendered)?;
            }
            let mut index = Index::open_and_sync(&vault)?;
            index.refresh_note(&vault, &rel_path)?;
            println!("{rel_path}");
            Ok(())
        }
        Some(Commands::Mv { old, new, dry_run }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let mut index = Index::open_and_sync(&vault)?;
            let src = index.resolve_note_path(&old)?.unwrap_or(old);
            let (moved, report) = vault.rename_note_with_links(&src, &new, dry_run)?;
            if !dry_run {
                index.sync(&vault)?;
            }
            if dry_run {
                println!("[dry-run] {src} -> {moved}");
            } else {
                println!("{src} -> {moved}");
            }
            if report.total_replacements > 0 {
                println!(
                    "Refactored {} link(s) across {} file(s):",
                    report.total_replacements,
                    report.files.len()
                );
                for f in report.files {
                    println!("  {} ({})", f.path, f.replacements);
                }
            }
            Ok(())
        }
        Some(Commands::Rm { note }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let mut index = Index::open_and_sync(&vault)?;
            let target = index.resolve_note_path(&note)?.unwrap_or(note);
            vault.delete_note(&target)?;
            index.sync(&vault)?;
            println!("Deleted {target}");
            Ok(())
        }
        Some(Commands::Daily) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let (rel_path, _created) = vault.ensure_daily_note(None)?;
            let mut index = Index::open_and_sync(&vault)?;
            index.refresh_note(&vault, &rel_path)?;
            println!("{rel_path}");
            Ok(())
        }
        Some(Commands::Search { query, limit }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let index = Index::open_and_sync(&vault)?;
            let hits = index.search(&query, limit)?;
            if hits.is_empty() {
                println!("No matches found for \"{query}\".");
            } else {
                for hit in hits {
                    println!("{} — {}", hit.path, hit.title);
                    if !hit.snippet.trim().is_empty() {
                        println!("  {}", hit.snippet.replace('\n', " "));
                    }
                }
            }
            Ok(())
        }
        Some(Commands::Links { note }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let index = Index::open_and_sync(&vault)?;
            let Some(links) = index.get_links(&note)? else {
                anyhow::bail!("note not found in vault: {note}");
            };
            println!("Note: {}", links.note_path);
            println!("Outgoing ({}):", links.outgoing.len());
            for link in &links.outgoing {
                match &link.target_path {
                    Some(resolved) => println!("  -> [[{}]] ({})", link.target_raw, resolved),
                    None => println!("  -> [[{}]] (unresolved)", link.target_raw),
                }
            }
            println!("Backlinks ({}):", links.backlinks.len());
            for link in &links.backlinks {
                println!("  <- {}", link.note_path);
                if let Some(ctx) = &link.context {
                    println!("     {ctx}");
                }
            }
            Ok(())
        }
        Some(Commands::Mentions { note }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let index = Index::open_and_sync(&vault)?;
            let Some(note_path) = index.resolve_note_path(&note)? else {
                anyhow::bail!("note not found: {note}");
            };
            let hits = index.unlinked_mentions(&vault, &note_path)?;
            if hits.is_empty() {
                println!("No unlinked mentions found for {note_path}.");
            } else {
                println!("Unlinked mentions for {note_path} ({}):", hits.len());
                for h in hits {
                    println!("  {}:{}  {}", h.note_path, h.line_number, h.snippet);
                }
            }
            Ok(())
        }
        Some(Commands::Tag { action }) => match action {
            cli::TagAction::Rename { old, new, dry_run } => {
                let vault = open_vault(cli.vault.as_deref())?;
                let mut index = Index::open_and_sync(&vault)?;
                let report = vault.rename_tag(&old, &new, dry_run)?;
                if !dry_run {
                    index.sync(&vault)?;
                }
                let prefix = if dry_run { "[dry-run] " } else { "" };
                println!(
                    "{prefix}Renamed #{old} -> #{new}: {} occurrence(s) across {} file(s).",
                    report.total_replacements,
                    report.files.len()
                );
                for f in report.files {
                    println!("  {} ({})", f.path, f.replacements);
                }
                Ok(())
            }
        },
        Some(Commands::Tags) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let index = Index::open_and_sync(&vault)?;
            let tags = index.list_tags()?;
            if tags.is_empty() {
                println!("No tags found.");
            } else {
                for t in tags {
                    println!("#{} ({})", t.tag, t.count);
                }
            }
            Ok(())
        }
        Some(Commands::Query { dsl, json }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let index = Index::open_and_sync(&vault)?;
            let spec = gph_core::parse_query(&dsl);
            let rows = index.run_query(&spec)?;
            if json {
                println!("{}", serde_json::to_string_pretty(&rows)?);
            } else if rows.is_empty() {
                println!("No notes matched query.");
            } else {
                for r in rows {
                    if r.tags.is_empty() {
                        println!("{}  —  {}", r.path, r.title);
                    } else {
                        println!("{}  —  {}  [{}]", r.path, r.title, r.tags.join(", "));
                    }
                }
            }
            Ok(())
        }
        Some(Commands::Export {
            json,
            graph,
            html,
            light,
        }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let index = Index::open_and_sync(&vault)?;
            if let Some(note_ref) = html {
                let Some(note_path) = index.resolve_note_path(&note_ref)? else {
                    anyhow::bail!("note not found: {note_ref}");
                };
                let raw = vault.read_note(&note_path)?;
                let parsed = gph_core::parse_note(&note_path, &raw);
                println!("{}", gph_core::export_note_html(&parsed.title, &raw, !light));
            } else if graph {
                let snap = index.graph_snapshot(None, 2, true)?;
                println!("{}", serde_json::to_string_pretty(&snap)?);
            } else {
                let export = index.export_vault(&vault)?;
                if json {
                    println!("{}", serde_json::to_string_pretty(&export)?);
                } else {
                    println!("Vault: {}", export.vault_root);
                    println!("Notes: {}", export.note_count);
                    println!("Tags:  {}", export.tags.len());
                    println!("Links: {}", export.links.len());
                    println!("Pass --json for full structured output.");
                }
            }
            Ok(())
        }
        Some(Commands::Theme { action }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            match action {
                ThemeAction::Show { json } => {
                    let theme = ThemeConfig::load_for_vault(vault.root());
                    if json {
                        println!("{}", serde_json::to_string_pretty(&theme)?);
                    } else {
                        println!("Theme: {} ({:?})", theme.name, theme.mode);
                        println!("Accent: {}", theme.active_palette().accent);
                        println!("Background: {}", theme.active_palette().bg);
                        println!("Font size: {}", theme.typography.font_size);
                        println!("Presets: {}", ThemeConfig::preset_names().join(", "));
                    }
                }
                ThemeAction::Init { json } => {
                    let filename = if json { "theme.json" } else { "theme.toml" };
                    let target = vault.meta_dir().join(filename);
                    let theme = ThemeConfig::default();
                    theme.save_to(&target)?;
                    println!("Wrote {}", target.display());
                }
                ThemeAction::SetPreset { preset } => {
                    let theme = ThemeConfig::from_preset(&preset)?;
                    let target = ThemeConfig::vault_theme_path(vault.root());
                    theme.save_to(&target)?;
                    println!("Applied preset '{}' to {}", theme.name, target.display());
                }
            }
            Ok(())
        }
        Some(Commands::Completions { shell }) => {
            cli::print_completions(shell);
            Ok(())
        }
        #[cfg(feature = "ai")]
        Some(Commands::Proofread {
            note,
            diff: _,
            apply,
        }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let mut index = Index::open_and_sync(&vault)?;
            let resolved = index.resolve_note_path(&note)?.unwrap_or(note);
            let markdown = vault.read_note(&resolved)?;
            let ai_cfg = gph_core::ai::AiConfig::load_global();
            let guard = gph_core::ai::ContextGuard::new(
                vault.config().ignored_dirs.clone(),
                ai_cfg.ai_ignore.clone(),
            );
            if !guard.is_allowed(&resolved, &markdown) {
                anyhow::bail!("Note is excluded from AI by privacy rules (ai: false or ai_ignore).");
            }
            let (provider, model) =
                gph_core::ai::build_provider(&ai_cfg, gph_core::ai::AiTask::Proofread)?;
            let style = gph_core::ai::writing::load_style_guide(vault.root());
            let result = gph_core::ai::writing::proofread_text(
                provider.as_ref(),
                &model,
                &markdown,
                style.as_deref(),
            )?;
            if result.edits.is_empty() {
                println!("No edits suggested for {resolved}.");
                return Ok(());
            }
            if apply {
                let mut updated = markdown;
                for e in &result.edits {
                    updated = gph_core::ai::writing::apply_edit(&updated, e);
                }
                vault.write_note(&resolved, &updated)?;
                index.refresh_note(&vault, &resolved)?;
                println!("Applied {} edit(s) to {resolved}.", result.edits.len());
            } else {
                for (i, e) in result.edits.iter().enumerate() {
                    println!("#{}: {}", i + 1, e.reason);
                    println!("  - {}", e.original);
                    println!("  + {}", e.replacement);
                }
            }
            Ok(())
        }
        #[cfg(feature = "ai")]
        Some(Commands::Verify { note, citations }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let mut index = Index::open_and_sync(&vault)?;
            let resolved = index.resolve_note_path(&note)?.unwrap_or(note);
            let markdown = vault.read_note(&resolved)?;
            let ai_cfg = gph_core::ai::AiConfig::load_global();
            let guard = gph_core::ai::ContextGuard::new(
                vault.config().ignored_dirs.clone(),
                ai_cfg.ai_ignore.clone(),
            );
            if !guard.is_allowed(&resolved, &markdown) {
                anyhow::bail!("Note is excluded from AI by privacy rules (ai: false or ai_ignore).");
            }
            let (provider, model) =
                gph_core::ai::build_provider(&ai_cfg, gph_core::ai::AiTask::FactCheck)?;
            let result = gph_core::ai::verify::verify_note(
                provider.as_ref(),
                &model,
                &markdown,
                None,
                true,
            )?;
            let mut all_sources = Vec::new();
            for r in &result.reports {
                println!("[{}] {}", r.verdict.label(), r.claim);
                println!("  {}", r.explanation);
                for s in &r.sources {
                    if !all_sources
                        .iter()
                        .any(|x: &gph_core::ai::GroundingSource| x.url == s.url)
                    {
                        all_sources.push(s.clone());
                    }
                }
            }
            if !result.staleness_hints.is_empty() {
                println!("Staleness hints ({}):", result.staleness_hints.len());
                for h in &result.staleness_hints {
                    println!("  ? {h}");
                }
            }
            if citations && !all_sources.is_empty() {
                let updated = format!(
                    "{markdown}{}",
                    gph_core::ai::verify::format_sources_section(&all_sources)
                );
                vault.write_note(&resolved, &updated)?;
                index.refresh_note(&vault, &resolved)?;
                println!("Appended {} source(s) to {resolved}.", all_sources.len());
            }
            Ok(())
        }
        #[cfg(feature = "ai")]
        Some(Commands::Mermaid { idea, dialect }) => {
            let ai_cfg = gph_core::ai::AiConfig::load_global();
            let (provider, model) =
                gph_core::ai::build_provider(&ai_cfg, gph_core::ai::AiTask::Mermaid)?;
            let target = match dialect.to_ascii_lowercase().as_str() {
                "flowchart" | "gpui" => gph_core::ai::mermaid::MermaidDialect::FlowchartOnly,
                _ => gph_core::ai::mermaid::MermaidDialect::Full,
            };
            let code =
                gph_core::ai::mermaid::generate_mermaid(provider.as_ref(), &model, &idea, target)?;
            println!("{}", gph_core::ai::mermaid::wrap_mermaid_fence(&code));
            Ok(())
        }
        #[cfg(feature = "ai")]
        Some(Commands::Ask { query, limit }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let index = Index::open_and_sync(&vault)?;
            let ai_cfg = gph_core::ai::AiConfig::load_global();
            let guard = gph_core::ai::ContextGuard::new(
                vault.config().ignored_dirs.clone(),
                ai_cfg.ai_ignore.clone(),
            );
            let (provider, model) =
                gph_core::ai::build_provider(&ai_cfg, gph_core::ai::AiTask::Chat)?;
            let res = gph_core::ai::rag::ask_vault(
                provider.as_ref(),
                &model,
                &index,
                &vault,
                &guard,
                &query,
                limit,
            )?;
            println!("{}", res.answer);
            if !res.sources.is_empty() {
                println!("\nSources:");
                for s in res.sources {
                    println!("  - [[{}]] ({})", s.note_path, s.title);
                }
            }
            Ok(())
        }
        #[cfg(feature = "ai")]
        Some(Commands::LinksSuggest { note }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let index = Index::open_and_sync(&vault)?;
            let resolved = index.resolve_note_path(&note)?.unwrap_or(note);
            let markdown = vault.read_note(&resolved)?;
            let ai_cfg = gph_core::ai::AiConfig::load_global();
            let guard = gph_core::ai::ContextGuard::new(
                vault.config().ignored_dirs.clone(),
                ai_cfg.ai_ignore.clone(),
            );
            if !guard.is_allowed(&resolved, &markdown) {
                anyhow::bail!("Note is excluded from AI by privacy rules (ai: false or ai_ignore).");
            }
            let (provider, model) =
                gph_core::ai::build_provider(&ai_cfg, gph_core::ai::AiTask::Tag)?;
            let suggestions = gph_core::ai::rag::suggest_links_and_tags(
                provider.as_ref(),
                &model,
                &resolved,
                &markdown,
                &index,
            )?;
            println!("{suggestions}");
            Ok(())
        }
        #[cfg(feature = "ai")]
        Some(Commands::Digest { days }) => {
            let vault = open_vault(cli.vault.as_deref())?;
            let ai_cfg = gph_core::ai::AiConfig::load_global();
            let guard = gph_core::ai::ContextGuard::new(
                vault.config().ignored_dirs.clone(),
                ai_cfg.ai_ignore.clone(),
            );
            let (provider, model) =
                gph_core::ai::build_provider(&ai_cfg, gph_core::ai::AiTask::Summarize)?;
            let digest =
                gph_core::ai::synthesis::build_digest(provider.as_ref(), &model, &vault, &guard, days)?;
            println!("{digest}");
            Ok(())
        }
    }
}

fn open_vault(explicit: Option<&Path>) -> Result<Vault> {
    match explicit {
        Some(path) => Vault::open(path),
        None => Vault::discover("."),
    }
}
