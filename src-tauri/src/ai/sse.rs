//! Incremental Server-Sent Events (SSE) parser for provider streaming endpoints.

use futures::StreamExt;
use tokio_util::sync::CancellationToken;

use super::gateway::{endpoint_request_url, ProviderRuntime};
use super::AiError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    pub event: Option<String>,
    pub data: String,
}

#[derive(Debug, Default)]
pub struct SseDecoder {
    buffer: Vec<u8>,
}

impl SseDecoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, chunk: &[u8]) -> Vec<SseEvent> {
        self.buffer.extend_from_slice(chunk);
        let mut out = Vec::new();
        loop {
            // Find double newline boundary supporting \n\n and \r\n\r\n.
            let boundary = find_boundary(&self.buffer);
            let Some((end, delim_len)) = boundary else {
                break;
            };
            let block = self.buffer.drain(..end).collect::<Vec<u8>>();
            self.buffer.drain(..delim_len);
            if let Some(ev) = parse_block(&block) {
                out.push(ev);
            }
        }
        out
    }

    pub fn finish(mut self) -> Vec<SseEvent> {
        if self.buffer.iter().all(u8::is_ascii_whitespace) {
            self.buffer.clear();
            return Vec::new();
        }
        let mut rest = std::mem::take(&mut self.buffer);
        rest.extend_from_slice(b"\n\n");
        self.push(&rest)
    }
}

/// Sends a streaming SSE POST request and feeds decoded events to `on_event`.
/// Returning `false` from `on_event` stops reading immediately (e.g. `[DONE]`).
/// Every network read and error-body read selects on `cancel`.
pub(crate) async fn stream_sse_events<F>(
    runtime: &ProviderRuntime,
    body: &serde_json::Value,
    cancel: &CancellationToken,
    mut on_event: F,
) -> Result<(), AiError>
where
    F: FnMut(SseEvent) -> bool,
{
    let url = endpoint_request_url(&runtime.kind, &runtime.base_url);
    let req = runtime.apply_auth(
        runtime
            .client
            .post(&url)
            .json(body)
            .header("accept", "text/event-stream"),
    );
    let resp = runtime.send(req, cancel.clone()).await?;
    let status = resp.status().as_u16();
    if (300..400).contains(&status) {
        return Err(AiError::Http {
            status,
            detail: "redirect responses are refused for LLM endpoints".to_string(),
        });
    }
    if !(200..300).contains(&status) {
        let bytes = tokio::select! {
            _ = cancel.cancelled() => return Err(AiError::Cancelled),
            res = resp.bytes() => res.map_err(|e| map_stream_reqwest_err(runtime, e))?,
        };
        let text = String::from_utf8_lossy(&bytes);
        let detail = runtime.sanitize_error_text(&text, 500);
        if status == 401 || status == 403 {
            return Err(AiError::Auth(format!("HTTP {status}: {detail}")));
        }
        return Err(AiError::Http { status, detail });
    }

    let mut stream = resp.bytes_stream();
    let mut dec = SseDecoder::new();
    loop {
        let next = tokio::select! {
            _ = cancel.cancelled() => return Err(AiError::Cancelled),
            next = stream.next() => next,
        };
        match next {
            Some(Ok(bytes)) => {
                for ev in dec.push(&bytes) {
                    if !on_event(ev) {
                        return Ok(());
                    }
                }
            }
            Some(Err(e)) => {
                if cancel.is_cancelled() {
                    return Err(AiError::Cancelled);
                }
                return Err(map_stream_reqwest_err(runtime, e));
            }
            None => break,
        }
    }

    for ev in dec.finish() {
        if !on_event(ev) {
            break;
        }
    }
    Ok(())
}

fn map_stream_reqwest_err(runtime: &ProviderRuntime, e: reqwest::Error) -> AiError {
    if e.is_timeout() {
        AiError::Timeout
    } else {
        let clean = e.without_url().to_string();
        AiError::Network(runtime.sanitize_error_text(&clean, 300))
    }
}

fn find_boundary(buf: &[u8]) -> Option<(usize, usize)> {
    for i in 0..buf.len().saturating_sub(1) {
        if buf[i] == b'\n' && buf[i + 1] == b'\n' {
            return Some((i, 2));
        }
        if i + 3 < buf.len()
            && buf[i] == b'\r'
            && buf[i + 1] == b'\n'
            && buf[i + 2] == b'\r'
            && buf[i + 3] == b'\n'
        {
            return Some((i, 4));
        }
    }
    None
}

fn parse_block(bytes: &[u8]) -> Option<SseEvent> {
    let text = String::from_utf8_lossy(bytes);
    let mut event: Option<String> = None;
    let mut data_lines: Vec<&str> = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.is_empty() || line.starts_with(':') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("event:") {
            event = Some(rest.trim().to_string());
        } else if let Some(rest) = line.strip_prefix("data:") {
            data_lines.push(rest.strip_prefix(' ').unwrap_or(rest));
        }
    }
    if event.is_none() && data_lines.is_empty() {
        return None;
    }
    Some(SseEvent {
        event,
        data: data_lines.join("\n"),
    })
}

/// Incremental UTF-8 JSON-line / SSE helper for OpenAI `data:` chunks.
pub fn parse_openai_sse_data(data: &str) -> Option<serde_json::Value> {
    if data.trim() == "[DONE]" {
        return None;
    }
    serde_json::from_str::<serde_json::Value>(data.trim()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_split_chunks_crlf_and_multiline() {
        let mut dec = SseDecoder::new();
        let bytes = b"event: message\ndata: {\"a\":\ndata: 1}\r\n\r\n: comment\ndata: [DONE]\n\n";
        let mut got = Vec::new();
        for part in bytes.chunks(7) {
            got.extend(dec.push(part));
        }
        got.extend(dec.finish());
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].event.as_deref(), Some("message"));
        assert_eq!(got[0].data, "{\"a\":\n1}");
        assert_eq!(got[1].data, "[DONE]");
        assert!(parse_openai_sse_data(&got[1].data).is_none());
        assert!(parse_openai_sse_data("{\"choices\":[]}").is_some());
    }

    #[test]
    fn finish_flushes_trailing_block_once_without_duplication() {
        let mut dec = SseDecoder::new();
        let events = dec.push(b"data: {\"a\":1}\n\ndata: {\"b\":2}");
        assert_eq!(events.len(), 1);
        let tail = dec.finish();
        assert_eq!(tail.len(), 1);
        assert_eq!(tail[0].data, "{\"b\":2}");
    }

    #[tokio::test]
    async fn wiremock_sse_response_parses_incrementally() {
        use futures::StreamExt;
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/chat/completions"))
            .respond_with(
                ResponseTemplate::new(200).set_body_raw(
                    b"data: {\"choices\":[{\"delta\":{\"content\":\"hi\"}}]}\n\ndata: [DONE]\n\n"
                        .to_vec(),
                    "text/event-stream",
                ),
            )
            .mount(&server)
            .await;
        let resp = reqwest::Client::new()
            .post(format!("{}/v1/chat/completions", server.uri()))
            .send()
            .await
            .unwrap();
        let mut stream = resp.bytes_stream();
        let mut dec = SseDecoder::new();
        let mut seen = Vec::new();
        while let Some(Ok(chunk)) = stream.next().await {
            for ev in dec.push(&chunk) {
                if let Some(v) = parse_openai_sse_data(&ev.data) {
                    seen.push(v);
                }
            }
        }
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0]["choices"][0]["delta"]["content"], "hi");
    }
}
