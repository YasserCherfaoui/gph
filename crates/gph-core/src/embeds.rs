use std::collections::HashSet;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::vault::Vault;

/// Classified type of an Obsidian `![[...]]` embed target.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum EmbedKind {
    Image,
    Pdf,
    Audio,
    Note,
}

/// Parsed Obsidian `![[target#heading|alias]]` embed reference.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct EmbedRef {
    pub target: String,
    pub heading: Option<String>,
    pub alias: Option<String>,
    pub kind: EmbedKind,
}

/// Classify a file/note target by extension.
pub fn classify_embed(target: &str) -> EmbedKind {
    let ext = Path::new(target.trim())
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    match ext.as_deref() {
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp") => EmbedKind::Image,
        Some("pdf") => EmbedKind::Pdf,
        Some("mp3" | "wav" | "m4a" | "ogg" | "flac") => EmbedKind::Audio,
        _ => EmbedKind::Note,
    }
}

/// Extract `![[...]]` embed references from Markdown text (skipping code fences).
pub fn parse_embeds(markdown: &str) -> Vec<EmbedRef> {
    let mut out = Vec::new();
    let mut fence: Option<char> = None;

    for line in markdown.lines() {
        let trimmed = line.trim_start();
        if let Some(fc) = fence {
            if trimmed.starts_with(&fc.to_string().repeat(3)) {
                fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            fence = Some('`');
            continue;
        }
        if trimmed.starts_with("~~~") {
            fence = Some('~');
            continue;
        }

        let mut rest = line;
        while let Some(start) = rest.find("![[") {
            let after = &rest[start + 3..];
            let Some(end) = after.find("]]") else {
                break;
            };
            let inside = after[..end].trim();
            if !inside.is_empty() {
                let (target_and_h, alias) = match inside.split_once('|') {
                    Some((l, r)) => {
                        let a = r.trim();
                        (l.trim(), (!a.is_empty()).then(|| a.to_string()))
                    }
                    None => (inside, None),
                };
                let (target, heading) = match target_and_h.split_once('#') {
                    Some((t, h)) => {
                        let ht = h.trim();
                        (t.trim().to_string(), (!ht.is_empty()).then(|| ht.to_string()))
                    }
                    None => (target_and_h.to_string(), None),
                };
                if !target.is_empty() {
                    let kind = classify_embed(&target);
                    out.push(EmbedRef {
                        target,
                        heading,
                        alias,
                        kind,
                    });
                }
            }
            rest = &after[end + 2..];
        }
    }

    out
}

/// Resolve an embed target path against the active note directory, vault root, and `attachments_dir`.
pub fn resolve_embed_path(
    vault: &Vault,
    active_note_rel: &str,
    target: &str,
) -> Option<PathBuf> {
    let clean = target.trim().replace('\\', "/");
    if clean.is_empty() || clean.contains("..") {
        return None;
    }

    let mut candidates = Vec::new();
    // 1. Direct vault-relative path
    candidates.push(clean.clone());
    // 2. Relative to active note's directory
    if let Some(parent) = Path::new(active_note_rel).parent() {
        let p = parent.to_string_lossy().replace('\\', "/");
        if !p.is_empty() {
            candidates.push(format!("{p}/{clean}"));
        }
    }
    // 3. Inside configured attachments folder
    let attach_dir = vault.config().attachments_dir.trim_matches('/');
    if !attach_dir.is_empty() {
        candidates.push(format!("{attach_dir}/{clean}"));
    }
    // 4. Add `.md` suffix if it looks like a note embed
    if classify_embed(&clean) == EmbedKind::Note && !clean.to_ascii_lowercase().ends_with(".md") {
        let with_md = format!("{clean}.md");
        candidates.push(with_md.clone());
        if let Some(parent) = Path::new(active_note_rel).parent() {
            let p = parent.to_string_lossy().replace('\\', "/");
            if !p.is_empty() {
                candidates.push(format!("{p}/{with_md}"));
            }
        }
    }

    for cand in candidates {
        if let Ok(abs) = vault.resolve_path(&cand) {
            if abs.is_file() {
                return Some(abs);
            }
        }
    }
    None
}

/// Resolve a note transclusion (`![[other-note]]` or `![[other-note#Heading]]`) safely with cycle detection.
pub fn resolve_transclusion(
    vault: &Vault,
    active_note_rel: &str,
    target: &str,
    heading: Option<&str>,
    visited: &mut HashSet<String>,
    max_depth: usize,
) -> Option<String> {
    if visited.len() >= max_depth {
        return Some("… (max embed depth reached)".to_string());
    }
    let abs = resolve_embed_path(vault, active_note_rel, target)?;
    let key = abs.to_string_lossy().to_string();
    if !visited.insert(key.clone()) {
        return Some(format!("↻ (cyclic embed: {target})"));
    }
    let raw = std::fs::read_to_string(&abs).ok()?;
    let excerpt = match heading {
        Some(h) => extract_heading_section(&raw, h).unwrap_or_else(|| raw.clone()),
        None => raw,
    };
    visited.remove(&key);
    Some(excerpt.trim().to_string())
}

fn extract_heading_section(markdown: &str, heading: &str) -> Option<String> {
    let target_lower = heading.trim().to_lowercase();
    let mut capturing = false;
    let mut target_level = 0usize;
    let mut lines = Vec::new();

    for line in markdown.lines() {
        let trimmed = line.trim();
        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' ') {
            let h_text = trimmed[hashes..].trim().to_lowercase();
            if capturing && hashes <= target_level {
                break;
            }
            if !capturing && h_text == target_lower {
                capturing = true;
                target_level = hashes;
                lines.push(line);
                continue;
            }
        }
        if capturing {
            lines.push(line);
        }
    }

    (!lines.is_empty()).then(|| lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_classifies_embeds() {
        let md = "![[shot.png|UI]]\n![[doc.pdf]]\n![[clip.mp3]]\n![[Notes#Plan]]\n";
        let embeds = parse_embeds(md);
        assert_eq!(embeds.len(), 4);
        assert_eq!(embeds[0].kind, EmbedKind::Image);
        assert_eq!(embeds[0].alias.as_deref(), Some("UI"));
        assert_eq!(embeds[1].kind, EmbedKind::Pdf);
        assert_eq!(embeds[2].kind, EmbedKind::Audio);
        assert_eq!(embeds[3].kind, EmbedKind::Note);
        assert_eq!(embeds[3].heading.as_deref(), Some("Plan"));
    }

    #[test]
    fn extracts_heading_section() {
        let md = "# Top\nIntro\n## Plan\nStep 1\nStep 2\n## Other\nIgnored\n";
        let sec = extract_heading_section(md, "plan").unwrap();
        assert!(sec.contains("Step 1"));
        assert!(!sec.contains("Ignored"));
    }
}
