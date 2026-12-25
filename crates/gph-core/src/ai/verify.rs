//! AI fact-checking, Google Search grounding, vault-internal contradiction checks,
//! staleness detection, and deterministic Markdown citation/footnote formatting.

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{AiProvider, AiProviderKind, AiRequest, GroundingSource};
use crate::index::Index;

/// Verification verdict for a single claim.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ClaimVerdict {
    Supported,
    PartiallySupported,
    Disputed,
    InsufficientEvidence,
}

impl ClaimVerdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Supported => "Supported",
            Self::PartiallySupported => "Partially Supported",
            Self::Disputed => "Disputed",
            Self::InsufficientEvidence => "Insufficient Evidence",
        }
    }
}

/// Verification report for one claim extracted from a note.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ClaimReport {
    pub claim: String,
    pub verdict: ClaimVerdict,
    pub explanation: String,
    #[serde(default)]
    pub sources: Vec<GroundingSource>,
}

/// Complete verification result for a note.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq, Eq)]
pub struct VerifyResult {
    pub reports: Vec<ClaimReport>,
    pub web_grounded: bool,
    #[serde(default)]
    pub staleness_hints: Vec<String>,
}

pub fn verify_json_schema() -> serde_json::Value {
    json!({
        "type": "object",
        "properties": {
            "reports": {
                "type": "array",
                "items": {
                    "type": "object",
                    "properties": {
                        "claim": { "type": "string" },
                        "verdict": {
                            "type": "string",
                            "enum": ["supported", "partially_supported", "disputed", "insufficient_evidence"]
                        },
                        "explanation": { "type": "string" }
                    },
                    "required": ["claim", "verdict", "explanation"]
                }
            }
        },
        "required": ["reports"]
    })
}

pub fn build_verify_request(
    markdown: &str,
    vault_context: Option<&str>,
    enable_grounding: bool,
    model: &str,
) -> AiRequest {
    let mut system = String::from(
        "You are a rigorous fact-checker. Extract key factual claims from the note and assess each one. Return ONLY valid JSON matching the schema with verdicts: supported, partially_supported, disputed, or insufficient_evidence. Do NOT fabricate URLs.",
    );
    if let Some(ctx) = vault_context {
        if !ctx.trim().is_empty() {
            system.push_str("\n\nRelated vault notes for contradiction/duplicate checking:\n");
            system.push_str(ctx);
        }
    }
    AiRequest {
        system: Some(system),
        prompt: markdown.to_string(),
        model: model.to_string(),
        json_schema: if enable_grounding {
            None
        } else {
            Some(verify_json_schema())
        },
        enable_grounding,
        temperature: Some(0.1),
    }
}

/// Parse verification JSON and attach real grounding sources returned by the provider.
pub fn parse_verify_response(
    raw: &str,
    grounding_sources: &[GroundingSource],
    web_grounded: bool,
) -> Result<VerifyResult> {
    #[derive(Deserialize)]
    struct RawResp {
        reports: Vec<ClaimReport>,
    }

    let trimmed = raw.trim();
    let cleaned = if let Some(rest) = trimmed.strip_prefix("```") {
        let body = rest.split_once('\n').map(|(_, b)| b).unwrap_or(rest);
        body.trim_end_matches("```").trim()
    } else {
        trimmed
    };
    let mut parsed: RawResp = serde_json::from_str(cleaned)
        .map_err(|e| anyhow!("Invalid verification JSON: {e}"))?;
    if !grounding_sources.is_empty() {
        for r in &mut parsed.reports {
            if r.sources.is_empty() {
                r.sources = grounding_sources.to_vec();
            }
        }
    }
    Ok(VerifyResult {
        reports: parsed.reports,
        web_grounded,
        staleness_hints: Vec::new(),
    })
}

/// Format verified grounding sources as a clean Markdown `## Sources` section.
pub fn format_sources_section(sources: &[GroundingSource]) -> String {
    if sources.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n\n## Sources\n");
    for s in sources {
        let title = if s.title.trim().is_empty() {
            s.url.as_str()
        } else {
            s.title.trim()
        };
        out.push_str(&format!("- [{title}]({})\n", s.url.trim()));
    }
    out
}

