//! FTS5-grounded RAG (`ask_vault`) and vault-aware link/tag hygiene suggestions.

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{AiProvider, AiRequest, ContextGuard};
use crate::index::Index;
use crate::vault::Vault;

/// A vault source note retrieved and sent as grounding context.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RagSource {
    pub note_path: String,
    pub title: String,
    pub snippet: String,
}

/// Answer synthesized from vault notes with exact source note references.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RagAnswer {
    pub answer: String,
    pub sources: Vec<RagSource>,
}

/// Build privacy-filtered FTS5 context for `query`.
pub fn build_rag_context(
    index: &Index,
    vault: &Vault,
    guard: &ContextGuard,
    query: &str,
    limit: usize,
) -> Result<(String, Vec<RagSource>)> {
    let hits = index.search(query, limit)?;
    let mut ctx = String::new();
    let mut sources = Vec::new();
    for hit in hits {
        let Ok(body) = vault.read_note(&hit.path) else {
            continue;
        };
        if !guard.is_allowed(&hit.path, &body) {
            continue;
        }
        let excerpt: String = body.chars().take(1200).collect();
        ctx.push_str(&format!("\n--- NOTE: [[{}]] ({}) ---\n{excerpt}\n", hit.path, hit.title));
        sources.push(RagSource {
            note_path: hit.path,
            title: hit.title,
            snippet: hit.snippet,
        });
    }
    Ok((ctx, sources))
}

/// Answer a question grounded strictly in the user's own vault notes.
pub fn ask_vault(
    provider: &dyn AiProvider,
    model: &str,
    index: &Index,
    vault: &Vault,
    guard: &ContextGuard,
    question: &str,
    limit: usize,
) -> Result<RagAnswer> {
    let (ctx, sources) = build_rag_context(index, vault, guard, question, limit)?;
    let system = if ctx.trim().is_empty() {
        "No matching vault notes were found. State clearly that the vault does not contain relevant notes and do not invent citations.".to_string()
    } else {
        format!(
            "Answer the user's question using ONLY the vault notes below. Cite every claim using clickable [[note-path]] wiki-links.\n{ctx}"
        )
    };
    let req = AiRequest {
        system: Some(system),
        prompt: question.to_string(),
        model: model.to_string(),
        temperature: Some(0.2),
        ..Default::default()
    };
    let resp = provider.generate(&req)?;
    Ok(RagAnswer {
        answer: resp.text.trim().to_string(),
        sources,
    })
}

/// Suggest missing `[[wiki-links]]` to existing notes and `#tags` preferring existing vault tags.
pub fn suggest_links_and_tags(
    provider: &dyn AiProvider,
    model: &str,
    note_path: &str,
    markdown: &str,
    index: &Index,
) -> Result<String> {
    let notes: Vec<String> = index
        .list_notes()
        .unwrap_or_default()
        .into_iter()
        .filter(|n| n.path != note_path)
        .take(40)
        .map(|n| format!("[[{}]] ({})", n.path, n.title))
        .collect();
    let tags: Vec<String> = index
        .list_tags()
        .unwrap_or_default()
        .into_iter()
        .take(40)
        .map(|t| format!("#{}", t.tag))
        .collect();
    let system = format!(
        "Suggest up to 5 missing [[wiki-links]] to existing vault notes and up to 5 #tags (preferring existing tags to prevent sprawl).\nExisting notes: {}\nExisting tags: {}",
        notes.join(", "),
        tags.join(", ")
    );
    let req = AiRequest {
        system: Some(system),
        prompt: markdown.to_string(),
        model: model.to_string(),
        temperature: Some(0.2),
        ..Default::default()
    };
    let resp = provider.generate(&req)?;
    Ok(resp.text.trim().to_string())
}
