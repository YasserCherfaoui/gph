use std::io::{BufRead, BufReader};
use std::time::Duration;

use anyhow::{anyhow, Result};
use reqwest::blocking::Client;
use serde_json::{json, Value};

use super::{AiProvider, AiProviderKind, AiRequest, AiResponse};

/// Local/offline Ollama HTTP client (`/api/generate` & `/api/embeddings`).
pub struct OllamaClient {
    base_url: String,
    http: Client,
}

impl OllamaClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(120))
            .build()
            .expect("failed to build reqwest client");
        Self {
            base_url: base_url.into().trim_end_matches('/').to_string(),
            http,
        }
    }

    fn build_payload(&self, req: &AiRequest, stream: bool) -> Value {
        let mut payload = json!({
            "model": req.model,
            "prompt": req.prompt,
            "stream": stream,
        });
        if let Some(sys) = &req.system {
            if !sys.trim().is_empty() {
                payload["system"] = json!(sys);
            }
        }
        if let Some(schema) = &req.json_schema {
            payload["format"] = schema.clone();
        }
        if let Some(temp) = req.temperature {
            payload["options"] = json!({ "temperature": temp });
        }
        payload
    }
}

impl AiProvider for OllamaClient {
    fn kind(&self) -> AiProviderKind {
        AiProviderKind::Ollama
    }

    fn generate(&self, req: &AiRequest) -> Result<AiResponse> {
        let url = format!("{}/api/generate", self.base_url);
        let res = self
            .http
            .post(&url)
            .json(&self.build_payload(req, false))
            .send()?;
        if !res.status().is_success() {
            let status = res.status();
            let err_body = res.text().unwrap_or_default();
            return Err(anyhow!("Ollama error ({status}): {err_body}"));
        }
        let body: Value = res.json()?;
        let text = body
            .get("response")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        Ok(AiResponse {
            text,
            model: req.model.clone(),
            provider: AiProviderKind::Ollama,
            cached: false,
            sources: Vec::new(),
        })
    }

    fn stream(&self, req: &AiRequest, on_chunk: &mut dyn FnMut(&str)) -> Result<AiResponse> {
        let url = format!("{}/api/generate", self.base_url);
        let res = self
            .http
            .post(&url)
            .json(&self.build_payload(req, true))
            .send()?;
        if !res.status().is_success() {
            let status = res.status();
            let err_body = res.text().unwrap_or_default();
            return Err(anyhow!("Ollama stream error ({status}): {err_body}"));
        }
        let reader = BufReader::new(res);
        let mut full_text = String::new();
        for line in reader.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(&line) {
                if let Some(chunk) = val.get("response").and_then(Value::as_str) {
                    if !chunk.is_empty() {
                        on_chunk(chunk);
                        full_text.push_str(chunk);
                    }
                }
                if val.get("done").and_then(Value::as_bool) == Some(true) {
                    break;
                }
            }
        }
        Ok(AiResponse {
            text: full_text,
            model: req.model.clone(),
            provider: AiProviderKind::Ollama,
            cached: false,
            sources: Vec::new(),
        })
    }

    fn embed(&self, texts: &[String], model: &str) -> Result<Vec<Vec<f32>>> {
        let url = format!("{}/api/embeddings", self.base_url);
        let mut out = Vec::with_capacity(texts.len());
        for t in texts {
            let res = self
                .http
                .post(&url)
                .json(&json!({ "model": model, "prompt": t }))
                .send()?;
            if !res.status().is_success() {
                let status = res.status();
                let err_body = res.text().unwrap_or_default();
                return Err(anyhow!("Ollama embed error ({status}): {err_body}"));
            }
            let body: Value = res.json()?;
            let vec: Vec<f32> = body
                .get("embedding")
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
