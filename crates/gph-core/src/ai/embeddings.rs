//! `##`-heading Markdown chunker, `.gph/vectors.db` SQLite sidecar (`f32` BLOB),
//! cosine similarity, and hybrid BM25 + semantic scoring (zero C dependencies).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;

use anyhow::Result;
use rusqlite::{params, Connection};

/// A note chunk split on `##` heading boundaries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadingChunk {
    pub note_path: String,
    pub heading: Option<String>,
    pub text: String,
    pub content_hash: String,
}

/// Split a Markdown document into chunks at `##` headings.
pub fn chunk_by_h2(note_path: &str, markdown: &str) -> Vec<HeadingChunk> {
    let mut chunks = Vec::new();
    let mut current_heading: Option<String> = None;
    let mut buf = String::new();

    let flush = |h: Option<String>, body: &mut String, out: &mut Vec<HeadingChunk>| {
        let trimmed = body.trim();
        if !trimmed.is_empty() {
            let mut hasher = DefaultHasher::new();
            trimmed.hash(&mut hasher);
            out.push(HeadingChunk {
                note_path: note_path.to_string(),
                heading: h,
                text: trimmed.to_string(),
                content_hash: format!("{:016x}", hasher.finish()),
            });
        }
        body.clear();
    };

    for line in markdown.lines() {
        if let Some(rest) = line.strip_prefix("## ") {
            flush(current_heading.take(), &mut buf, &mut chunks);
            current_heading = Some(rest.trim().to_string());
        } else {
            buf.push_str(line);
            buf.push('\n');
        }
    }
    flush(current_heading, &mut buf, &mut chunks);
    chunks
}

pub fn encode_f32_blob(vec: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vec.len() * 4);
    for &f in vec {
        out.extend_from_slice(&f.to_le_bytes());
    }
    out
}

pub fn decode_f32_blob(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.is_empty() || a.len() != b.len() {
        return 0.0;
    }
    let (mut dot, mut na, mut nb) = (0.0f32, 0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom <= f32::EPSILON {
        0.0
    } else {
        dot / denom
    }
}

/// Blend normalized BM25 score (`0..=1`) and cosine similarity (`-1..=1`).
pub fn hybrid_score(bm25_norm: f32, cosine: f32, semantic_weight: f32) -> f32 {
    let w = semantic_weight.clamp(0.0, 1.0);
    let cos_norm = (cosine.clamp(-1.0, 1.0) + 1.0) * 0.5;
    (1.0 - w) * bm25_norm.clamp(0.0, 1.0) + w * cos_norm
}

/// Separate SQLite sidecar at `<vault>/.gph/vectors.db`.
/// Deleting it never affects `.md` notes or `.gph/index.db`.
pub struct VectorStore {
    conn: Connection,
}

impl VectorStore {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS chunks (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                note_path TEXT NOT NULL,
                heading TEXT,
                content_hash TEXT NOT NULL,
                model TEXT NOT NULL,
                vector BLOB NOT NULL
            );",
        )?;
        Ok(Self { conn })
    }

    pub fn replace_note_chunks(
        &self,
        note_path: &str,
        model: &str,
        items: &[(HeadingChunk, Vec<f32>)],
    ) -> Result<()> {
        self.conn
            .execute("DELETE FROM chunks WHERE note_path = ?1", params![note_path])?;
        for (chunk, vec) in items {
            self.conn.execute(
                "INSERT INTO chunks (note_path, heading, content_hash, model, vector)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    chunk.note_path,
                    chunk.heading,
                    chunk.content_hash,
                    model,
                    encode_f32_blob(vec),
                ],
            )?;
        }
        Ok(())
    }

    pub fn search_similar(
        &self,
        query_vec: &[f32],
        limit: usize,
    ) -> Result<Vec<(String, Option<String>, f32)>> {
        let mut stmt = self
            .conn
            .prepare("SELECT note_path, heading, vector FROM chunks")?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Vec<u8>>(2)?,
            ))
        })?;
        let mut scored = Vec::new();
        for row in rows {
            let (path, heading, blob) = row?;
            let vec = decode_f32_blob(&blob);
            let sim = cosine_similarity(query_vec, &vec);
            scored.push((path, heading, sim));
        }
        scored.sort_by(|a, b| b.2.partial_cmp(&a.2).unwrap_or(std::cmp::Ordering::Equal));
        scored.truncate(limit);
        Ok(scored)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunks_by_h2_headings() {
        let md = "Intro text\n## Alpha\nBody A\n## Beta\nBody B\n";
        let chunks = chunk_by_h2("note.md", md);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].heading, None);
        assert_eq!(chunks[1].heading.as_deref(), Some("Alpha"));
        assert_eq!(chunks[2].heading.as_deref(), Some("Beta"));
    }

    #[test]
    fn vector_store_and_hybrid_scoring() {
        let dir = tempfile::tempdir().unwrap();
        let store = VectorStore::open(&dir.path().join("vectors.db")).unwrap();
        let chunks = chunk_by_h2("a.md", "## Rust\nMemory safety");
        store
            .replace_note_chunks("a.md", "embed", &[(chunks[0].clone(), vec![1.0, 0.0])])
            .unwrap();
        let hits = store.search_similar(&[1.0, 0.0], 5).unwrap();
        assert_eq!(hits.len(), 1);
        assert!((hits[0].2 - 1.0).abs() < 1e-5);
        assert!(hybrid_score(0.8, 1.0, 0.5) > 0.85);
    }
}
