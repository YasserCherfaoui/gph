//! AI Mermaid diagram generation, single-retry syntax repair,
//! note-to-diagram synthesis, and diagram-to-prose explanation.

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::{AiProvider, AiRequest};

/// Target Mermaid dialect constraint.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum MermaidDialect {
    /// Constrained to `flowchart`/`graph` (`TD`/`LR`/`TB`/`RL`) for lightweight native renderers.
    FlowchartOnly,
    /// Full Mermaid suite (sequence, ER, state, class, gantt, gitGraph, mindmap, etc.).
    #[default]
    Full,
}

impl MermaidDialect {
    pub fn constraint(self) -> &'static str {
        match self {
            Self::FlowchartOnly => {
                "Use ONLY `flowchart TD` or `flowchart LR` syntax with simple node IDs and arrows (`-->`). Do NOT use sequence, gantt, ER, or C4 syntax."
            }
            Self::Full => {
                "Choose the best Mermaid diagram type (flowchart, sequenceDiagram, stateDiagram-v2, erDiagram, classDiagram, gantt, gitGraph, pie, mindmap, timeline)."
            }
        }
    }
}

/// Extract the clean Mermaid body from an LLM response (stripping fences and surrounding prose).
pub fn extract_mermaid_block(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some(idx) = trimmed.find("```mermaid") {
        let after = &trimmed[idx + "```mermaid".len()..];
        let body = after.split_once('\n').map(|(_, b)| b).unwrap_or(after);
        if let Some(end) = body.find("```") {
            return body[..end].trim().to_string();
        }
        return body.trim().to_string();
    }
    if let Some(idx) = trimmed.find("```") {
        let after = &trimmed[idx + 3..];
        let body = after.split_once('\n').map(|(_, b)| b).unwrap_or(after);
        if let Some(end) = body.find("```") {
            return body[..end].trim().to_string();
        }
        return body.trim().to_string();
    }
    trimmed.to_string()
}

/// Wrap raw Mermaid code in a fenced ```` ```mermaid ```` block.
pub fn wrap_mermaid_fence(code: &str) -> String {
    format!("```mermaid\n{}\n```", code.trim())
}

pub fn build_generate_request(idea: &str, dialect: MermaidDialect, model: &str) -> AiRequest {
    let system = format!(
        "You are an expert Mermaid diagram author. {}\nReturn ONLY a single ```mermaid fenced code block with no extra prose.",
        dialect.constraint()
    );
    AiRequest {
        system: Some(system),
        prompt: idea.to_string(),
        model: model.to_string(),
        temperature: Some(0.2),
        ..Default::default()
    }
}

pub fn build_repair_request(
    broken_mermaid: &str,
    parser_error: &str,
    dialect: MermaidDialect,
    model: &str,
) -> AiRequest {
    let system = format!(
        "Repair the broken Mermaid diagram so it parses cleanly. {}\nReturn ONLY a single ```mermaid fenced code block.",
        dialect.constraint()
    );
    let prompt = format!(
        "Broken diagram:\n```mermaid\n{broken_mermaid}\n```\n\nParser error:\n{parser_error}"
    );
    AiRequest {
        system: Some(system),
        prompt,
        model: model.to_string(),
        temperature: Some(0.1),
        ..Default::default()
    }
}

pub fn generate_mermaid(
    provider: &dyn AiProvider,
    model: &str,
    idea: &str,
    dialect: MermaidDialect,
) -> Result<String> {
    let req = build_generate_request(idea, dialect, model);
    let resp = provider.generate(&req)?;
    Ok(extract_mermaid_block(&resp.text))
}

pub fn repair_mermaid(
    provider: &dyn AiProvider,
    model: &str,
    broken_mermaid: &str,
    parser_error: &str,
    dialect: MermaidDialect,
) -> Result<String> {
    let req = build_repair_request(broken_mermaid, parser_error, dialect, model);
    let resp = provider.generate(&req)?;
    Ok(extract_mermaid_block(&resp.text))
}

/// Generate a visual overview diagram summarizing a note or section.
pub fn note_to_diagram(
    provider: &dyn AiProvider,
    model: &str,
    markdown: &str,
    dialect: MermaidDialect,
) -> Result<String> {
    let prompt = format!(
        "Create a clear, concise visual overview diagram summarizing the structure and key relationships of this note:\n\n{markdown}"
    );
    generate_mermaid(provider, model, &prompt, dialect)
}

/// Explain an existing Mermaid diagram as clear bullet points.
pub fn explain_mermaid(provider: &dyn AiProvider, model: &str, mermaid_code: &str) -> Result<String> {
    let req = AiRequest {
        system: Some(
            "Explain the provided Mermaid diagram clearly as concise Markdown bullet points."
                .to_string(),
        ),
        prompt: format!("```mermaid\n{mermaid_code}\n```"),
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
    fn extracts_mermaid_block_from_prose() {
        let raw = "Sure! Here is your diagram:\n\n```mermaid\nflowchart TD\n  A[Start] --> B[End]\n```\n\nHope that helps.";
        let body = extract_mermaid_block(raw);
        assert_eq!(body, "flowchart TD\n  A[Start] --> B[End]");
        assert_eq!(
            wrap_mermaid_fence(&body),
            "```mermaid\nflowchart TD\n  A[Start] --> B[End]\n```"
        );
    }

    #[test]
    fn dialect_prompt_constrains_flowchart_only() {
        let req = build_generate_request("Login flow", MermaidDialect::FlowchartOnly, "m");
        assert!(req.system.unwrap().contains("ONLY `flowchart TD` or `flowchart LR`"));
    }
}
