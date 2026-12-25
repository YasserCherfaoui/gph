use crate::templates::parse_frontmatter_properties;

/// Privacy filter ensuring ignored directories, `ai_ignore` globs, and notes with
/// frontmatter `ai: false` never leave the user's machine.
#[derive(Debug, Clone, Default)]
pub struct ContextGuard {
    ignored_dirs: Vec<String>,
    ai_ignore: Vec<String>,
}

impl ContextGuard {
    pub fn new(ignored_dirs: Vec<String>, ai_ignore: Vec<String>) -> Self {
        Self {
            ignored_dirs,
            ai_ignore,
        }
    }

    /// Check if `rel_path` with `markdown` content is permitted to be sent to an AI provider.
    pub fn is_allowed(&self, rel_path: &str, markdown: &str) -> bool {
        let norm = rel_path.replace('\\', "/");
        for dir in &self.ignored_dirs {
            let clean = dir.trim_matches('/');
            if !clean.is_empty()
                && (norm == clean
                    || norm.starts_with(&format!("{clean}/"))
                    || norm.contains(&format!("/{clean}/")))
            {
                return false;
            }
        }
        for pat in &self.ai_ignore {
            if glob_match(pat, &norm) {
                return false;
            }
        }
        let (props, _) = parse_frontmatter_properties(markdown);
        for p in props {
            if p.key.eq_ignore_ascii_case("ai")
                && matches!(
                    p.value.trim().to_ascii_lowercase().as_str(),
                    "false" | "off" | "no" | "0"
                )
            {
                return false;
            }
        }
        true
    }
}

/// Minimal glob matcher supporting `*`, `**`, and exact segment/prefix matches.
fn glob_match(pattern: &str, path: &str) -> bool {
    let p = pattern.trim().replace('\\', "/");
    if p.is_empty() {
        return false;
    }
    if let Some(prefix) = p.strip_suffix("/**") {
        let clean = prefix.trim_end_matches('/');
        return path == clean || path.starts_with(&format!("{clean}/"));
    }
    if let Some(ext) = p.strip_prefix("*.") {
        return path.ends_with(&format!(".{ext}"));
    }
    if let Some(prefix) = p.strip_suffix('*') {
        return path.starts_with(prefix);
    }
    path == p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guard_blocks_ignored_dirs_globs_and_frontmatter_opt_out() {
        let guard = ContextGuard::new(
            vec![".gph".to_string(), "archive".to_string()],
            vec!["private/**".to_string(), "*.secret.md".to_string()],
        );
        assert!(guard.is_allowed("notes/hello.md", "# Hello\nWorld"));
        assert!(!guard.is_allowed("archive/old.md", "# Old"));
        assert!(!guard.is_allowed("private/diary.md", "# Diary"));
        assert!(!guard.is_allowed("notes/keys.secret.md", "# Keys"));
        assert!(!guard.is_allowed(
            "notes/optout.md",
            "---\ntitle: Secret\nai: false\n---\nDo not send"
        ));
    }
}
