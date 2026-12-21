use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::index::TagCount;

/// Heading entry extracted from a Markdown document for Outline / TOC panels.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HeadingItem {
    pub level: u8,
    pub text: String,
    /// 1-based line number in the raw Markdown source.
    pub line: usize,
}

/// Nested tag tree node (e.g. `project/graphene/ui`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TagTreeNode {
    /// Segment name (e.g. `graphene`).
    pub name: String,
    /// Full slash-delimited tag path (e.g. `project/graphene`).
    pub full_path: String,
    /// Total count of notes matching this tag or any descendant.
    pub count: usize,
    pub children: Vec<TagTreeNode>,
}

/// Extract ATX headings (`# H1` through `###### H6`) with 1-based line numbers,
/// skipping YAML frontmatter and fenced code blocks.
pub fn extract_headings(markdown: &str) -> Vec<HeadingItem> {
    let mut out = Vec::new();
    let mut fence: Option<char> = None;
    let mut in_fm = markdown.starts_with("---\n") || markdown.starts_with("---\r\n");

    for (idx, line) in markdown.lines().enumerate() {
        let trimmed = line.trim();
        if in_fm {
            if idx > 0 && (trimmed == "---" || trimmed == "...") {
                in_fm = false;
            }
            continue;
        }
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

        let hashes = trimmed.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) {
            let after = &trimmed[hashes..];
            if after.starts_with(' ') || after.starts_with('\t') {
                let text = after.trim().trim_end_matches('#').trim().to_string();
                if !text.is_empty() {
                    out.push(HeadingItem {
                        level: hashes as u8,
                        text,
                        line: idx + 1,
                    });
                }
            }
        }
    }

    out
}

/// Build a sorted nested tag tree from flat `TagCount` entries split on `/`.
pub fn build_tag_tree(tags: &[TagCount]) -> Vec<TagTreeNode> {
    #[derive(Default)]
    struct RawNode {
        full_path: String,
        direct_count: usize,
        children: BTreeMap<String, RawNode>,
    }

    fn insert(map: &mut BTreeMap<String, RawNode>, parts: &[&str], full: &str, count: usize, prefix: &str) {
        if parts.is_empty() {
            return;
        }
        let seg = parts[0];
        let next_path = if prefix.is_empty() {
            seg.to_string()
        } else {
            format!("{prefix}/{seg}")
        };
        let entry = map.entry(seg.to_string()).or_insert_with(|| RawNode {
            full_path: next_path.clone(),
            ..Default::default()
        });
        if parts.len() == 1 {
            entry.direct_count += count;
            entry.full_path = full.to_string();
        } else {
            insert(&mut entry.children, &parts[1..], full, count, &next_path);
        }
    }

    fn finalize(map: BTreeMap<String, RawNode>) -> Vec<TagTreeNode> {
        map.into_iter()
            .map(|(name, raw)| {
                let children = finalize(raw.children);
                let child_sum: usize = children.iter().map(|c| c.count).sum();
                TagTreeNode {
                    name,
                    full_path: raw.full_path,
                    count: raw.direct_count + child_sum,
                    children,
                }
            })
            .collect()
    }

    let mut root: BTreeMap<String, RawNode> = BTreeMap::new();
    for tc in tags {
        let clean = tc.tag.trim().trim_start_matches('#');
        if clean.is_empty() {
            continue;
        }
        let parts: Vec<&str> = clean.split('/').filter(|p| !p.is_empty()).collect();
        insert(&mut root, &parts, clean, tc.count, "");
    }
    finalize(root)
}