/// Format verified grounding sources as Markdown footnote definitions.
pub fn format_footnotes(sources: &[GroundingSource]) -> String {
    if sources.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for (i, s) in sources.iter().enumerate() {
        let title = if s.title.trim().is_empty() {
            s.url.as_str()
        } else {
            s.title.trim()
        };
        out.push_str(&format!("[^{}]: [{}]({})\n", i + 1, title, s.url.trim()));
    }
    out
}

/// Offline heuristic scanning for time-sensitive claims that may grow stale.
pub fn collect_staleness_hints(markdown: &str) -> Vec<String> {
    let mut hints = Vec::new();
    for line in markdown.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with("```") {
            continue;
        }
        let lower = t.to_ascii_lowercase();
        let has_keyword = lower.contains("deprecated")
            || lower.contains("pricing")
            || lower.contains("latest version")
            || lower.contains("currently");
        let has_price = t.contains('$') && t.chars().any(|c| c.is_ascii_digit());
        if has_keyword || has_price {
            hints.push(t.chars().take(120).collect());
            if hints.len() >= 8 {
                break;
            }
        }
    }
    hints
}

/// Verify claims in `markdown`. Uses Google Search grounding when provider is Gemini
/// and `enable_grounding` is true; otherwise checks offline without web grounding.
pub fn verify_note(
    provider: &dyn AiProvider,
    model: &str,
    markdown: &str,
    vault_context: Option<&str>,
    enable_grounding: bool,
) -> Result<VerifyResult> {
    let use_web = enable_grounding && provider.kind() == AiProviderKind::Gemini;
    let req = build_verify_request(markdown, vault_context, use_web, model);
    let resp = provider.generate(&req)?;
    let mut result = parse_verify_response(&resp.text, &resp.sources, use_web)?;
    result.staleness_hints = collect_staleness_hints(markdown);
    Ok(result)
}

/// Check `markdown` against top FTS5-related notes in the vault for contradictions/duplicates.
pub fn check_vault_contradictions(
    provider: &dyn AiProvider,
    model: &str,
    note_path: &str,
    markdown: &str,
    index: &Index,
) -> Result<VerifyResult> {
    let query: String = markdown
        .split_whitespace()
        .filter(|w| w.len() > 4 && w.chars().all(|c| c.is_alphanumeric()))
        .take(5)
        .collect::<Vec<_>>()
        .join(" ");
    let context = if query.is_empty() {
        None
    } else {
        let hits = index.search(&query, 5).unwrap_or_default();
        let snippets: Vec<String> = hits
            .into_iter()
            .filter(|h| h.path != note_path)
            .map(|h| format!("- [[{}]]: {}", h.path, h.snippet.replace('\n', " ")))
            .collect();
        (!snippets.is_empty()).then(|| snippets.join("\n"))
    };
    verify_note(provider, model, markdown, context.as_deref(), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_verify_json_and_attaches_grounding_sources() {
        let raw = r#"{"reports":[{"claim":"Rust is memory safe","verdict":"supported","explanation":"Borrow checker enforces safety."}]}"#;
        let sources = vec![GroundingSource {
            title: "The Rust Book".to_string(),
            url: "https://doc.rust-lang.org/book/".to_string(),
        }];
        let res = parse_verify_response(raw, &sources, true).unwrap();
        assert!(res.web_grounded);
        assert_eq!(res.reports.len(), 1);
        assert_eq!(res.reports[0].verdict, ClaimVerdict::Supported);
        assert_eq!(res.reports[0].sources, sources);
    }

    #[test]
    fn formats_sources_and_footnotes() {
        let sources = vec![GroundingSource {
            title: "Rust".to_string(),
            url: "https://www.rust-lang.org".to_string(),
        }];
        let sec = format_sources_section(&sources);
        assert!(sec.contains("## Sources"));
        assert!(sec.contains("- [Rust](https://www.rust-lang.org)"));

        let fn_def = format_footnotes(&sources);
        assert_eq!(fn_def, "[^1]: [Rust](https://www.rust-lang.org)\n");
    }

    #[test]
    fn detects_staleness_hints() {
        let md = "The API costs $20/month.\nThis endpoint is deprecated.\nTimeless fact.";
        let hints = collect_staleness_hints(md);
        assert_eq!(hints.len(), 2);
    }
}
