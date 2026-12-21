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
    /// Optional heading anchor after `#` (excluding `#^block-id`).
    pub heading: Option<String>,
    /// Optional block anchor ID after `#^` (without the leading `^`).
    #[serde(default)]
    pub block_id: Option<String>,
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

/// Rewrite matching `[[wiki-links]]` from `old_path` to `new_path`, preserving
/// `#heading`, `#^block-id`, `|alias`, YAML frontmatter, fenced code blocks, and inline code spans.
/// Returns `(updated_content, replacement_count)`.
pub fn rewrite_wiki_links(raw: &str, old_path: &str, new_path: &str) -> (String, usize) {
    let old_no_ext = old_path
        .replace('\\', "/")
        .strip_suffix(".md")
        .unwrap_or(old_path)
        .trim_matches('/')
        .to_string();
    let old_stem = Path::new(&old_no_ext)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&old_no_ext)
        .to_string();
    let new_no_ext = new_path
        .replace('\\', "/")
        .strip_suffix(".md")
        .unwrap_or(new_path)
        .trim_matches('/')
        .to_string();
    let new_stem = Path::new(&new_no_ext)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&new_no_ext)
        .to_string();

    let (frontmatter_len, _body) = match extract_frontmatter(raw) {
        (Some(_), body) => (raw.len() - body.len(), body),
        (None, body) => (raw.len() - body.len(), body),
    };

    let mut out = String::with_capacity(raw.len());
    out.push_str(&raw[..frontmatter_len]);

    let mut fence_marker: Option<char> = None;
    let mut total_replaced = 0usize;

    for line in raw[frontmatter_len..].split_inclusive('\n') {
        let trimmed = line.trim_start();
        if let Some(fc) = fence_marker {
            out.push_str(line);
            if trimmed.starts_with(&fc.to_string().repeat(3)) {
                fence_marker = None;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            fence_marker = Some('`');
            out.push_str(line);
            continue;
        }
        if trimmed.starts_with("~~~") {
            fence_marker = Some('~');
            out.push_str(line);
            continue;
        }

        let (rewritten, count) =
            rewrite_wiki_links_in_line(line, &old_no_ext, &old_stem, &new_no_ext, &new_stem);
        out.push_str(&rewritten);
        total_replaced += count;
    }

    (out, total_replaced)
}

