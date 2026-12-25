//! AI writing, proofreading (diff-first), tone rewriting, messy-to-Markdown,
//! and bilingual `EN <-> AR` translation with deterministic Markdown protection.

use std::fs;
use std::path::Path;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{AiProvider, AiRequest};

/// A single structured proofreading suggestion.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProofreadEdit {
    pub original: String,
    pub replacement: String,
    pub reason: String,
}

/// Structured output returned by proofreading requests.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct ProofreadResult {
    pub edits: Vec<ProofreadEdit>,
}

/// Target tone for quick inline rewrites.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum RewriteTone {
    Academic,
    Concise,
    Technical,
    Friendly,
    Executive,
}

impl RewriteTone {
    pub fn instruction(self) -> &'static str {
        match self {
            Self::Academic => "formal academic prose with clear logic",
            Self::Concise => "tight, concise writing removing filler words",
            Self::Technical => "precise technical documentation tone",
            Self::Friendly => "warm, approachable, conversational tone",
            Self::Executive => "crisp executive summary style focused on outcomes",
        }
    }
}

/// Bilingual translation direction.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum TranslateDirection {
    EnToAr,
    ArToEn,
}

/// Load optional `<vault>/.gph/style.md` personal glossary / style guide.
pub fn load_style_guide(vault_root: &Path) -> Option<String> {
    let path = vault_root.join(".gph").join("style.md");
    let raw = fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Deterministically replace YAML frontmatter, fenced code blocks, inline code,
/// `![[embeds]]`, and `[[wiki-links]]` with placeholder tokens so AI models
/// never corrupt Markdown structure.
pub fn protect_markdown(input: &str) -> (String, Vec<String>) {
    let mut tokens: Vec<String> = Vec::new();
    let mut push_tok = |raw: String| -> String {
        let id = tokens.len();
        tokens.push(raw);
        format!("__GPH_TOK_{id}__")
    };

    let mut work = input.to_string();

    // 1. Leading YAML frontmatter
    if work.starts_with("---\n") {
        if let Some(rel_end) = work[4..].find("\n---") {
            let end_idx = 4 + rel_end + 4;
            let end_idx = if work[end_idx..].starts_with('\n') {
                end_idx + 1
            } else {
                end_idx
            };
            let fm = work[..end_idx].to_string();
            let tok = push_tok(fm);
            work = format!("{tok}{}", &work[end_idx..]);
        }
    }

    // 2. Fenced code blocks (``` ... ```)
    let mut out_lines = Vec::new();
    let mut in_fence = false;
    let mut fence_buf = String::new();
    for line in work.split_inclusive('\n') {
        let t = line.trim_start();
        if t.starts_with("```") {
            if in_fence {
                fence_buf.push_str(line);
                out_lines.push(push_tok(std::mem::take(&mut fence_buf)));
                in_fence = false;
            } else {
                in_fence = true;
                fence_buf.push_str(line);
            }
        } else if in_fence {
            fence_buf.push_str(line);
        } else {
            out_lines.push(line.to_string());
        }
    }
    if !fence_buf.is_empty() {
        out_lines.push(push_tok(fence_buf));
    }
    let stage = out_lines.concat();

    // 3. Inline code (`...`), embeds (![[...]]), and wiki-links ([[...]])
    let mut final_out = String::with_capacity(stage.len());
    let mut i = 0usize;
    let bytes = stage.as_bytes();
    while i < stage.len() {
        if bytes[i] == b'`' {
            if let Some(rel) = stage[i + 1..].find('`') {
                let end = i + 1 + rel + 1;
                final_out.push_str(&push_tok(stage[i..end].to_string()));
                i = end;
                continue;
            }
        }
        if stage[i..].starts_with("![[") {
            if let Some(rel) = stage[i + 3..].find("]]") {
                let end = i + 3 + rel + 2;
                final_out.push_str(&push_tok(stage[i..end].to_string()));
                i = end;
                continue;
            }
        }
        if stage[i..].starts_with("[[") {
            if let Some(rel) = stage[i + 2..].find("]]") {
                let end = i + 2 + rel + 2;
                final_out.push_str(&push_tok(stage[i..end].to_string()));
                i = end;
                continue;
            }
        }
        let step = stage[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        final_out.push_str(&stage[i..i + step]);
        i += step;
    }

    (final_out, tokens)
}

/// Restore placeholder tokens emitted by `protect_markdown`.
pub fn restore_markdown(text: &str, tokens: &[String]) -> String {
    let mut out = text.to_string();
    for (i, orig) in tokens.iter().enumerate() {
        let tok = format!("__GPH_TOK_{i}__");
        out = out.replace(&tok, orig);
    }
    out
}

/// JSON schema for structured proofreading responses.
pub fn proofread_json_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "properties": {
            "edits": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "original": { "type": "string" },
                        "replacement": { "type": "string" },
                        "reason": { "type": "string" }
                    },
                    "required": ["original", "replacement", "reason"]
                }
            }
        },
        "required": ["edits"]
    })
}

fn append_style(base: &str, style_guide: Option<&str>) -> String {
    match style_guide {
        Some(g) if !g.trim().is_empty() => format!("{base}\n\nUser style guide / glossary:\n{g}"),
        _ => base.to_string(),
    }
}

pub fn build_proofread_request(text: &str, style_guide: Option<&str>, model: &str) -> AiRequest {
    let system = append_style(
        "You are a precise Markdown proofreader. Return ONLY valid JSON matching the schema with minimal edits for grammar, spelling, punctuation, clarity, and conciseness. Never modify placeholder tokens like __GPH_TOK_0__.",
        style_guide,
    );
    AiRequest {
        system: Some(system),
        prompt: text.to_string(),
        model: model.to_string(),
        json_schema: Some(proofread_json_schema()),
        enable_grounding: false,
        temperature: Some(0.1),
    }
}