/// Rename inline `#old_tag` (and nested `#old_tag/...` children) inside Markdown prose,
/// skipping YAML frontmatter and fenced code blocks.
pub fn rewrite_tag_in_markdown(raw: &str, old_tag: &str, new_tag: &str) -> (String, usize) {
    let old_clean = old_tag.trim().trim_start_matches('#');
    let new_clean = new_tag.trim().trim_start_matches('#');
    if old_clean.is_empty() || new_clean.is_empty() || old_clean == new_clean {
        return (raw.to_string(), 0);
    }

    let mut out = String::with_capacity(raw.len());
    let mut total = 0usize;
    let mut fence: Option<char> = None;
    let mut in_fm = raw.starts_with("---\n") || raw.starts_with("---\r\n");

    for (idx, line) in raw.split_inclusive('\n').enumerate() {
        let trimmed = line.trim();
        if in_fm {
            out.push_str(line);
            if idx > 0 && (trimmed == "---" || trimmed == "...") {
                in_fm = false;
            }
            continue;
        }
        if let Some(fc) = fence {
            out.push_str(line);
            if trimmed.starts_with(&fc.to_string().repeat(3)) {
                fence = None;
            }
            continue;
        }
        if trimmed.starts_with("```") {
            fence = Some('`');
            out.push_str(line);
            continue;
        }
        if trimmed.starts_with("~~~") {
            fence = Some('~');
            out.push_str(line);
            continue;
        }

        let (rewritten, count) = rewrite_tag_in_line(line, old_clean, new_clean);
        out.push_str(&rewritten);
        total += count;
    }

    (out, total)
}

fn rewrite_tag_in_line(line: &str, old_tag: &str, new_tag: &str) -> (String, usize) {
    let mut out = String::with_capacity(line.len());
    let mut count = 0usize;
    let mut in_code = false;
    let mut i = 0usize;
    let bytes = line.as_bytes();

    while i < bytes.len() {
        if bytes[i] == b'`' {
            in_code = !in_code;
            out.push('`');
            i += 1;
            continue;
        }
        if !in_code && bytes[i] == b'#' {
            let prev_ok = line[..i]
                .chars()
                .next_back()
                .map_or(true, |c| c.is_whitespace() || matches!(c, '(' | '[' | '{' | ',' | ';' | ':'));
            let after = &line[i + 1..];
            if prev_ok && after.starts_with(old_tag) {
                let boundary = &after[old_tag.len()..];
                let next_char = boundary.chars().next();
                let is_exact_or_child = match next_char {
                    None => true,
                    Some(c) => c == '/' || c.is_whitespace() || matches!(c, ')' | ']' | '}' | ',' | '.' | ';' | ':'),
                };
                if is_exact_or_child {
                    out.push('#');
                    out.push_str(new_tag);
                    i += 1 + old_tag.len();
                    count += 1;
                    continue;
                }
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    (out, count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_headings_skipping_code_and_frontmatter() {
        let md = "---\n# not heading\n---\n# Intro\n## Details\n```\n# code\n```\n### End\n";
        let hs = extract_headings(md);
        assert_eq!(hs.len(), 3);
        assert_eq!(hs[0], HeadingItem { level: 1, text: "Intro".into(), line: 4 });
        assert_eq!(hs[1].level, 2);
        assert_eq!(hs[2].text, "End");
    }

    #[test]
    fn builds_nested_tag_tree_with_cumulative_counts() {
        let tags = vec![
            TagCount { tag: "work/rust".into(), count: 3 },
            TagCount { tag: "work/ui".into(), count: 2 },
            TagCount { tag: "notes".into(), count: 1 },
        ];
        let tree = build_tag_tree(&tags);
        assert_eq!(tree.len(), 2);
        let work = tree.iter().find(|n| n.name == "work").unwrap();
        assert_eq!(work.count, 5);
        assert_eq!(work.children.len(), 2);
    }

    #[test]
    fn rewrites_tags_and_children_skipping_code() {
        let raw = "See #work and #work/ui.\n```\n#work\n```\nInline `#work` ok.\n";
        let (out, count) = rewrite_tag_in_markdown(raw, "work", "proj");
        assert_eq!(count, 2);
        assert!(out.contains("See #proj and #proj/ui."));
        assert!(out.contains("```\n#work\n```"));
        assert!(out.contains("`#work`"));
    }
}
