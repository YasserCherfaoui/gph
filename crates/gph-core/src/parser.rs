use std::collections::BTreeSet;
use std::path::Path;

use pulldown_cmark::{Event, HeadingLevel, Parser, Tag, TagEnd};
use serde::{Deserialize, Serialize};

/// Parsed YAML frontmatter extracted from the top of a Markdown file.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Frontmatter {
    pub title: Option<String>,
    pub tags: Vec<String>,
    pub raw: String,
}

/// A parsed `[[wiki-link]]` reference inside a Markdown note.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WikiLink {
    /// Target note name or path (before any `#` heading or `|` alias).
    pub target: String,
    /// Optional heading anchor after `#`.
    pub heading: Option<String>,
    /// Optional display alias after `|`.
    pub alias: Option<String>,
    /// Optional single-line surrounding context snippet where this link appeared.
    #[serde(default)]
    pub context: Option<String>,
}

/// Parsed representation of a Markdown note.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ParsedNote {
    pub title: String,
    pub frontmatter: Option<Frontmatter>,
    /// Deduplicated, sorted tag names without leading `#`.
    pub tags: Vec<String>,
    pub wiki_links: Vec<WikiLink>,
    /// Body content after frontmatter (used for FTS indexing).
    pub body: String,
}

/// Parse frontmatter, title, `#tags`, and `[[wiki-links]]` from a Markdown note.
/// Code blocks and inline code spans are ignored when extracting tags and wiki-links.
pub fn parse_note(rel_path: &str, raw: &str) -> ParsedNote {
    let (frontmatter, body) = extract_frontmatter(raw);
    let mut tags = BTreeSet::new();
    if let Some(ref fm) = frontmatter {
        for tag in &fm.tags {
            let clean = tag.trim().trim_start_matches('#');
            if !clean.is_empty() {
                tags.insert(clean.to_string());
            }
        }
    }

    let mut wiki_links = Vec::new();
    let mut first_h1: Option<String> = None;
    let mut in_h1 = false;
    let mut h1_buf = String::new();
    let mut in_code_block = false;
    let mut text_buf = String::new();

    let flush_text = |buf: &mut String, links: &mut Vec<WikiLink>, tag_set: &mut BTreeSet<String>| {
        if !buf.is_empty() {
            extract_wiki_links(buf, links);
            extract_inline_tags(buf, tag_set);
            buf.clear();
        }
    };

    let parser = Parser::new(body);
    for event in parser {
        match event {
            Event::Start(Tag::CodeBlock(_)) => {
                flush_text(&mut text_buf, &mut wiki_links, &mut tags);
                in_code_block = true;
            }
            Event::End(TagEnd::CodeBlock) => in_code_block = false,
            Event::Start(Tag::Heading {
                level: HeadingLevel::H1,
                ..
            }) => {
                flush_text(&mut text_buf, &mut wiki_links, &mut tags);
                if first_h1.is_none() {
                    in_h1 = true;
                    h1_buf.clear();
                }
            }
            Event::End(TagEnd::Heading(HeadingLevel::H1)) => {
                flush_text(&mut text_buf, &mut wiki_links, &mut tags);
                if in_h1 {
                    let trimmed = h1_buf.trim();
                    if !trimmed.is_empty() {
                        first_h1 = Some(trimmed.to_string());
                    }
                    in_h1 = false;
                }
            }
            Event::Text(text) => {
                if in_h1 {
                    h1_buf.push_str(&text);
                }
                if !in_code_block {
                    text_buf.push_str(&text);
                }
            }
            Event::Code(code) => {
                flush_text(&mut text_buf, &mut wiki_links, &mut tags);
                if in_h1 {
                    h1_buf.push_str(&code);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if !in_code_block {
                    text_buf.push('\n');
                }
            }
            _ => {
                flush_text(&mut text_buf, &mut wiki_links, &mut tags);
            }
        }
    }
    flush_text(&mut text_buf, &mut wiki_links, &mut tags);

    let stem = Path::new(rel_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(rel_path)
        .to_string();

    let title = frontmatter
        .as_ref()
        .and_then(|fm| fm.title.clone())
        .filter(|t| !t.trim().is_empty())
        .or(first_h1)
        .unwrap_or(stem);

    ParsedNote {
        title,
        frontmatter,
        tags: tags.into_iter().collect(),
        wiki_links,
        body: body.to_string(),
    }
}

/// Extract optional leading YAML frontmatter delimited by `---`.
fn extract_frontmatter(raw: &str) -> (Option<Frontmatter>, &str) {
    let normalized_start = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let after_open = if let Some(rest) = normalized_start.strip_prefix("---\n") {
        rest
    } else if let Some(rest) = normalized_start.strip_prefix("---\r\n") {
        rest
    } else {
        return (None, normalized_start);
    };

    let mut offset = 0;
    let mut closing_end = None;
    for line in after_open.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed == "---" || trimmed == "..." {
            closing_end = Some((offset, offset + line.len()));
            break;
        }
        offset += line.len();
    }

    let Some((yaml_end, body_start)) = closing_end else {
        return (None, normalized_start);
    };

    let fm_raw = &after_open[..yaml_end];
    let body = &after_open[body_start..];
    let mut fm = Frontmatter {
        title: None,
        tags: Vec::new(),
        raw: fm_raw.to_string(),
    };

    let mut in_tags_list = false;
    for line in fm_raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if in_tags_list {
            if let Some(item) = trimmed.strip_prefix("- ") {
                let cleaned = unquote(item.trim());
                if !cleaned.is_empty() {
                    fm.tags.push(cleaned);
                }
                continue;
            } else {
                in_tags_list = false;
            }
        }
        if let Some((key, val)) = trimmed.split_once(':') {
            let k = key.trim().to_ascii_lowercase();
            let v = val.trim();
            match k.as_str() {
                "title" => {
                    let cleaned = unquote(v);
                    if !cleaned.is_empty() {
                        fm.title = Some(cleaned);
                    }
                }
                "tags" => {
                    if v.is_empty() {
                        in_tags_list = true;
                    } else if let Some(inner) = v.strip_prefix('[').and_then(|s| s.strip_suffix(']'))
                    {
                        for item in inner.split(',') {
                            let cleaned = unquote(item.trim());
                            if !cleaned.is_empty() {
                                fm.tags.push(cleaned);
                            }
                        }
                    } else {
                        for item in v.split_whitespace() {
                            let cleaned = unquote(item.trim_matches(','));
                            if !cleaned.is_empty() {
                                fm.tags.push(cleaned);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    (Some(fm), body)
}

fn unquote(s: &str) -> String {
    let trimmed = s.trim();
    if let Some(inner) = trimmed
        .strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .or_else(|| trimmed.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')))
    {
        inner.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Extract `[[wiki-link]]` tokens from plain text, capturing the containing line as context.
fn extract_wiki_links(text: &str, out: &mut Vec<WikiLink>) {
    for raw_line in text.split('\n') {
        let context_line = raw_line.trim();
        let context = if context_line.is_empty() {
            None
        } else {
            let truncated: String = context_line.chars().take(140).collect();
            Some(truncated)
        };
        let mut rest = raw_line;
        while let Some(start) = rest.find("[[") {
            let after_open = &rest[start + 2..];
            let Some(end) = after_open.find("]]") else {
                break;
            };
            let inside = &after_open[..end];
            if !inside.trim().is_empty() {
                let (target_and_heading, alias) = match inside.split_once('|') {
                    Some((left, right)) => {
                        let a = right.trim();
                        (left.trim(), if a.is_empty() { None } else { Some(a.to_string()) })
                    }
                    None => (inside.trim(), None),
                };
                let (target, heading) = match target_and_heading.split_once('#') {
                    Some((t, h)) => {
                        let h_trim = h.trim();
                        (
                            t.trim().to_string(),
                            if h_trim.is_empty() {
                                None
                            } else {
                                Some(h_trim.to_string())
                            },
                        )
                    }
                    None => (target_and_heading.to_string(), None),
                };
                if !target.is_empty() {
                    out.push(WikiLink {
                        target,
                        heading,
                        alias,
                        context: context.clone(),
                    });
                }
            }
            rest = &after_open[end + 2..];
        }
    }
}

/// Extract inline `#tags` (including nested `#work/project` and Unicode tags) from plain text.
fn extract_inline_tags(text: &str, out: &mut BTreeSet<String>) {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (byte_idx, ch) = chars[i];
        if ch == '#' {
            let valid_before = if i == 0 {
                true
            } else {
                let prev = chars[i - 1].1;
                prev.is_whitespace() || matches!(prev, '(' | '[' | '{' | ',' | ';' | ':' | '"' | '\'')
            };
            if valid_before && i + 1 < chars.len() {
                let first_after = chars[i + 1].1;
                if is_tag_start(first_after) {
                    let start = byte_idx + ch.len_utf8();
                    let mut j = i + 1;
                    while j < chars.len() && is_tag_char(chars[j].1) {
                        j += 1;
                    }
                    let end = if j < chars.len() {
                        chars[j].0
                    } else {
                        text.len()
                    };
                    let tag = text[start..end].trim_end_matches(&['/', '.', '-'][..]);
                    if !tag.is_empty() && !tag.chars().all(|c| c.is_ascii_digit()) {
                        out.insert(tag.to_string());
                    }
                    i = j;
                    continue;
                }
            }
        }
        i += 1;
    }
}

fn is_tag_start(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn is_tag_char(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | '/')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_frontmatter_links_and_tags() {
        let md = r#"---
title: "Project Alpha"
tags: [rust, local-first]
---
# Heading Ignored Because Frontmatter Wins

See [[Design Doc]], [[daily/2026-12-21|Today]], and [[Spec#Goals|Goals]].
Working on #knowledge/base and #عربي.

```markdown
[[Ignored Link]] #ignored-tag
```
Inline `[[Also Ignored]] #not-a-tag` should be skipped.
"#;
        let parsed = parse_note("alpha.md", md);
        assert_eq!(parsed.title, "Project Alpha");
        assert_eq!(
            parsed.tags,
            vec!["knowledge/base", "local-first", "rust", "عربي"]
        );
        assert_eq!(parsed.wiki_links.len(), 3);
        assert_eq!(parsed.wiki_links[0].target, "Design Doc");
        assert_eq!(parsed.wiki_links[1].alias.as_deref(), Some("Today"));
        assert_eq!(parsed.wiki_links[2].heading.as_deref(), Some("Goals"));
    }

    #[test]
    fn falls_back_to_h1_then_stem() {
        let with_h1 = parse_note("foo.md", "# My H1 Title\n\nBody");
        assert_eq!(with_h1.title, "My H1 Title");

        let no_h1 = parse_note("dir/plain-name.md", "Just body text.");
        assert_eq!(no_h1.title, "plain-name");
    }

    #[test]
    fn supports_yaml_list_tags() {
        let md = "---\ntags:\n  - one\n  - two\n---\nHello";
        let parsed = parse_note("list.md", md);
        assert_eq!(parsed.tags, vec!["one", "two"]);
    }
}
