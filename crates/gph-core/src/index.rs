use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::parser::{find_unlinked_term, parse_note};
use crate::vault::Vault;

/// Plain-text mention of a note's title or stem that is not yet wrapped in `[[...]]`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MentionHit {
    pub note_path: String,
    pub title: String,
    pub line_number: usize,
    pub matched_text: String,
    pub snippet: String,
}

/// Ranked FTS5 search hit.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SearchHit {
    pub path: String,
    pub title: String,
    pub snippet: String,
}

/// Tag name and the number of notes carrying it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TagCount {
    pub tag: String,
    pub count: usize,
}

/// Summary of a note stored in the SQLite index.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IndexedNote {
    pub path: String,
    pub title: String,
    pub size_bytes: u64,
    pub modified_unix: i64,
}

/// Outgoing or incoming link record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LinkEntry {
    pub note_path: String,
    pub target_raw: String,
    pub target_path: Option<String>,
    /// Optional line context snippet where the link appears.
    #[serde(default)]
    pub context: Option<String>,
}

/// Outgoing links and incoming backlinks for a given note.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NoteLinks {
    pub note_path: String,
    pub outgoing: Vec<LinkEntry>,
    pub backlinks: Vec<LinkEntry>,
}

/// Exported note metadata for `gph export --json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExportedNote {
    pub path: String,
    pub title: String,
    pub tags: Vec<String>,
    pub size_bytes: u64,
    pub modified_unix: i64,
}

/// Exported link edge for `gph export --json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ExportedLink {
    pub source_path: String,
    pub target_raw: String,
    pub target_path: Option<String>,
}

/// Complete JSON-exportable snapshot of a vault index.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct VaultExport {
    pub vault_root: String,
    pub note_count: usize,
    pub notes: Vec<ExportedNote>,
    pub tags: Vec<TagCount>,
    pub links: Vec<ExportedLink>,
}

/// Rebuildable SQLite + FTS5 index stored at `<vault>/.gph/index.db`.
pub struct Index {
    conn: Connection,
}

