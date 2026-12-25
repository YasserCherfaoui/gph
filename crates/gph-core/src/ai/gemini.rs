use std::io::{BufRead, BufReader};
use std::time::Duration;

use anyhow::{anyhow, Result};
use reqwest::blocking::Client;
use serde_json::{json, Value};

use super::{AiProvider, AiProviderKind, AiRequest, AiResponse, GroundingSource};

const GEMINI_API_BASE: &str = "https://generativelanguage.googleapis.com/v1beta";

/// Google Gemini REST + SSE client using `reqwest` with `rustls-tls`.
pub struct GeminiClient {
    api_key: String,
    http: Client,
    base_url: String,
}

impl GeminiClient {
    pub fn new(api_key: String) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(90))
            .build()
            .expect("failed to build reqwest client");
        Self {
            api_key,
            http,
            base_url: GEMINI_API_BASE.to_string(),
        }
    }

    fn build_payload(&self, req: &AiRequest) -> Value {
        let mut payload = json!({
            "contents": [
                {
                    "role": "user",
                    "parts": [{ "text": req.prompt }]
                }
            ]
        });
        if let Some(sys) = &req.system {
            if !sys.trim().is_empty() {
                payload["systemInstruction"] = json!({
                    "parts": [{ "text": sys }]
                });
            }
        }
        let mut gen_cfg = serde_json::Map::new();
        if let Some(temp) = req.temperature {
            gen_cfg.insert("temperature".to_string(), json!(temp));
        }
        if let Some(schema) = &req.json_schema {
            gen_cfg.insert("responseMimeType".to_string(), json!("application/json"));
            gen_cfg.insert("responseSchema".to_string(), schema.clone());
        }
        if !gen_cfg.is_empty() {
            payload["generationConfig"] = Value::Object(gen_cfg);
        }
        if req.enable_grounding {
            payload["tools"] = json!([{ "google_search": {} }]);
        }
        payload
    }

    fn extract_text_and_sources(body: &Value) -> (String, Vec<GroundingSource>) {
        let mut text = String::new();
        let mut sources = Vec::new();
        if let Some(cands) = body.get("candidates").and_then(Value::as_array) {
            if let Some(first) = cands.first() {
                if let Some(parts) = first
                    .get("content")
                    .and_then(|c| c.get("parts"))
                    .and_then(Value::as_array)
                {
                    for p in parts {
                        if let Some(t) = p.get("text").and_then(Value::as_str) {
                            text.push_str(t);
                        }
                    }
                }
                if let Some(chunks) = first
                    .get("groundingMetadata")
                    .and_then(|m| m.get("groundingChunks"))
                    .and_then(Value::as_array)
                {
                    for ch in chunks {
                        if let Some(web) = ch.get("web") {
                            let url = web.get("uri").and_then(Value::as_str).unwrap_or("");
                            let title = web.get("title").and_then(Value::as_str).unwrap_or(url);
                            if !url.is_empty() {
                                sources.push(GroundingSource {
                                    title: title.to_string(),
                                    url: url.to_string(),
                                });
                            }
                        }
                    }
                }
            }
        }
        (text, sources)
    }
}

impl AiProvider for GeminiClient {
    fn kind(&self) -> AiProviderKind {
        AiProviderKind::Gemini
    }

    fn generate(&self, req: &AiRequest) -> Result<AiResponse> {
        let url = format!("{}/models/{}:generateContent", self.base_url, req.model);
        let res = self
            .http
            .post(&url)
            .header("x-goog-api-key", &self.api_key)
            .json(&self.build_payload(req))
            .send()?;
        if !res.status().is_success() {
            let status = res.status();
            let err_body = res.text().unwrap_or_default();
            return Err(anyhow!("Gemini API error ({status}): {err_body}"));
        }
        let body: Value = res.json()?;
        let (text, sources) = Self::extract_text_and_sources(&body);
        Ok(AiResponse {
            text,
            model: req.model.clone(),
            provider: AiProviderKind::Gemini,
            cached: false,
            sources,
        })
    }

    fn stream(&self, req: &AiRequest, on_chunk: &mut dyn FnMut(&str)) -> Result<AiResponse> {
        let url = format!(
            "{}/models/{}:streamGenerateContent?alt=sse",
            self.base_url, req.model
        );
        let res = self
            .http
            .post(&url)
            .header("x-goog-api-key", &self.api_key)
            .json(&self.build_payload(req))
            .send()?;
        if !res.status().is_success() {
            let status = res.status();
            let err_body = res.text().unwrap_or_default();
            return Err(anyhow!("Gemini SSE error ({status}): {err_body}"));
        }
        let reader = BufReader::new(res);
        let mut full_text = String::new();
        let mut sources = Vec::new();
        for line in reader.lines() {
            let line = line?;
            let Some(data) = line.strip_prefix("data: ") else {
                continue;
            };
            if data.trim().is_empty() || data.trim() == "[DONE]" {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(data) {
                let (chunk_text, chunk_sources) = Self::extract_text_and_sources(&val);
                if !chunk_text.is_empty() {
                    on_chunk(&chunk_text);
                    full_text.push_str(&chunk_text);
                }
                for src in chunk_sources {
                    if !sources.iter().any(|s: &GroundingSource| s.url == src.url) {
                        sources.push(src);
                    }
                }
            }
        }
        Ok(AiResponse {
            text: full_text,
            model: req.model.clone(),
            provider: AiProviderKind::Gemini,
            cached: false,
            sources,
        })
    }

    fn embed(&self, texts: &[String], model: &str) -> Result<Vec<Vec<f32>>> {
        let mut out = Vec::with_capacity(texts.len());
        let url = format!("{}/models/{}:embedContent", self.base_url, model);
        for t in texts {
            let res = self
                .http
                .post(&url)
                .header("x-goog-api-key", &self.api_key)
                .json(&json!({
                    "content": { "parts": [{ "text": t }] }
                }))
                .send()?;
            if !res.status().is_success() {
                let status = res.status();
                let err_body = res.text().unwrap_or_default();
                return Err(anyhow!("Gemini embed error ({status}): {err_body}"));
            }
            let body: Value = res.json()?;
            let vec: Vec<f32> = body
                .get("embedding")
                .and_then(|e| e.get("values"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_f64().map(|f| f as f32))
                        .collect()
                })
                .unwrap_or_default();
            out.push(vec);
        }
        Ok(out)
    }
}
