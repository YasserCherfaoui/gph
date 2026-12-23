use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::index::Index;

/// Parsed `gph-query` DSL statement (e.g. `FROM #rust SORT modified DESC LIMIT 10`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuerySpec {
    pub tag: Option<String>,
    pub folder: Option<String>,
    pub contains: Option<String>,
    pub sort_by: QuerySort,
    pub desc: bool,
    pub limit: usize,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum QuerySort {
    #[default]
    Modified,
    Title,
    Path,
}

/// A single matching note row returned by `Index::run_query`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct QueryRow {
    pub path: String,
    pub title: String,
    pub tags: Vec<String>,
    pub modified_unix: i64,
}

/// Parse a small, safe `gph-query` DSL string.
pub fn parse_query(dsl: &str) -> QuerySpec {
    let mut spec = QuerySpec {
        limit: 50,
        desc: true,
        ..Default::default()
    };

    let tokens: Vec<&str> = dsl.split_whitespace().collect();
    let mut i = 0usize;
    while i < tokens.len() {
        let kw = tokens[i].to_ascii_uppercase();
        match kw.as_str() {
            "FROM" if i + 1 < tokens.len() => {
                let target = tokens[i + 1].trim_matches('"');
                if let Some(tag) = target.strip_prefix('#') {
                    spec.tag = Some(tag.to_string());
                } else {
                    spec.folder = Some(target.trim_end_matches('/').to_string());
                }
                i += 2;
            }
            "CONTAINS" if i + 1 < tokens.len() => {
                spec.contains = Some(tokens[i + 1].trim_matches('"').to_string());
                i += 2;
            }
            "SORT" if i + 1 < tokens.len() => {
                spec.sort_by = match tokens[i + 1].to_ascii_lowercase().as_str() {
                    "title" => QuerySort::Title,
                    "path" => QuerySort::Path,
                    _ => QuerySort::Modified,
                };
                if i + 2 < tokens.len() {
                    let dir = tokens[i + 2].to_ascii_uppercase();
                    if dir == "ASC" {
                        spec.desc = false;
                        i += 3;
                        continue;
                    } else if dir == "DESC" {
                        spec.desc = true;
                        i += 3;
                        continue;
                    }
                }
                i += 2;
            }
            "LIMIT" if i + 1 < tokens.len() => {
                if let Ok(n) = tokens[i + 1].parse::<usize>() {
                    spec.limit = n.max(1);
                }
                i += 2;
            }
            _ => i += 1,
        }
    }

    spec
}

impl Index {
    /// Execute a parsed `QuerySpec` safely against the SQLite index.
    pub fn run_query(&self, spec: &QuerySpec) -> Result<Vec<QueryRow>> {
        let notes = self.list_notes()?;
        let mut rows = Vec::new();

        for n in notes {
            if let Some(folder) = &spec.folder {
                if !n.path.starts_with(folder) {
                    continue;
                }
            }
            if let Some(needle) = &spec.contains {
                let nl = needle.to_lowercase();
                if !n.title.to_lowercase().contains(&nl) && !n.path.to_lowercase().contains(&nl) {
                    continue;
                }
            }
            let tags = self.tags_for_note(&n.path).unwrap_or_default();
            if let Some(want_tag) = &spec.tag {
                let matches = tags
                    .iter()
                    .any(|t| t == want_tag || t.starts_with(&format!("{want_tag}/")));
                if !matches {
                    continue;
                }
            }
            rows.push(QueryRow {
                path: n.path,
                title: n.title,
                tags,
                modified_unix: n.modified_unix,
            });
        }

        rows.sort_by(|a, b| {
            let ord = match spec.sort_by {
                QuerySort::Modified => a.modified_unix.cmp(&b.modified_unix),
                QuerySort::Title => a.title.to_lowercase().cmp(&b.title.to_lowercase()),
                QuerySort::Path => a.path.cmp(&b.path),
            };
            if spec.desc { ord.reverse() } else { ord }
        });

        rows.truncate(spec.limit);
        Ok(rows)
    }

    /// Return sorted tag names attached to a single note.
    pub fn tags_for_note(&self, note_path: &str) -> Result<Vec<String>> {
        let mut stmt = self
            .conn_ref()
            .prepare("SELECT tag FROM tags WHERE note_path = ?1 ORDER BY tag ASC")?;
        let iter = stmt.query_map([note_path], |r| r.get::<_, String>(0))?;
        Ok(iter.filter_map(Result::ok).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::Vault;
    use tempfile::tempdir;

    #[test]
    fn parses_and_executes_query_dsl() {
        let spec = parse_query("FROM #rust CONTAINS alpha SORT title ASC LIMIT 5");
        assert_eq!(spec.tag.as_deref(), Some("rust"));
        assert_eq!(spec.contains.as_deref(), Some("alpha"));
        assert_eq!(spec.sort_by, QuerySort::Title);
        assert!(!spec.desc);
        assert_eq!(spec.limit, 5);

        let dir = tempdir().unwrap();
        let vault = Vault::init(dir.path()).unwrap();
        vault.write_note("alpha.md", "# Alpha\n#rust/core\n").unwrap();
        vault.write_note("beta.md", "# Beta\n#js\n").unwrap();

        let index = Index::open_and_sync(&vault).unwrap();
        let rows = index.run_query(&spec).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].path, "alpha.md");
    }
}
