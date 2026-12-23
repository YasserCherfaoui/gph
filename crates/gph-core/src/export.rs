use pulldown_cmark::{html, Options, Parser};

/// Render a Markdown note to a self-contained, offline HTML5 document with inline CSS
/// and zero external JavaScript dependencies.
pub fn export_note_html(title: &str, markdown: &str, dark: bool) -> String {
    let options = Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES;
    let parser = Parser::new_ext(markdown, options);
    let mut body_html = String::new();
    html::push_html(&mut body_html, parser);

    let (bg, surface, text, muted, accent, border) = if dark {
        ("#141417", "#1e1e22", "#e8e8ee", "#8e8e9e", "#a78bfa", "#2c2c34")
    } else {
        ("#ffffff", "#f5f5f7", "#1c1c24", "#626273", "#6d28d9", "#dcdce4")
    };

    let safe_title = escape_html(title);
    format!(
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{safe_title}</title>
<style>
  :root {{ color-scheme: {scheme}; }}
  body {{
    margin: 0;
    padding: 2.5rem 1.5rem;
    background: {bg};
    color: {text};
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    line-height: 1.65;
  }}
  main {{
    max-width: 780px;
    margin: 0 auto;
    background: {surface};
    border: 1px solid {border};
    border-radius: 10px;
    padding: 2rem 2.25rem;
  }}
  h1, h2, h3 {{ line-height: 1.25; margin-top: 1.6em; }}
  h1:first-child {{ margin-top: 0; }}
  a {{ color: {accent}; text-decoration: none; }}
  a:hover {{ text-decoration: underline; }}
  code {{
    font-family: ui-monospace, SFMono-Regular, Menlo, monospace;
    background: {bg};
    padding: 0.15em 0.35em;
    border-radius: 4px;
    font-size: 0.9em;
  }}
  pre {{
    background: {bg};
    border: 1px solid {border};
    border-radius: 8px;
    padding: 1rem;
    overflow-x: auto;
  }}
  pre code {{ background: none; padding: 0; }}
  blockquote {{
    margin: 1rem 0;
    padding: 0.25rem 1rem;
    border-left: 3px solid {accent};
    color: {muted};
  }}
  table {{ border-collapse: collapse; width: 100%; margin: 1rem 0; }}
  th, td {{ border: 1px solid {border}; padding: 0.5rem 0.75rem; text-align: left; }}
  th {{ background: {bg}; }}
  hr {{ border: none; border-top: 1px solid {border}; margin: 1.5rem 0; }}
</style>
</head>
<body>
<main>
{body_html}
</main>
</body>
</html>
"#,
        scheme = if dark { "dark" } else { "light" }
    )
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_standalone_html_with_table_and_code() {
        let md = "# Hello\n\n| A | B |\n| - | - |\n| 1 | 2 |\n\n```rust\nfn main() {}\n```\n";
        let html = export_note_html("Hello <World>", md, true);
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("<title>Hello &lt;World&gt;</title>"));
        assert!(html.contains("<table>"));
        assert!(html.contains("fn main()"));
    }
}
