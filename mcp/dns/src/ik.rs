//! Infomaniak's DNS API (api.infomaniak.com, /2/zones/{zone}/records),
//! bearer token. Only what the tools need: list, create, update, delete.

use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Deserialize, Clone, Debug)]
pub struct Record {
    pub id: u64,
    /// Relative name; "." is the zone's apex.
    pub source: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub ttl: u32,
    pub target: String,
}

pub struct Infomaniak {
    base: String,
    token: String,
    http: reqwest::Client,
}

impl Infomaniak {
    pub fn new(base: &str, token: &str) -> Self {
        let http = reqwest::Client::builder().timeout(Duration::from_secs(30)).build().expect("http client");
        Self { base: base.trim_end_matches('/').to_string(), token: token.to_string(), http }
    }

    pub fn configured(&self) -> bool {
        !self.token.is_empty()
    }

    async fn send(&self, method: reqwest::Method, path: &str, query: &[(&str, String)], body: Option<Value>) -> Result<Value, String> {
        if !self.configured() {
            return Err("DNS is not connected yet (no Infomaniak token): tell the user to ask their wagudesk operator".into());
        }
        let mut req = self.http.request(method, format!("{}{path}", self.base)).bearer_auth(&self.token).header("Accept", "application/json").query(query);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = req.send().await.map_err(|e| format!("Infomaniak unreachable: {}", e.without_url()))?;
        let status = r.status();
        let text = r.text().await.map_err(|e| format!("Infomaniak: {}", e.without_url()))?;
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::String(text.chars().take(300).collect()));
        if status.is_success() && v.get("result").and_then(Value::as_str) != Some("error") {
            return Ok(v.get("data").cloned().unwrap_or(Value::Null));
        }
        let err = v.get("error").cloned().unwrap_or(Value::Null);
        let mut msg = err.get("description").and_then(Value::as_str).unwrap_or_default().to_string();
        if let Some(errs) = err.get("errors").and_then(Value::as_array) {
            let more: Vec<String> = errs.iter().filter_map(|e| e.get("description").and_then(Value::as_str).map(str::to_string)).collect();
            if !more.is_empty() {
                msg = format!("{msg} ({})", more.join("; "));
            }
        }
        if msg.is_empty() {
            msg = match &v {
                Value::String(s) => s.clone(),
                other => other.to_string().chars().take(300).collect(),
            };
        }
        Err(format!("Infomaniak {}: {msg}", status.as_u16()))
    }

    pub async fn records(&self, zone: &str) -> Result<Vec<Record>, String> {
        let mut out: Vec<Record> = Vec::new();
        for page in 1..=20 {
            let data = self.send(reqwest::Method::GET, &format!("/2/zones/{zone}/records"), &[("page", page.to_string()), ("per_page", "500".into())], None).await?;
            let batch: Vec<Record> = serde_json::from_value(data).map_err(|e| format!("Infomaniak: unexpected records: {e}"))?;
            let n = batch.len();
            out.extend(batch);
            if n < 500 {
                break;
            }
        }
        Ok(out)
    }

    pub async fn create(&self, zone: &str, source: &str, kind: &str, target: &str, ttl: u32) -> Result<Record, String> {
        let data = self
            .send(reqwest::Method::POST, &format!("/2/zones/{zone}/records"), &[], Some(json!({ "source": source, "type": kind, "target": target, "ttl": ttl })))
            .await?;
        serde_json::from_value(data).map_err(|e| format!("Infomaniak: unexpected answer: {e}"))
    }

    pub async fn update(&self, zone: &str, id: u64, target: &str, ttl: u32) -> Result<(), String> {
        self.send(reqwest::Method::PUT, &format!("/2/zones/{zone}/records/{id}"), &[], Some(json!({ "target": target, "ttl": ttl }))).await.map(|_| ())
    }

    pub async fn delete(&self, zone: &str, id: u64) -> Result<(), String> {
        self.send(reqwest::Method::DELETE, &format!("/2/zones/{zone}/records/{id}"), &[], None).await.map(|_| ())
    }
}
