//! Periodic digests, multi-note briefs, flashcards, action-item extraction,
//! frontmatter enrichment, and `.gph/prompts/*.md` custom template loading.

use std::fs;
use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{AiProvider, AiRequest, ContextGuard};
use crate::vault::Vault;

/// Reusable custom prompt template loaded from `<vault>/.gph/prompts/*.md`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromptTemplate {
    pub name: String,
    pub body: String,
}

/// Load all `*.md` prompt templates from `<vault>/.gph/prompts/`.
pub fn load_prompt_templates(vault_root: &Path) -> Vec<PromptTemplate> {
    let dir = vault_root.join(".gph").join("prompts");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("md") {
            if let Ok(body) = fs::read_to_string(&path) {
                let name = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("prompt")
                    .to_string();
                out.push(PromptTemplate {
                    name,
                    body: body.trim().to_string(),
                });
            }
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Extract unfinished `- [ ]` tasks from Markdown content.
pub fn extract_open_tasks(markdown: &str) -> Vec<String> {
    markdown
        .lines()
        .filter_map(|line| {
            let t = line.trim_start();
            t.strip_prefix("- [ ] ").map(|rest| rest.trim().to_string())
        })
        .collect()
}

/// Collect recent `daily/*.md` notes up to `days` files (most recent first).
pub fn collect_recent_daily_notes(vault: &Vault, guard: &ContextGuard, days: usize) -> Vec<(String, String)> {
    let mut entries = vault.scan_notes().unwrap_or_default();
    entries.retain(|n| n.path.starts_with("daily/"));
    entries.sort_by(|a, b| b.path.cmp(&a.path));
    entries.truncate(days.max(1));
    let mut out = Vec::new();
    for n in entries {
        if let Ok(body) = vault.read_note(&n.path) {
            if guard.is_allowed(&n.path, &body) {
                out.push((n.path, body));
            }
        }
    }
    out
}

/// Generate a weekly/periodic digest from recent daily notes including unfinished tasks.
pub fn build_digest(
    provider: &dyn AiProvider,
    model: &str,
    vault: &Vault,
    guard: &ContextGuard,
    days: usize,
) -> Result<String> {
    let dailies = collect_recent_daily_notes(vault, guard, days);
    if dailies.is_empty() {
        return Ok("No recent daily notes found (respecting privacy filters).".to_string());
    }
    let mut combined = String::new();
    let mut open_tasks = Vec::new();
    for (path, body) in &dailies {
        combined.push_str(&format!("\n### [[{path}]]\n{body}\n"));
        for task in extract_open_tasks(body) {
            open_tasks.push(format!("- [ ] {task} ([[{path}]])"));
        }
    }
    let req = AiRequest {
        system: Some(
            "Summarize these recent daily notes into a concise Markdown digest with key themes, accomplishments, and open questions. Cite source notes with [[daily/...]] links."
                .to_string(),
        ),
        prompt: combined,
        model: model.to_string(),
        temperature: Some(0.25),
        ..Default::default()
    };
    let resp = provider.generate(&req)?;
    let mut out = resp.text.trim().to_string();
    if !open_tasks.is_empty() {
        out.push_str("\n\n## Open Tasks\n");
        out.push_str(&open_tasks.join("\n"));
    }
    Ok(out)
}

pub fn extract_action_items(provider: &dyn AiProvider, model: &str, markdown: &str) -> Result<String> {
    let req = AiRequest {
        system: Some(
            "Extract all action items as Markdown `- [ ]` checklist items including owner and deadline when mentioned."
                .to_string(),
        ),
        prompt: markdown.to_string(),
        model: model.to_string(),
        temperature: Some(0.1),
        ..Default::default()
    };
    Ok(provider.generate(&req)?.text.trim().to_string())
}

pub fn generate_flashcards(provider: &dyn AiProvider, model: &str, markdown: &str) -> Result<String> {
    let req = AiRequest {
        system: Some(
            "Produce a concise Markdown TL;DR callout (`> [!NOTE] TL;DR`) followed by 5 crisp Q/A flashcards."
                .to_string(),
        ),
        prompt: markdown.to_string(),
        model: model.to_string(),
        temperature: Some(0.2),
        ..Default::default()
    };
    Ok(provider.generate(&req)?.text.trim().to_string())
}

pub fn enrich_frontmatter(provider: &dyn AiProvider, model: &str, markdown: &str) -> Result<String> {
    let req = AiRequest {
        system: Some(
            "Suggest clean YAML frontmatter with `title`, `tags`, and a one-line `summary`. Return only the YAML frontmatter block wrapped in `---`."
                .to_string(),
        ),
        prompt: markdown.to_string(),
        model: model.to_string(),
        temperature: Some(0.2),
        ..Default::default()
    };
    Ok(provider.generate(&req)?.text.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_open_tasks_and_loads_prompt_templates() {
        let md = "- [x] Done\n- [ ] Write docs\n  - [ ] Ship v1\n";
        assert_eq!(extract_open_tasks(md), vec!["Write docs", "Ship v1"]);

        let dir = tempfile::tempdir().unwrap();
        let prompts = dir.path().join(".gph").join("prompts");
        fs::create_dir_all(&prompts).unwrap();
        fs::write(prompts.join("summarize.md"), "Summarize in 3 bullets.").unwrap();
        let loaded = load_prompt_templates(dir.path());
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "summarize");
        assert_eq!(loaded[0].body, "Summarize in 3 bullets.");
    }
}
