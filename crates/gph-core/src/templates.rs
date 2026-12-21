use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use chrono::Local;
use serde::{Deserialize, Serialize};

use crate::vault::Vault;

/// Metadata for a reusable template discovered in the vault's `templates/` folder.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TemplateInfo {
    /// Vault-relative path (e.g. `templates/meeting.md`).
    pub path: String,
    /// Display name (file stem without `.md`).
    pub name: String,
}

/// Key-value frontmatter property entry preserving arbitrary YAML keys.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FrontmatterProperty {
    pub key: String,
    pub value: String,
}

/// Expand template variables (`{{title}}`, `{{date}}`, `{{date:FMT}}`, `{{time}}`, `{{cursor}}`).
pub fn render_template(template: &str, title: &str) -> String {
    let now = Local::now();
    let mut out = template
        .replace("{{title}}", title)
        .replace("{{date}}", &now.format("%Y-%m-%d").to_string())
        .replace("{{time}}", &now.format("%H:%M").to_string())
        .replace("{{cursor}}", "");

    // Expand custom `{{date:FORMAT}}` tokens.
    while let Some(start) = out.find("{{date:") {
        let rest = &out[start + 7..];
        let Some(end) = rest.find("}}") else {
            break;
        };
        let fmt = rest[..end].trim();
        let formatted = if fmt.is_empty() {
            now.format("%Y-%m-%d").to_string()
        } else {
            now.format(fmt).to_string()
        };
        out.replace_range(start..start + 7 + end + 2, &formatted);
    }

    out
}

/// List all `.md` template files inside `vault.config().templates_dir`.
pub fn list_templates(vault: &Vault) -> Result<Vec<TemplateInfo>> {
    let dir_rel = vault.config().templates_dir.trim_matches('/');
    if dir_rel.is_empty() {
        return Ok(Vec::new());
    }
    let dir_abs = vault.resolve_path(dir_rel)?;
    if !dir_abs.is_dir() {
        return Ok(Vec::new());
    }

    let mut out = Vec::new();
    for entry in fs::read_dir(&dir_abs)
        .with_context(|| format!("failed to read templates dir {}", dir_abs.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_md = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("md"));
        if !is_md {
            continue;
        }
        let name = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("template")
            .to_string();
        let rel = format!("{dir_rel}/{}", entry.file_name().to_string_lossy());
        out.push(TemplateInfo { path: rel, name });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

/// Load and render a template file from the vault by path or stem name.
pub fn load_and_render_template(vault: &Vault, template_ref: &str, title: &str) -> Result<String> {
    let rel = if template_ref.contains('/') || template_ref.ends_with(".md") {
        template_ref.to_string()
    } else {
        let dir = vault.config().templates_dir.trim_matches('/');
        format!("{dir}/{template_ref}.md")
    };
    let raw = vault.read_note(&rel)?;
    Ok(render_template(&raw, title))
}

/// Extract ordered top-level YAML frontmatter properties as `(key, value)` strings,
/// preserving unknown keys intact for round-trip editing.
pub fn parse_frontmatter_properties(raw: &str) -> (Vec<FrontmatterProperty>, String) {
    let Some((yaml, body)) = split_frontmatter_raw(raw) else {
        return (Vec::new(), raw.to_string());
    };
    let mut props = Vec::new();
    for line in yaml.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with('-') {
            continue;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim();
            if !key.is_empty() {
                props.push(FrontmatterProperty {
                    key: key.to_string(),
                    value: v.trim().to_string(),
                });
            }
        }
    }
    (props, body.to_string())
}

/// Update or insert a single frontmatter property while preserving all other keys and body.
pub fn set_frontmatter_property(raw: &str, key: &str, value: &str) -> String {
    let clean_key = key.trim();
    if clean_key.is_empty() {
        return raw.to_string();
    }
    let clean_val = value.trim();

    if let Some((yaml, body)) = split_frontmatter_raw(raw) {
        let mut updated_lines = Vec::new();
        let mut replaced = false;
        for line in yaml.lines() {
            let trimmed = line.trim();
            if let Some((k, _)) = trimmed.split_once(':') {
                if !trimmed.starts_with('#')
                    && !trimmed.starts_with('-')
                    && k.trim().eq_ignore_ascii_case(clean_key)
                {
                    updated_lines.push(format!("{clean_key}: {clean_val}"));
                    replaced = true;
                    continue;
                }
            }
            updated_lines.push(line.to_string());
        }
        if !replaced {
            updated_lines.push(format!("{clean_key}: {clean_val}"));
        }
        format!("---\n{}\n---\n{}", updated_lines.join("\n"), body)
    } else {
        format!("---\n{clean_key}: {clean_val}\n---\n{raw}")
    }
}

/// Remove a top-level frontmatter property while preserving all other keys and body.
pub fn remove_frontmatter_property(raw: &str, key: &str) -> String {
    let clean_key = key.trim();
    let Some((yaml, body)) = split_frontmatter_raw(raw) else {
        return raw.to_string();
    };
    let kept: Vec<&str> = yaml
        .lines()
        .filter(|line| {
            let trimmed = line.trim();
            if trimmed.starts_with('#') || trimmed.starts_with('-') {
                return true;
            }
            match trimmed.split_once(':') {
                Some((k, _)) => !k.trim().eq_ignore_ascii_case(clean_key),
                None => true,
            }
        })
        .collect();
    if kept.iter().all(|l| l.trim().is_empty()) {
        body.to_string()
    } else {
        format!("---\n{}\n---\n{}", kept.join("\n"), body)
    }
}

fn split_frontmatter_raw(raw: &str) -> Option<(&str, &str)> {
    let normalized = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let after_open = normalized
        .strip_prefix("---\n")
        .or_else(|| normalized.strip_prefix("---\r\n"))?;
    let mut offset = 0;
    for line in after_open.split_inclusive('\n') {
        let trimmed = line.trim_end_matches(&['\r', '\n'][..]);
        if trimmed == "---" || trimmed == "..." {
            let yaml = &after_open[..offset];
            let body = &after_open[offset + line.len()..];
            return Some((yaml, body));
        }
        offset += line.len();
    }
    None
}

#[allow(dead_code)]
fn _keep_path_import(_: &Path) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_template_variables() {
        let out = render_template("# {{title}}\nDate: {{date}}\nCustom: {{date:%Y}}\nTime: {{time}}{{cursor}}", "My Note");
        assert!(out.starts_with("# My Note\n"));
        assert!(!out.contains("{{"));
    }

    #[test]
    fn roundtrips_frontmatter_properties_preserving_unknown_keys() {
        let raw = "---\ntitle: Hello\ncustom_flag: true\n---\nBody text.\n";
        let (props, body) = parse_frontmatter_properties(raw);
        assert_eq!(props.len(), 2);
        assert_eq!(body, "Body text.\n");

        let updated = set_frontmatter_property(raw, "status", "draft");
        assert!(updated.contains("title: Hello"));
        assert!(updated.contains("custom_flag: true"));
        assert!(updated.contains("status: draft"));

        let removed = remove_frontmatter_property(&updated, "title");
        assert!(!removed.contains("title: Hello"));
        assert!(removed.contains("custom_flag: true"));
        assert!(removed.contains("status: draft"));
    }
}