impl Index {
    /// Open (or create) the SQLite index at `db_path` and ensure schema exists.
    pub fn open(db_path: &Path) -> Result<Self> {
        if let Some(parent) = db_path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("failed to create index directory {}", parent.display()))?;
        }
        let conn = Connection::open(db_path)
            .with_context(|| format!("failed to open SQLite index at {}", db_path.display()))?;
        let index = Self { conn };
        index.init_schema()?;
        Ok(index)
    }

    /// Open an in-memory index (useful for tests or ephemeral sessions).
    pub fn open_in_memory() -> Result<Self> {
        let conn = Connection::open_in_memory().context("failed to open in-memory SQLite index")?;
        let index = Self { conn };
        index.init_schema()?;
        Ok(index)
    }

    /// Open the vault's default `.gph/index.db` and run an incremental sync.
    pub fn open_and_sync(vault: &Vault) -> Result<Self> {
        let mut idx = Self::open(&vault.index_db_path())?;
        idx.sync(vault)?;
        Ok(idx)
    }

    pub(crate) fn conn_ref(&self) -> &Connection {
        &self.conn
    }

    fn init_schema(&self) -> Result<()> {
        self.conn.execute_batch(
            r#"
            PRAGMA foreign_keys = ON;
            PRAGMA journal_mode = WAL;

            CREATE TABLE IF NOT EXISTS notes (
                path TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                size_bytes INTEGER NOT NULL,
                modified_unix INTEGER NOT NULL
            );

            CREATE VIRTUAL TABLE IF NOT EXISTS notes_fts USING fts5(
                path UNINDEXED,
                title,
                body,
                content='notes',
                content_rowid='rowid'
            );

            CREATE TRIGGER IF NOT EXISTS notes_ai AFTER INSERT ON notes BEGIN
                INSERT INTO notes_fts(rowid, path, title, body)
                VALUES (new.rowid, new.path, new.title, new.body);
            END;

            CREATE TRIGGER IF NOT EXISTS notes_ad AFTER DELETE ON notes BEGIN
                INSERT INTO notes_fts(notes_fts, rowid, path, title, body)
                VALUES ('delete', old.rowid, old.path, old.title, old.body);
            END;

            CREATE TRIGGER IF NOT EXISTS notes_au AFTER UPDATE ON notes BEGIN
                INSERT INTO notes_fts(notes_fts, rowid, path, title, body)
                VALUES ('delete', old.rowid, old.path, old.title, old.body);
                INSERT INTO notes_fts(rowid, path, title, body)
                VALUES (new.rowid, new.path, new.title, new.body);
            END;

            CREATE TABLE IF NOT EXISTS tags (
                note_path TEXT NOT NULL REFERENCES notes(path) ON DELETE CASCADE,
                tag TEXT NOT NULL,
                PRIMARY KEY (note_path, tag)
            );

            CREATE TABLE IF NOT EXISTS links (
                source_path TEXT NOT NULL REFERENCES notes(path) ON DELETE CASCADE,
                target_raw TEXT NOT NULL,
                target_path TEXT,
                context TEXT
            );

            CREATE INDEX IF NOT EXISTS idx_links_source ON links(source_path);
            CREATE INDEX IF NOT EXISTS idx_links_target ON links(target_path);
            CREATE INDEX IF NOT EXISTS idx_tags_tag ON tags(tag);
            "#,
        )?;
        // Lightweight migration for existing .gph/index.db created before `context` column.
        let has_context: bool = {
            let mut stmt = self.conn.prepare("PRAGMA table_info(links)")?;
            let cols = stmt.query_map([], |r| r.get::<_, String>(1))?;
            let found = cols.filter_map(Result::ok).any(|c| c == "context");
            found
        };
        if !has_context {
            self.conn.execute("ALTER TABLE links ADD COLUMN context TEXT", [])?;
        }
        Ok(())
    }

    /// Incrementally sync the SQLite index with the `.md` files currently on disk.
    pub fn sync(&mut self, vault: &Vault) -> Result<()> {
        let disk_notes = vault.scan_notes()?;
        let disk_paths: HashSet<&str> = disk_notes.iter().map(|n| n.path.as_str()).collect();

        let existing: HashMap<String, (u64, i64)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT path, size_bytes, modified_unix FROM notes")?;
            let rows = stmt.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    (row.get::<_, i64>(1)? as u64, row.get::<_, i64>(2)?),
                ))
            })?;
            let mut map = HashMap::new();
            for row in rows {
                let (p, stat) = row?;
                map.insert(p, stat);
            }
            map
        };

        let tx = self.conn.transaction()?;

        // Delete notes removed from disk
        let removed: Vec<String> = existing
            .keys()
            .filter(|p| !disk_paths.contains(p.as_str()))
            .cloned()
            .collect();
        if !removed.is_empty() {
            let mut del_stmt = tx.prepare("DELETE FROM notes WHERE path = ?1")?;
            for path in removed {
                del_stmt.execute(params![path])?;
            }
        }

        // Insert new or modified notes
        for note in &disk_notes {
            let unchanged = existing
                .get(&note.path)
                .map(|&(sz, mtime)| sz == note.size_bytes && mtime == note.modified_unix)
                .unwrap_or(false);
            if unchanged {
                continue;
            }

            let raw = vault.read_note(&note.path)?;
            let parsed = parse_note(&note.path, &raw);

            tx.execute(
                r#"
                INSERT INTO notes(path, title, body, size_bytes, modified_unix)
                VALUES (?1, ?2, ?3, ?4, ?5)
                ON CONFLICT(path) DO UPDATE SET
                    title = excluded.title,
                    body = excluded.body,
                    size_bytes = excluded.size_bytes,
                    modified_unix = excluded.modified_unix
                "#,
                params![
                    note.path,
                    parsed.title,
                    parsed.body,
                    note.size_bytes as i64,
                    note.modified_unix
                ],
            )?;

            tx.execute("DELETE FROM tags WHERE note_path = ?1", params![note.path])?;
            if !parsed.tags.is_empty() {
                let mut tag_stmt =
                    tx.prepare("INSERT OR IGNORE INTO tags(note_path, tag) VALUES (?1, ?2)")?;
                for tag in &parsed.tags {
                    tag_stmt.execute(params![note.path, tag])?;
                }
            }

            tx.execute("DELETE FROM links WHERE source_path = ?1", params![note.path])?;
            if !parsed.wiki_links.is_empty() {
                let mut link_stmt = tx.prepare(
                    "INSERT INTO links(source_path, target_raw, target_path, context) VALUES (?1, ?2, NULL, ?3)",
                )?;
                for link in &parsed.wiki_links {
                    link_stmt.execute(params![note.path, link.target, link.context])?;
                }
            }
        }

        // Build lookup maps for link target resolution
        let mut by_rel_no_ext: HashMap<String, String> = HashMap::new();
        let mut by_stem: HashMap<String, String> = HashMap::new();
        let mut by_title: HashMap<String, String> = HashMap::new();
        {
            let mut stmt = tx.prepare("SELECT path, title FROM notes ORDER BY path ASC")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (path, title) = row?;
                let no_ext = path.strip_suffix(".md").unwrap_or(&path).to_lowercase();
                by_rel_no_ext.entry(no_ext).or_insert_with(|| path.clone());
                let stem = Path::new(&path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&path)
                    .to_lowercase();
                by_stem.entry(stem).or_insert_with(|| path.clone());
                by_title
                    .entry(title.trim().to_lowercase())
                    .or_insert_with(|| path.clone());
            }
        }

        let unresolved_rows: Vec<(i64, String)> = {
            let mut stmt = tx.prepare("SELECT rowid, target_raw FROM links")?;
            let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };

        {
            let mut upd_stmt = tx.prepare("UPDATE links SET target_path = ?1 WHERE rowid = ?2")?;
            for (rowid, target_raw) in unresolved_rows {
                let resolved =
                    resolve_link_target(&target_raw, &by_rel_no_ext, &by_stem, &by_title);
                upd_stmt.execute(params![resolved, rowid])?;
            }
        }

        tx.commit()?;
        Ok(())
    }

    /// Re-index a single note immediately after saving it via `Vault::write_note`.
    pub fn refresh_note(&mut self, vault: &Vault, _rel_path: &str) -> Result<()> {
        self.sync(vault)
    }

    /// List all indexed notes sorted by path.
    pub fn list_notes(&self) -> Result<Vec<IndexedNote>> {
        let mut stmt = self.conn.prepare(
            "SELECT path, title, size_bytes, modified_unix FROM notes ORDER BY path ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(IndexedNote {
                path: row.get(0)?,
                title: row.get(1)?,
                size_bytes: row.get::<_, i64>(2)? as u64,
                modified_unix: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Run a full-text search using SQLite FTS5.
    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }
        let fts_query = build_fts_query(trimmed);
        let mut stmt = self.conn.prepare(
            r#"
            SELECT n.path, n.title, snippet(notes_fts, 2, '[', ']', '...', 14)
            FROM notes_fts
            JOIN notes n ON n.rowid = notes_fts.rowid
            WHERE notes_fts MATCH ?1
            ORDER BY bm25(notes_fts)
            LIMIT ?2
            "#,
        )?;
        let rows = stmt.query_map(params![fts_query, limit as i64], |row| {
            Ok(SearchHit {
                path: row.get(0)?,
                title: row.get(1)?,
                snippet: row.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// List all tags with note counts, ordered by count descending then name ascending.
    pub fn list_tags(&self) -> Result<Vec<TagCount>> {
        let mut stmt = self.conn.prepare(
            r#"
            SELECT tag, COUNT(DISTINCT note_path) AS cnt
            FROM tags
            GROUP BY tag
            ORDER BY cnt DESC, tag ASC
            "#,
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(TagCount {
                tag: row.get(0)?,
                count: row.get::<_, i64>(1)? as usize,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Resolve a user-supplied note identifier (relative path, stem, or title) to an indexed path.
    pub fn resolve_note_path(&self, identifier: &str) -> Result<Option<String>> {
        let norm = identifier.trim().replace('\\', "/");
        let lower = norm.to_lowercase();
        let no_ext = lower.strip_suffix(".md").unwrap_or(&lower);

        let mut stmt = self
            .conn
            .prepare("SELECT path, title FROM notes ORDER BY path ASC")?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;

        let mut stem_match = None;
        let mut title_match = None;
        for row in rows {
            let (path, title) = row?;
            let path_lower = path.to_lowercase();
            let path_no_ext = path_lower.strip_suffix(".md").unwrap_or(&path_lower);
            if path_lower == lower || path_no_ext == no_ext {
                return Ok(Some(path));
            }
            let stem = Path::new(&path)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(&path)
                .to_lowercase();
            if stem == no_ext && stem_match.is_none() {
                stem_match = Some(path.clone());
            }
            if title.trim().to_lowercase() == lower && title_match.is_none() {
                title_match = Some(path);
            }
        }
        Ok(stem_match.or(title_match))
    }

    /// Scan other notes in the vault for plain-text mentions of `note_path`'s title or stem
    /// that are not already inside `[[wiki-links]]`, frontmatter, or code blocks.
    pub fn unlinked_mentions(&self, vault: &Vault, note_path: &str) -> Result<Vec<MentionHit>> {
        let title: Option<String> = self
            .conn
            .query_row(
                "SELECT title FROM notes WHERE path = ?1",
                params![note_path],
                |r| r.get(0),
            )
            .ok();
        let stem = Path::new(note_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .trim()
            .to_string();

        let mut terms: Vec<String> = Vec::new();
        if let Some(t) = title {
            let trimmed = t.trim().to_string();
            if trimmed.chars().count() >= 3 {
                terms.push(trimmed);
            }
        }
        if stem.chars().count() >= 3 && !terms.iter().any(|t| t.eq_ignore_ascii_case(&stem)) {
            terms.push(stem);
        }
        if terms.is_empty() {
            return Ok(Vec::new());
        }

        let all_notes: Vec<(String, String)> = {
            let mut stmt = self
                .conn
                .prepare("SELECT path, title FROM notes WHERE path != ?1 ORDER BY path ASC")?;
            let rows = stmt.query_map(params![note_path], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.filter_map(Result::ok).collect()
        };

        let mut hits = Vec::new();
        for (other_path, other_title) in all_notes {
            let Ok(raw) = vault.read_note(&other_path) else {
                continue;
            };
            let mut fence: Option<char> = None;
            let mut in_fm = raw.starts_with("---\n") || raw.starts_with("---\r\n");

            for (idx, line) in raw.lines().enumerate() {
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
                for term in &terms {
                    if let Some(pos) = find_unlinked_term(line, term) {
                        let matched = line[pos..pos + term.len()].to_string();
                        let snippet: String = trimmed.chars().take(120).collect();
                        hits.push(MentionHit {
                            note_path: other_path.clone(),
                            title: other_title.clone(),
                            line_number: idx + 1,
                            matched_text: matched,
                            snippet,
                        });
                        break;
                    }
                }
            }
        }
        Ok(hits)
    }

    /// Fetch outgoing links and incoming backlinks for a note identifier.
    pub fn get_links(&self, note_identifier: &str) -> Result<Option<NoteLinks>> {
        let Some(note_path) = self.resolve_note_path(note_identifier)? else {
            return Ok(None);
        };

        let outgoing = {
            let mut stmt = self.conn.prepare(
                "SELECT source_path, target_raw, target_path, context FROM links WHERE source_path = ?1 ORDER BY target_raw ASC",
            )?;
            let rows = stmt.query_map(params![note_path], |row| {
                Ok(LinkEntry {
                    note_path: row.get(0)?,
                    target_raw: row.get(1)?,
                    target_path: row.get(2)?,
                    context: row.get(3)?,
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };

        let backlinks = {
            let mut stmt = self.conn.prepare(
                "SELECT source_path, target_raw, target_path, context FROM links WHERE target_path = ?1 ORDER BY source_path ASC",
            )?;
            let rows = stmt.query_map(params![note_path], |row| {
                Ok(LinkEntry {
                    note_path: row.get(0)?,
                    target_raw: row.get(1)?,
                    target_path: row.get(2)?,
                    context: row.get(3)?,
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };

        Ok(Some(NoteLinks {
            note_path,
            outgoing,
            backlinks,
        }))
    }

    /// Build a complete JSON-exportable snapshot of the indexed vault.
    pub fn export_vault(&self, vault: &Vault) -> Result<VaultExport> {
        let indexed_notes = self.list_notes()?;
        let tags_by_note = {
            let mut stmt = self
                .conn
                .prepare("SELECT note_path, tag FROM tags ORDER BY note_path ASC, tag ASC")?;
            let rows = stmt.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?;
            let mut map: HashMap<String, Vec<String>> = HashMap::new();
            for row in rows {
                let (p, t) = row?;
                map.entry(p).or_default().push(t);
            }
            map
        };

        let notes: Vec<ExportedNote> = indexed_notes
            .into_iter()
            .map(|n| ExportedNote {
                tags: tags_by_note.get(&n.path).cloned().unwrap_or_default(),
                path: n.path,
                title: n.title,
                size_bytes: n.size_bytes,
                modified_unix: n.modified_unix,
            })
            .collect();

        let tags = self.list_tags()?;

        let links = {
            let mut stmt = self.conn.prepare(
                "SELECT source_path, target_raw, target_path FROM links ORDER BY source_path ASC, target_raw ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                Ok(ExportedLink {
                    source_path: row.get(0)?,
                    target_raw: row.get(1)?,
                    target_path: row.get(2)?,
                })
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()?
        };

        Ok(VaultExport {
            vault_root: vault.root().to_string_lossy().into_owned(),
            note_count: notes.len(),
            notes,
            tags,
            links,
        })
    }
}

fn resolve_link_target(
    target_raw: &str,
    by_rel_no_ext: &HashMap<String, String>,
    by_stem: &HashMap<String, String>,
    by_title: &HashMap<String, String>,
) -> Option<String> {
    let norm = target_raw.trim().replace('\\', "/").to_lowercase();
    let no_ext = norm.strip_suffix(".md").unwrap_or(&norm);
    by_rel_no_ext
        .get(no_ext)
        .or_else(|| by_stem.get(no_ext))
        .or_else(|| by_title.get(no_ext))
        .cloned()
}

/// Safely quote user tokens for SQLite FTS5 prefix matching so punctuation never breaks queries.
fn build_fts_query(raw: &str) -> String {
    raw.split_whitespace()
        .map(|tok| {
            let escaped = tok.replace('"', "\"\"");
            format!("\"{escaped}\"*")
        })
        .collect::<Vec<_>>()
        .join(" AND ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn sync_search_tags_and_backlinks() {
        let dir = tempdir().unwrap();
        let vault = Vault::init(dir.path()).unwrap();
        vault
            .write_note(
                "index.md",
                "# Home\n\nWelcome to [[Architecture]] and [[Missing Note]]. #home #graphene\n",
            )
            .unwrap();
        vault
            .write_note(
                "docs/architecture.md",
                "# Architecture\n\nGraphene stores plain markdown files. #graphene #rust\n",
            )
            .unwrap();

        let idx = Index::open_and_sync(&vault).unwrap();
        assert_eq!(idx.list_notes().unwrap().len(), 2);

        let hits = idx.search("markdown", 10).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].path, "docs/architecture.md");

        let tags = idx.list_tags().unwrap();
        assert_eq!(tags[0], TagCount { tag: "graphene".into(), count: 2 });

        let links = idx.get_links("Architecture").unwrap().unwrap();
        assert_eq!(links.backlinks.len(), 1);
        assert_eq!(links.backlinks[0].note_path, "index.md");

        let home_links = idx.get_links("index").unwrap().unwrap();
        assert_eq!(home_links.outgoing.len(), 2);
        assert!(home_links
            .outgoing
            .iter()
            .any(|l| l.target_raw == "Architecture" && l.target_path.as_deref() == Some("docs/architecture.md")));
        assert!(home_links
            .outgoing
            .iter()
            .any(|l| l.target_raw == "Missing Note" && l.target_path.is_none()));
    }

    #[test]
    fn deletion_and_rebuild_work() {
        let dir = tempdir().unwrap();
        let vault = Vault::init(dir.path()).unwrap();
        vault.write_note("a.md", "# Alpha\nUniqueTokenXYZ\n").unwrap();
        vault.write_note("b.md", "# Beta\nLinks to [[Alpha]].\n").unwrap();

        let mut idx = Index::open_and_sync(&vault).unwrap();
        assert_eq!(idx.search("UniqueTokenXYZ", 5).unwrap().len(), 1);

        fs::remove_file(vault.resolve_path("a.md").unwrap()).unwrap();
        idx.sync(&vault).unwrap();
        assert_eq!(idx.search("UniqueTokenXYZ", 5).unwrap().len(), 0);
        assert_eq!(idx.list_notes().unwrap().len(), 1);

        // Simulate deleting .gph/index.db and rebuilding from scratch
        let db = vault.index_db_path();
        drop(idx);
        let _ = fs::remove_file(&db);
        let rebuilt = Index::open_and_sync(&vault).unwrap();
        assert_eq!(rebuilt.list_notes().unwrap().len(), 1);
    }

    #[test]
    fn export_contains_notes_tags_and_links() {
        let dir = tempdir().unwrap();
        let vault = Vault::init(dir.path()).unwrap();
        vault.write_note("one.md", "# One\nSee [[Two]]. #tag1\n").unwrap();
        vault.write_note("two.md", "# Two\nDone. #tag2\n").unwrap();

        let idx = Index::open_and_sync(&vault).unwrap();
        let export = idx.export_vault(&vault).unwrap();
        assert_eq!(export.note_count, 2);
        assert_eq!(export.tags.len(), 2);
        assert_eq!(export.links.len(), 1);
    }
}
