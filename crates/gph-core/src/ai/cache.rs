use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::Path;

use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};

use super::{AiProviderKind, AiResponse};

/// Content-hash SQLite response cache stored at `<vault>/.gph/ai_cache.db`.
pub struct AiCache {
    conn: Connection,
}

impl AiCache {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS ai_cache (
                cache_key TEXT PRIMARY KEY,
                provider TEXT NOT NULL,
                model TEXT NOT NULL,
                response_text TEXT NOT NULL,
                sources_json TEXT NOT NULL DEFAULT '[]',
                created_at INTEGER NOT NULL
            );",
        )?;
        Ok(Self { conn })
    }

    pub fn cache_key(provider: AiProviderKind, model: &str, prompt: &str, content: &str) -> String {
        let mut h = DefaultHasher::new();
        provider.label().hash(&mut h);
        model.hash(&mut h);
        prompt.hash(&mut h);
        content.hash(&mut h);
        format!("{:016x}", h.finish())
    }

    pub fn get(&self, key: &str) -> Result<Option<AiResponse>> {
        let row: Option<(String, String, String, String)> = self
            .conn
            .query_row(
                "SELECT provider, model, response_text, sources_json FROM ai_cache WHERE cache_key = ?1",
                params![key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        Ok(row.map(|(prov, model, text, sources_json)| {
            let provider = match prov.as_str() {
                "gemini" => AiProviderKind::Gemini,
                "ollama" => AiProviderKind::Ollama,
                _ => AiProviderKind::None,
            };
            let sources = serde_json::from_str(&sources_json).unwrap_or_default();
            AiResponse {
                text,
                model,
                provider,
                cached: true,
                sources,
            }
        }))
    }

    pub fn put(&self, key: &str, resp: &AiResponse) -> Result<()> {
        let prov = match resp.provider {
            AiProviderKind::Gemini => "gemini",
            AiProviderKind::Ollama => "ollama",
            AiProviderKind::None => "none",
        };
        let sources_json = serde_json::to_string(&resp.sources)?;
        let now = chrono::Utc::now().timestamp();
        self.conn.execute(
            "INSERT OR REPLACE INTO ai_cache (cache_key, provider, model, response_text, sources_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![key, prov, resp.model, resp.text, sources_json, now],
        )?;
        Ok(())
    }

    pub fn count(&self) -> Result<usize> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM ai_cache", [], |r| r.get(0))?;
        Ok(n.max(0) as usize)
    }

    pub fn clear(&self) -> Result<()> {
        self.conn.execute("DELETE FROM ai_cache", [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_put_get_and_clear() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("ai_cache.db");
        let cache = AiCache::open(&db).unwrap();
        let key = AiCache::cache_key(AiProviderKind::Gemini, "gemini-2.5-flash", "sum", "hello");
        assert!(cache.get(&key).unwrap().is_none());

        let resp = AiResponse {
            text: "Summary".to_string(),
            model: "gemini-2.5-flash".to_string(),
            provider: AiProviderKind::Gemini,
            cached: false,
            sources: Vec::new(),
        };
        cache.put(&key, &resp).unwrap();
        assert_eq!(cache.count().unwrap(), 1);

        let hit = cache.get(&key).unwrap().unwrap();
        assert!(hit.cached);
        assert_eq!(hit.text, "Summary");

        cache.clear().unwrap();
        assert_eq!(cache.count().unwrap(), 0);
    }
}