fn rewrite_wiki_links_in_line(
    line: &str,
    old_no_ext: &str,
    old_stem: &str,
    new_no_ext: &str,
    new_stem: &str,
) -> (String, usize) {
    let mut out = String::with_capacity(line.len());
    let mut count = 0usize;
    let mut i = 0usize;
    let mut in_code = false;
    let bytes = line.as_bytes();

    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_code = !in_code;
            out.push('`');
            i += 1;
            continue;
        }
        if !in_code && line[i..].starts_with("[[") {
            if let Some(rel_end) = line[i + 2..].find("]]") {
                let inside = &line[i + 2..i + 2 + rel_end];
                let (target_and_frag, alias_part) = match inside.split_once('|') {
                    Some((l, r)) => (l, Some(r)),
                    None => (inside, None),
                };
                let (target_raw, frag_part) = match target_and_frag.split_once('#') {
                    Some((t, f)) => (t, Some(f)),
                    None => (target_and_frag, None),
                };
                let target_trim = target_raw.trim().replace('\\', "/");
                let target_cmp = target_trim
                    .strip_suffix(".md")
                    .unwrap_or(&target_trim)
                    .trim_matches('/');

                let matches_full = target_cmp.eq_ignore_ascii_case(old_no_ext);
                let matches_stem = target_cmp.eq_ignore_ascii_case(old_stem);

                if matches_full || matches_stem {
                    let replacement_target = if matches_full && old_no_ext.contains('/') {
                        new_no_ext
                    } else if target_trim.contains('/') {
                        new_no_ext
                    } else {
                        new_stem
                    };
                    out.push_str("[[");
                    out.push_str(replacement_target);
                    if let Some(f) = frag_part {
                        out.push('#');
                        out.push_str(f);
                    }
                    if let Some(a) = alias_part {
                        out.push('|');
                        out.push_str(a);
                    }
                    out.push_str("]]");
                    count += 1;
                } else {
                    out.push_str(&line[i..i + 2 + rel_end + 2]);
                }
                i += 2 + rel_end + 2;
                continue;
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    (out, count)
}

/// Convert the first unlinked plain-text occurrence of `term` on 1-based `line_number`
/// into `[[target]]` (preserving original casing via `[[target|matched]]` when different).
pub fn linkify_mention(raw: &str, line_number: usize, term: &str, target: &str) -> Option<String> {
    if line_number == 0 || term.trim().is_empty() {
        return None;
    }
    let lines: Vec<&str> = raw.split_inclusive('\n').collect();
    let idx = line_number.checked_sub(1)?;
    let line = *lines.get(idx)?;
    let pos = find_unlinked_term(line, term)?;
    let matched = &line[pos..pos + term.len()];
    let replacement = if matched == target {
        format!("[[{target}]]")
    } else {
        format!("[[{target}|{matched}]]")
    };
    let mut new_line = String::with_capacity(line.len() + replacement.len());
    new_line.push_str(&line[..pos]);
    new_line.push_str(&replacement);
    new_line.push_str(&line[pos + matched.len()..]);

    let mut out = String::with_capacity(raw.len() + replacement.len());
    for (i, l) in lines.iter().enumerate() {
        if i == idx {
            out.push_str(&new_line);
        } else {
            out.push_str(l);
        }
    }
    Some(out)
}

/// Find the byte offset of the first plain-text, word-bounded occurrence of `term` in `line`
/// outside `[[...]]` wiki-links and `` `...` `` inline code spans.
pub(crate) fn find_unlinked_term(line: &str, term: &str) -> Option<usize> {
    let lower_term = term.to_lowercase();
    if lower_term.is_empty() {
        return None;
    }
    let mut i = 0usize;
    let mut in_code = false;
    let mut in_link = false;
    let bytes = line.as_bytes();

    while i < bytes.len() {
        if bytes[i] == b'`' && !in_link {
            in_code = !in_code;
            i += 1;
            continue;
        }
        if !in_code && line[i..].starts_with("[[") {
            in_link = true;
            i += 2;
            continue;
        }
        if !in_code && in_link && line[i..].starts_with("]]") {
            in_link = false;
            i += 2;
            continue;
        }
        if !in_code && !in_link && i + term.len() <= line.len() && line.is_char_boundary(i) {
            let end = i + term.len();
            if line.is_char_boundary(end) && line[i..end].to_lowercase() == lower_term {
                let prev_ok = line[..i]
                    .chars()
                    .next_back()
                    .map_or(true, |c| !c.is_alphanumeric() && c != '_');
                let next_ok = line[end..]
                    .chars()
                    .next()
                    .map_or(true, |c| !c.is_alphanumeric() && c != '_');
                if prev_ok && next_ok {
                    return Some(i);
                }
            }
        }
        i += line[i..].chars().next().map_or(1, char::len_utf8);
    }
    None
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
                let (target, heading, block_id) = match target_and_heading.split_once('#') {
                    Some((t, frag)) => {
                        let f_trim = frag.trim();
                        if let Some(bid) = f_trim.strip_prefix('^') {
                            let b = bid.trim();
                            (
                                t.trim().to_string(),
                                None,
                                if b.is_empty() { None } else { Some(b.to_string()) },
                            )
                        } else {
                            (
                                t.trim().to_string(),
                                if f_trim.is_empty() {
                                    None
                                } else {
                                    Some(f_trim.to_string())
                                },
                                None,
                            )
                        }
                    }
                    None => (target_and_heading.to_string(), None, None),
                };
                if !target.is_empty() {
                    out.push(WikiLink {
                        target,
                        heading,
                        block_id,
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

    #[test]
    fn parses_block_id_anchors() {
        let md = "See [[Design#^abc-123|Anchor]] and [[Spec#Goals]].";
        let parsed = parse_note("test.md", md);
        assert_eq!(parsed.wiki_links.len(), 2);
        assert_eq!(parsed.wiki_links[0].target, "Design");
        assert_eq!(parsed.wiki_links[0].heading, None);
        assert_eq!(parsed.wiki_links[0].block_id.as_deref(), Some("abc-123"));
        assert_eq!(parsed.wiki_links[0].alias.as_deref(), Some("Anchor"));
        assert_eq!(parsed.wiki_links[1].heading.as_deref(), Some("Goals"));
        assert_eq!(parsed.wiki_links[1].block_id, None);
    }

    #[test]
    fn rewrites_wiki_links_safely_preserving_code_and_frontmatter() {
        let raw = r#"---
title: "[[old-note]]"
---
Link [[old-note]], [[old-note#Intro|Read]], [[old-note#^b1]], and [[docs/old-note]].
```md
[[old-note]]
```
Inline `[[old-note]]` stays intact.
"#;
        let (updated, count) = rewrite_wiki_links(raw, "docs/old-note.md", "notes/new-note.md");
        assert_eq!(count, 4);
        assert!(updated.contains("title: \"[[old-note]]\""));
        assert!(updated.contains("[[new-note]]"));
        assert!(updated.contains("[[new-note#Intro|Read]]"));
        assert!(updated.contains("[[new-note#^b1]]"));
        assert!(updated.contains("[[notes/new-note]]"));
        assert!(updated.contains("```md\n[[old-note]]\n```"));
        assert!(updated.contains("`[[old-note]]`"));
    }

    #[test]
    fn linkifies_plain_text_mentions_only() {
        let raw = "First line\nTalked about Architecture today.\nAlready [[Architecture]].\n";
        let out = linkify_mention(raw, 2, "architecture", "Architecture").unwrap();
        assert!(out.contains("Talked about [[Architecture]] today."));
        assert!(linkify_mention(raw, 3, "Architecture", "Architecture").is_none());
    }
}