pub fn parse_proofread_response(raw: &str) -> Result<ProofreadResult> {
    let trimmed = raw.trim();
    let cleaned = if let Some(rest) = trimmed.strip_prefix("```") {
        let body = rest
            .split_once('\n')
            .map(|(_, b)| b)
            .unwrap_or(rest);
        body.trim_end_matches("```").trim()
    } else {
        trimmed
    };
    serde_json::from_str::<ProofreadResult>(cleaned)
        .map_err(|e| anyhow!("Invalid proofreading JSON: {e}"))
}

/// Apply a single accepted proofreading edit (first exact match).
pub fn apply_edit(markdown: &str, edit: &ProofreadEdit) -> String {
    if edit.original.is_empty() {
        return markdown.to_string();
    }
    markdown.replacen(&edit.original, &edit.replacement, 1)
}

pub fn proofread_text(
    provider: &dyn AiProvider,
    model: &str,
    markdown: &str,
    style_guide: Option<&str>,
) -> Result<ProofreadResult> {
    let (protected, tokens) = protect_markdown(markdown);
    let req = build_proofread_request(&protected, style_guide, model);
    let resp = provider.generate(&req)?;
    let mut parsed = parse_proofread_response(&resp.text)?;
    for edit in &mut parsed.edits {
        edit.original = restore_markdown(&edit.original, &tokens);
        edit.replacement = restore_markdown(&edit.replacement, &tokens);
    }
    Ok(parsed)
}

pub fn rewrite_text(
    provider: &dyn AiProvider,
    model: &str,
    text: &str,
    tone: RewriteTone,
    style_guide: Option<&str>,
) -> Result<String> {
    let (protected, tokens) = protect_markdown(text);
    let system = append_style(
        &format!(
            "Rewrite the text in {}. Preserve meaning and keep all __GPH_TOK_N__ tokens verbatim. Return only the rewritten text.",
            tone.instruction()
        ),
        style_guide,
    );
    let req = AiRequest {
        system: Some(system),
        prompt: protected,
        model: model.to_string(),
        temperature: Some(0.3),
        ..Default::default()
    };
    let resp = provider.generate(&req)?;
    Ok(restore_markdown(resp.text.trim(), &tokens))
}

pub fn translate_text(
    provider: &dyn AiProvider,
    model: &str,
    markdown: &str,
    dir: TranslateDirection,
    style_guide: Option<&str>,
) -> Result<String> {
    let (protected, tokens) = protect_markdown(markdown);
    let target = match dir {
        TranslateDirection::EnToAr => "natural Modern Standard Arabic",
        TranslateDirection::ArToEn => "clear natural English",
    };
    let system = append_style(
        &format!(
            "Translate the Markdown into {target}. Keep all Markdown formatting and every __GPH_TOK_N__ placeholder token completely unchanged. Return only the translated Markdown."
        ),
        style_guide,
    );
    let req = AiRequest {
        system: Some(system),
        prompt: protected,
        model: model.to_string(),
        temperature: Some(0.2),
        ..Default::default()
    };
    let resp = provider.generate(&req)?;
    Ok(restore_markdown(resp.text.trim(), &tokens))
}

pub fn clean_to_markdown(
    provider: &dyn AiProvider,
    model: &str,
    messy_input: &str,
    style_guide: Option<&str>,
) -> Result<String> {
    let system = append_style(
        "Convert the rough notes into clean, well-structured Markdown using headings, concise bullet lists, and `- [ ]` task checklists for action items. Return only Markdown.",
        style_guide,
    );
    let req = AiRequest {
        system: Some(system),
        prompt: messy_input.to_string(),
        model: model.to_string(),
        temperature: Some(0.2),
        ..Default::default()
    };
    let resp = provider.generate(&req)?;
    Ok(resp.text.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protects_and_restores_frontmatter_code_and_wikilinks() {
        let src = "---\ntitle: Demo\nai: true\n---\n\nSee [[Architecture]] and `let x = 1;` and ![[img.png]].\n```rust\nfn main() {}\n```\nDone.\n";
        let (protected, tokens) = protect_markdown(src);
        assert!(!protected.contains("[[Architecture]]"));
        assert!(!protected.contains("fn main()"));
        assert!(!protected.contains("let x = 1;"));
        assert!(!protected.contains("title: Demo"));
        assert_eq!(restore_markdown(&protected, &tokens), src);
    }

    #[test]
    fn parses_fenced_proofread_json_and_applies_edit() {
        let raw = "```json\n{\"edits\":[{\"original\":\"teh cat\",\"replacement\":\"the cat\",\"reason\":\"spelling\"}]}\n```";
        let parsed = parse_proofread_response(raw).unwrap();
        assert_eq!(parsed.edits.len(), 1);
        let updated = apply_edit("I saw teh cat and teh cat.", &parsed.edits[0]);
        assert_eq!(updated, "I saw the cat and teh cat.");
    }

    #[test]
    fn loads_optional_style_guide() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load_style_guide(dir.path()).is_none());
        let gph = dir.path().join(".gph");
        fs::create_dir_all(&gph).unwrap();
        fs::write(gph.join("style.md"), "Prefer Graphene over GPH.").unwrap();
        assert_eq!(
            load_style_guide(dir.path()).as_deref(),
            Some("Prefer Graphene over GPH.")
        );
    }
}
