use std::sync::Mutex;
use std::time::Duration;

pub trait BrowserOpener: Send + Sync {
    fn open(&self, url: &str) -> Result<(), String>;
}

/// Production browser opener using tauri-plugin-opener from Rust (never exposed to webview IPC).
pub struct SystemBrowserOpener;

impl BrowserOpener for SystemBrowserOpener {
    fn open(&self, url: &str) -> Result<(), String> {
        if !url.starts_with("https://") {
            return Err("only https:// URLs may be opened".into());
        }
        tauri_plugin_opener::open_url(url, None::<&str>).map_err(|e| e.to_string())
    }
}

#[derive(Debug, Default)]
pub struct RecordingBrowserOpener {
    pub opened: Mutex<Vec<String>>,
}

impl RecordingBrowserOpener {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn opened_urls(&self) -> Vec<String> {
        self.opened.lock().map(|v| v.clone()).unwrap_or_default()
    }
}

impl BrowserOpener for RecordingBrowserOpener {
    fn open(&self, url: &str) -> Result<(), String> {
        if let Ok(mut v) = self.opened.lock() {
            v.push(url.to_string());
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    /// Maximum total HTTP attempts for rate-limit retries on a single request.
    pub max_attempts: u32,
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
    /// Maximum full-pagination restarts from starting_cursor on mutation-during-pagination.
    pub max_mutation_restarts: u32,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 4,
            base_delay_ms: 800,
            max_delay_ms: 5_000,
            max_mutation_restarts: 3,
        }
    }
}

impl RetryPolicy {
    /// Zero-delay policy for deterministic tests (never sleeps wall-clock seconds).
    pub fn no_delay() -> Self {
        Self {
            max_attempts: 3,
            base_delay_ms: 0,
            max_delay_ms: 0,
            max_mutation_restarts: 3,
        }
    }

    pub fn delay_for_attempt(&self, attempt_index: u32) -> Duration {
        if self.base_delay_ms == 0 {
            return Duration::ZERO;
        }
        let exp = self
            .base_delay_ms
            .saturating_mul(1u64 << attempt_index.min(6));
        Duration::from_millis(exp.min(self.max_delay_ms.max(self.base_delay_ms)))
    }

    pub async fn sleep(&self, attempt_index: u32) {
        let d = self.delay_for_attempt(attempt_index);
        if !d.is_zero() {
            tokio::time::sleep(d).await;
        }
    }
}

/// Read an HTTP response body up to `cap` bytes, returning a connector-neutral error string.
pub async fn read_body_bounded(
    resp: &mut reqwest::Response,
    cap: usize,
    label: &str,
) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| e.without_url().to_string())?
    {
        if out.len().saturating_add(chunk.len()) > cap {
            return Err(format!(
                "{label} response exceeded {} MiB size limit",
                cap / (1024 * 1024)
            ));
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Redact credential values and credential-like key/value pairs, then cap to 300 chars.
pub fn sanitize_display_message(raw: &str, secrets_to_redact: &[&str]) -> String {
    let mut s = raw.to_string();
    for sec in secrets_to_redact {
        if sec.len() >= 4 {
            s = s.replace(*sec, "[redacted]");
        }
    }
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(
            r#"(?i)(access_token|client_secret|"secret"|secret)\s*("?\s*[:=]\s*"?)[^\s,"'}]+"#,
        )
        .expect("static sanitizer regex compiles")
    });
    s = re.replace_all(&s, "${1}=${2}[redacted]").to_string();
    // Avoid dumping URLs with query parameters that might contain tokens.
    if s.len() > 300 {
        let truncated: String = s.chars().take(297).collect();
        format!("{truncated}...")
    } else {
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizer_strips_token_values_and_truncates() {
        let secret = "super-secret-value-123";
        let access = "access-sandbox-abcdef";
        let raw = format!(
            "Failed auth with secret={secret} and access_token=\"{access}\" — {}",
            "x".repeat(400)
        );
        let clean = sanitize_display_message(&raw, &[secret, access]);
        assert!(!clean.contains(secret));
        assert!(!clean.contains(access));
        assert!(clean.chars().count() <= 300);
    }
}
