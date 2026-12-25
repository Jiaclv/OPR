//! The `requests` HTTP client seam of `controllers/main.py` (main.py:8,
//! `import requests`).
//!
//! The Python module talks to external services (`requests.head/get/post`);
//! the port has no HTTP client crate in the addon's dependency list yet, so
//! these functions keep their signature and are `todo!()`. The integrator
//! wires them onto `reqwest` (already in `[workspace.dependencies]`, used the
//! same way by the `mail` crate's `tools/link_preview.rs`) and adds
//! `reqwest = { workspace = true }` to the addon's `Cargo.toml`. Everything
//! around the calls (status checks, header reads, the mimetype gates) is
//! ported in the callers and only waits for this transport.

use odoo::prelude::*;

/// `requests.codes.ok`.
pub const CODES_OK: u16 = 200;

/// A `requests.Response`: the status line, the headers (single-valued, read
/// case-insensitively like requests' `CaseInsensitiveDict`) and the body
/// bytes.
#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status_code: u16,
    pub headers: Object,
    pub content: Vec<u8>,
}

impl HttpResponse {
    /// `response.headers.get(name, default)`.
    pub fn header(&self, name: &str) -> Option<&str> {
        let lower = name.to_lowercase();
        self.headers.iter().find(|(key, _)| key.to_lowercase() == lower).and_then(|(_, v)| v.as_str())
    }

    /// `response.json()`.
    pub fn json(&self) -> OdooResult<Value> {
        let text = std::str::from_utf8(&self.content)
            .map_err(|e| OdooError::internal(format!("response body is not UTF-8: {e}")))?;
        serde_json::from_str(text)
            .map(Value::from_json)
            .map_err(|e| OdooError::internal(format!("invalid JSON in response body: {e}")))
    }

    /// `response.raise_for_status()`.
    pub fn raise_for_status(&self) -> OdooResult<()> {
        if self.status_code >= 400 {
            return Err(OdooError::internal(format!(
                "{} HTTP Error for url: {}",
                self.status_code,
                self.header("location").unwrap_or_default()
            )));
        }
        Ok(())
    }
}

/// `requests.head(url, timeout=...)` (main.py:112).
pub async fn head(_url: &str, _timeout: f64) -> OdooResult<HttpResponse> {
    todo!("TODO(port): main.py:112 outbound HTTP request (requests.head) — needs an HTTP client crate (reqwest is in [workspace.dependencies])")
}

/// `requests.get(url, timeout=...)` (main.py:552, main.py:666).
pub async fn get(_url: &str, _timeout: Option<f64>) -> OdooResult<HttpResponse> {
    todo!("TODO(port): main.py:552 outbound HTTP request (requests.get) — needs an HTTP client crate (reqwest is in [workspace.dependencies])")
}

/// `requests.post(url, data=params, timeout=...)` (main.py:546, main.py:826).
pub async fn post(_url: &str, _data: &Object, _timeout: Option<f64>) -> OdooResult<HttpResponse> {
    todo!("TODO(port): main.py:546 outbound HTTP request (requests.post) — needs an HTTP client crate (reqwest is in [workspace.dependencies])")
}
