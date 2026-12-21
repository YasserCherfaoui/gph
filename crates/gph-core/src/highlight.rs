use std::sync::OnceLock;

use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};

/// A single syntax-highlighted token span with an RGB color (`0xRRGGBB`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HighlightSpan {
    pub text: String,
    pub rgb: u32,
}

static SYNTAX_SET: OnceLock<SyntaxSet> = OnceLock::new();
static THEME_SET: OnceLock<ThemeSet> = OnceLock::new();

fn syntax_set() -> &'static SyntaxSet {
    SYNTAX_SET.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn theme(dark: bool) -> &'static Theme {
    let ts = THEME_SET.get_or_init(ThemeSet::load_defaults);
    if dark {
        ts.themes
            .get("base16-ocean.dark")
            .or_else(|| ts.themes.values().next())
            .expect("syntect ships default themes")
    } else {
        ts.themes
            .get("InspiredGitHub")
            .or_else(|| ts.themes.get("base16-ocean.light"))
            .or_else(|| ts.themes.values().next())
            .expect("syntect ships default themes")
    }
}

fn resolve_syntax<'a>(ss: &'a SyntaxSet, lang: &str) -> &'a SyntaxReference {
    let clean = lang.trim().to_ascii_lowercase();
    if clean.is_empty() {
        return ss.find_syntax_plain_text();
    }
    let alias = match clean.as_str() {
        "rs" => "rust",
        "ts" | "tsx" => "javascript",
        "js" | "jsx" | "mjs" | "cjs" => "javascript",
        "py" => "python",
        "sh" | "zsh" | "shell" => "bash",
        "yml" => "yaml",
        "md" => "markdown",
        "toml" => "ini",
        other => other,
    };
    ss.find_syntax_by_token(alias)
        .or_else(|| ss.find_syntax_by_token(&clean))
        .unwrap_or_else(|| ss.find_syntax_plain_text())
}

/// Highlight `code` for `lang`, returning one `Vec<HighlightSpan>` per line.
/// Unknown languages safely fall back to plain text coloring.
pub fn highlight_code(lang: &str, code: &str, dark: bool) -> Vec<Vec<HighlightSpan>> {
    if code.is_empty() {
        return Vec::new();
    }
    let ss = syntax_set();
    let syntax = resolve_syntax(ss, lang);
    let th = theme(dark);
    let fallback_rgb = if dark { 0xe6e9f2 } else { 0x1b2230 };
    let mut highlighter = HighlightLines::new(syntax, th);
    let mut lines_out = Vec::new();

    for line in code.split('\n') {
        let mut with_nl = String::with_capacity(line.len() + 1);
        with_nl.push_str(line);
        with_nl.push('\n');

        let spans = match highlighter.highlight_line(&with_nl, ss) {
            Ok(ranges) => ranges
                .into_iter()
                .filter_map(|(style, text)| {
                    let trimmed = text.trim_end_matches('\n');
                    if trimmed.is_empty() {
                        return None;
                    }
                    let fg = style.foreground;
                    let rgb = ((fg.r as u32) << 16) | ((fg.g as u32) << 8) | (fg.b as u32);
                    Some(HighlightSpan {
                        text: trimmed.to_string(),
                        rgb,
                    })
                })
                .collect(),
            Err(_) => vec![HighlightSpan {
                text: line.to_string(),
                rgb: fallback_rgb,
            }],
        };
        lines_out.push(spans);
    }

    lines_out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_rust_and_falls_back_on_unknown() {
        let rust = highlight_code("rust", "fn main() {\n    let x = 42;\n}", true);
        assert_eq!(rust.len(), 3);
        assert!(rust[0].len() >= 2, "expected multiple colored tokens for Rust line");

        let unknown = highlight_code("nonexistent-lang-xyz", "hello world", true);
        assert_eq!(unknown.len(), 1);
        assert_eq!(unknown[0][0].text, "hello world");

        assert!(highlight_code("rust", "", true).is_empty());
    }

    #[test]
    fn supports_light_theme_and_aliases() {
        let ts = highlight_code("ts", "const a = 1;", false);
        assert_eq!(ts.len(), 1);
        assert!(!ts[0].is_empty());
    }
}
