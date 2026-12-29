use std::sync::{Arc, Mutex};
use std::time::Duration;

use byok_budget_lib::ai::anthropic::AnthropicGateway;
use byok_budget_lib::ai::gateway::ProviderRuntime;
use byok_budget_lib::ai::openai::OpenAiGateway;
use byok_budget_lib::ai::openai_compat::OpenAiCompatibleGateway;
use byok_budget_lib::ai::{
    AiError, ChatCompletionRequest, ChatMessage, ChatRequest, ChatTurnMessage, InferenceGateway,
    ToolCall, ToolSpec,
};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn runtime(kind: &str, base_url: &str, api_key: Option<&str>) -> ProviderRuntime {
    ProviderRuntime {
        kind: kind.to_string(),
        base_url: base_url.to_string(),
        model: "test-model".to_string(),
        api_key: api_key.map(str::to_string),
        client: reqwest::Client::new(),
        is_local: true,
        auth_mode: "api_key".into(),
    }
}

fn tool_spec(name: &str) -> ToolSpec {
    ToolSpec {
        name: name.to_string(),
        description: format!("{name} tool"),
        parameters: json!({ "type": "object", "properties": {} }),
    }
}

struct RawServer {
    base_url: String,
    request_body: Arc<Mutex<Option<Value>>>,
    handle: JoinHandle<()>,
}

async fn read_http_request(stream: &mut TcpStream) -> Vec<u8> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    let header_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        let n = stream.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            return Vec::new();
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let headers = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let content_len = headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let total = header_end + 4 + content_len;
    while buf.len() < total {
        let n = stream.read(&mut tmp).await.unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    buf[header_end + 4..buf.len().min(total)].to_vec()
}

async fn write_chunked_dribble(
    stream: &mut TcpStream,
    body: &[u8],
    sizes: &[usize],
    delay_ms: u64,
) {
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
    stream.write_all(head.as_bytes()).await.unwrap();
    stream.flush().await.unwrap();
    if sizes.is_empty() {
        stream.write_all(b"0\r\n\r\n").await.unwrap();
        return;
    }
    let mut offset = 0;
    let mut i = 0;
    while offset < body.len() {
        let n = sizes[i % sizes.len()].max(1);
        let end = (offset + n).min(body.len());
        let piece = &body[offset..end];
        let prefix = format!("{:X}\r\n", piece.len());
        stream.write_all(prefix.as_bytes()).await.unwrap();
        stream.write_all(piece).await.unwrap();
        stream.write_all(b"\r\n").await.unwrap();
        stream.flush().await.unwrap();
        offset = end;
        i += 1;
        if delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
    }
    stream.write_all(b"0\r\n\r\n").await.unwrap();
    stream.flush().await.unwrap();
}

async fn spawn_raw_server(
    body: Vec<u8>,
    sizes: Vec<usize>,
    delay_ms: u64,
    stall_after_headers: bool,
) -> RawServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let request_body = Arc::new(Mutex::new(None));
    let captured = request_body.clone();
    let handle = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let _ = stream.set_nodelay(true);
            let raw = read_http_request(&mut stream).await;
            if let Ok(v) = serde_json::from_slice::<Value>(&raw) {
                *captured.lock().unwrap() = Some(v);
            }
            if stall_after_headers {
                let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
                let _ = stream.write_all(head.as_bytes()).await;
                let _ = stream.flush().await;
                tokio::time::sleep(Duration::from_secs(30)).await;
                return;
            }
            write_chunked_dribble(&mut stream, &body, &sizes, delay_ms).await;
        }
    });
    RawServer {
        base_url: format!("http://{addr}/v1"),
        request_body,
        handle,
    }
}

fn data_event(v: &Value, crlf: bool) -> String {
    if crlf {
        format!("data: {v}\r\n\r\n")
    } else {
        format!("data: {v}\n\n")
    }
}

#[tokio::test]
async fn openai_stream_dribbles_utf8_tool_fragments_and_round_trips_messages() {
    let mut sse = String::new();
    sse.push_str(&data_event(
        &json!({"choices":[{"delta":{"role":"assistant","content":"Hello "}}]}),
        false,
    ));
    sse.push_str(&data_event(
        &json!({"choices":[{"delta":{"content":"world €"}}]}),
        true,
    ));
    sse.push_str(&data_event(
        &json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"search_transactions","arguments":"{\"lim"}}]}}]}),
        false,
    ));
    sse.push_str(&data_event(
        &json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"it\":10,\"q\""}}]}}]}),
        true,
    ));
    sse.push_str(&data_event(
        &json!({"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":":\"coffee\"}"}}]}}]}),
        false,
    ));
    sse.push_str(&data_event(
        &json!({"choices":[{"delta":{"tool_calls":[{"index":1,"id":"call_2","type":"function","function":{"name":"get_budget_summary","arguments":"{}"}}]}}]}),
        true,
    ));
    sse.push_str(&data_event(
        &json!({"choices":[{"delta":{},"finish_reason":"tool_calls"}]}),
        false,
    ));
    sse.push_str(&data_event(
        &json!({"choices":[],"usage":{"prompt_tokens":42,"completion_tokens":17}}),
        true,
    ));
    sse.push_str("data: [DONE]\n\n");

    let server = spawn_raw_server(sse.into_bytes(), vec![3, 7, 2, 5, 4, 6], 1, false).await;
    let gw = OpenAiGateway::new(runtime("openai", &server.base_url, Some("test-key")));
    let req = ChatRequest {
        system: "You are helpful.".to_string(),
        messages: vec![
            ChatTurnMessage::user("Find coffee"),
            ChatTurnMessage::assistant_tool_calls(
                "",
                vec![ToolCall {
                    id: "prev_1".to_string(),
                    name: "search_transactions".to_string(),
                    arguments: json!({"limit": 5}),
                }],
            ),
            ChatTurnMessage::tool_result("prev_1", "[]"),
        ],
        tools: vec![
            tool_spec("search_transactions"),
            tool_spec("get_budget_summary"),
        ],
        max_output_tokens: 256,
        stream: true,
    };

    let deltas = Arc::new(Mutex::new(Vec::<String>::new()));
    let d2 = deltas.clone();
    let out = gw
        .chat_completion(
            req,
            &move |s| d2.lock().unwrap().push(s),
            &CancellationToken::new(),
        )
        .await
        .unwrap();

    let seen = deltas.lock().unwrap().clone();
    assert!(seen.contains(&"Hello ".to_string()), "deltas: {seen:?}");
    assert!(seen.contains(&"world €".to_string()), "deltas: {seen:?}");
    assert_eq!(out.text, "Hello world €");
    assert_eq!(out.tool_calls.len(), 2);
    assert_eq!(out.tool_calls[0].id, "call_1");
    assert_eq!(out.tool_calls[0].name, "search_transactions");
    assert_eq!(
        out.tool_calls[0].arguments,
        json!({"limit":10,"q":"coffee"})
    );
    assert_eq!(out.tool_calls[1].id, "call_2");
    assert_eq!(out.tool_calls[1].name, "get_budget_summary");
    assert_eq!(out.tool_calls[1].arguments, json!({}));
    assert_eq!(out.prompt_tokens, 42);
    assert_eq!(out.completion_tokens, 17);
    assert_eq!(out.finish_reason.as_deref(), Some("tool_calls"));

    let body = server.request_body.lock().unwrap().clone().unwrap();
    assert_eq!(body["stream"], true);
    assert_eq!(body["stream_options"]["include_usage"], true);
    assert_eq!(body["messages"][0]["role"], "system");
    assert_eq!(body["messages"][0]["content"], "You are helpful.");
    assert_eq!(body["messages"][2]["role"], "assistant");
    assert!(body["messages"][2]["content"].is_null());
    assert_eq!(
        body["messages"][2]["tool_calls"][0]["function"]["arguments"],
        "{\"limit\":5}"
    );
    assert_eq!(body["messages"][3]["role"], "tool");
    assert_eq!(body["messages"][3]["tool_call_id"], "prev_1");

    server.handle.await.unwrap();
}

#[tokio::test]
async fn openai_non_streaming_parses_tool_calls_and_content_parts() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": [
                        {"type": "text", "text": "Let me "},
                        {"type": "text", "text": "look."}
                    ],
                    "tool_calls": [
                        {"id": "call_9", "type": "function", "function": {"name": "lookup", "arguments": "{\"x\":1}"}},
                        {"id": "call_10", "type": "function", "function": {"name": "noop", "arguments": "invalid"}}
                    ]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": {"prompt_tokens": 11, "completion_tokens": 7}
        })))
        .mount(&server)
        .await;

    let gw = OpenAiGateway::new(runtime("openai", &format!("{}/v1", server.uri()), None));
    let out = gw
        .chat_completion(
            ChatRequest {
                system: String::new(),
                messages: vec![ChatTurnMessage::user("hi")],
                tools: vec![tool_spec("lookup")],
                max_output_tokens: 128,
                stream: false,
            },
            &|_| {},
            &CancellationToken::new(),
        )
        .await
        .unwrap();

    assert_eq!(out.text, "Let me look.");
    assert_eq!(out.tool_calls.len(), 2);
    assert_eq!(out.tool_calls[0].arguments, json!({"x": 1}));
    assert_eq!(out.tool_calls[1].arguments, json!({}));
    assert_eq!(out.prompt_tokens, 11);
    assert_eq!(out.completion_tokens, 7);
    assert_eq!(out.finish_reason.as_deref(), Some("tool_calls"));
}

#[tokio::test]
async fn anthropic_stream_parses_parallel_tools_usage_and_merges_tool_results() {
    let events = [
        json!({"type":"message_start","message":{"usage":{"input_tokens":123,"output_tokens":1}}}),
        json!({"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Checking "}}),
        json!({"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"budgets"}}),
        json!({"type":"content_block_stop","index":0}),
        json!({"type":"content_block_start","index":1,"content_block":{"type":"tool_use","id":"toolu_1","name":"get_budget_summary","input":{}}}),
        json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"toolu_2","name":"list_accounts","input":{}}}),
        json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"{\"month\":"}}),
        json!({"type":"content_block_delta","index":2,"delta":{"type":"input_json_delta","partial_json":"{\"active\":true}"}}),
        json!({"type":"content_block_delta","index":1,"delta":{"type":"input_json_delta","partial_json":"\"2026-05\"}"}}),
        json!({"type":"content_block_stop","index":1}),
        json!({"type":"content_block_stop","index":2}),
        json!({"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":29}}),
        json!({"type":"message_stop"}),
    ];
    let mut sse = String::new();
    for ev in &events {
        let name = ev["type"].as_str().unwrap();
        sse.push_str(&format!("event: {name}\n"));
        sse.push_str(&data_event(ev, false));
    }

    let server = spawn_raw_server(sse.into_bytes(), vec![5, 2, 11, 3], 1, false).await;
    let gw = AnthropicGateway::new(runtime("anthropic", &server.base_url, Some("anth-key")));
    let deltas = Arc::new(Mutex::new(Vec::<String>::new()));
    let d2 = deltas.clone();
    let out = gw
        .chat_completion(
            ChatRequest {
                system: "Be concise.".to_string(),
                messages: vec![
                    ChatTurnMessage::user("Check May budget"),
                    ChatTurnMessage::assistant_tool_calls(
                        "",
                        vec![
                            ToolCall {
                                id: "toolu_1".into(),
                                name: "get_budget_summary".into(),
                                arguments: json!({"month": "2026-05"}),
                            },
                            ToolCall {
                                id: "toolu_2".into(),
                                name: "list_accounts".into(),
                                arguments: json!({}),
                            },
                        ],
                    ),
                    ChatTurnMessage::tool_result("toolu_1", "summary-json"),
                    ChatTurnMessage::tool_result("toolu_2", "accounts-json"),
                ],
                tools: vec![tool_spec("get_budget_summary"), tool_spec("list_accounts")],
                max_output_tokens: 500,
                stream: true,
            },
            &move |s| d2.lock().unwrap().push(s),
            &CancellationToken::new(),
        )
        .await
        .unwrap();

    assert_eq!(deltas.lock().unwrap().join(""), "Checking budgets");
    assert_eq!(out.text, "Checking budgets");
    assert_eq!(out.tool_calls.len(), 2);
    assert_eq!(out.tool_calls[0].id, "toolu_1");
    assert_eq!(out.tool_calls[0].name, "get_budget_summary");
    assert_eq!(out.tool_calls[0].arguments, json!({"month": "2026-05"}));
    assert_eq!(out.tool_calls[1].id, "toolu_2");
    assert_eq!(out.tool_calls[1].arguments, json!({"active": true}));
    assert_eq!(out.prompt_tokens, 123);
    assert_eq!(out.completion_tokens, 29);
    assert_eq!(out.finish_reason.as_deref(), Some("tool_use"));

    let body = server.request_body.lock().unwrap().clone().unwrap();
    assert_eq!(body["stream"], true);
    assert_eq!(body["system"], "Be concise.");
    let msgs = body["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[2]["role"], "user");
    assert_eq!(msgs[2]["content"].as_array().unwrap().len(), 2);
    assert_eq!(msgs[2]["content"][0]["type"], "tool_result");
    assert_eq!(msgs[2]["content"][0]["tool_use_id"], "toolu_1");
    assert_eq!(msgs[2]["content"][1]["tool_use_id"], "toolu_2");
    assert_eq!(body["tools"][0]["name"], "get_budget_summary");
    assert!(body["tools"][0].get("input_schema").is_some());

    server.handle.await.unwrap();
}

#[tokio::test]
async fn anthropic_non_streaming_parses_text_and_tools() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "content": [
                {"type": "text", "text": "First "},
                {"type": "text", "text": "second"},
                {"type": "tool_use", "id": "toolu_x", "name": "get_budget_summary", "input": {"month": "2026-05"}}
            ],
            "stop_reason": "tool_use",
            "usage": {"input_tokens": 64, "output_tokens": 21}
        })))
        .mount(&server)
        .await;

    let gw = AnthropicGateway::new(runtime("anthropic", &format!("{}/v1", server.uri()), None));
    let deltas = Arc::new(Mutex::new(Vec::<String>::new()));
    let d2 = deltas.clone();
    let out = gw
        .chat_completion(
            ChatRequest {
                system: String::new(),
                messages: vec![ChatTurnMessage::user("summary?")],
                tools: vec![tool_spec("get_budget_summary")],
                max_output_tokens: 300,
                stream: false,
            },
            &move |s| d2.lock().unwrap().push(s),
            &CancellationToken::new(),
        )
        .await
        .unwrap();

    assert_eq!(out.text, "First second");
    assert_eq!(deltas.lock().unwrap().join(""), "First second");
    assert_eq!(out.tool_calls.len(), 1);
    assert_eq!(out.tool_calls[0].id, "toolu_x");
    assert_eq!(out.tool_calls[0].arguments, json!({"month": "2026-05"}));
    assert_eq!(out.prompt_tokens, 64);
    assert_eq!(out.completion_tokens, 21);
    assert_eq!(out.finish_reason.as_deref(), Some("tool_use"));
}

#[tokio::test]
async fn cancellation_stops_pending_stream_promptly() {
    let server = spawn_raw_server(Vec::new(), vec![8], 0, true).await;
    let gw = OpenAiGateway::new(runtime("openai", &server.base_url, None));
    let cancel = CancellationToken::new();
    let cancel_task = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        cancel_task.cancel();
    });

    let result = tokio::time::timeout(
        Duration::from_secs(2),
        gw.chat_completion(
            ChatRequest {
                system: String::new(),
                messages: vec![ChatTurnMessage::user("hang")],
                tools: Vec::new(),
                max_output_tokens: 64,
                stream: true,
            },
            &|_| {},
            &cancel,
        ),
    )
    .await
    .expect("chat_completion should return quickly after cancellation");

    assert!(matches!(result, Err(AiError::Cancelled)));
    server.handle.abort();
}

#[tokio::test]
async fn http_errors_map_to_auth_or_http_and_redact_api_key() {
    let secret = "sk-live-secret-12345";
    let server401 = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(401).set_body_string(format!("invalid key {secret}")))
        .mount(&server401)
        .await;
    let gw401 = AnthropicGateway::new(runtime(
        "anthropic",
        &format!("{}/v1", server401.uri()),
        Some(secret),
    ));
    let err401 = gw401
        .chat_completion(
            ChatRequest {
                system: String::new(),
                messages: vec![ChatTurnMessage::user("hi")],
                tools: Vec::new(),
                max_output_tokens: 64,
                stream: true,
            },
            &|_| {},
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(matches!(err401, AiError::Auth(_)), "got {err401:?}");
    assert!(!err401.to_string().contains(secret));

    let server500 = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(500).set_body_string(format!("server saw {secret}")))
        .mount(&server500)
        .await;
    let gw500 = OpenAiGateway::new(runtime(
        "openai",
        &format!("{}/v1", server500.uri()),
        Some(secret),
    ));
    let err500 = gw500
        .chat_completion(
            ChatRequest {
                system: String::new(),
                messages: vec![ChatTurnMessage::user("hi")],
                tools: Vec::new(),
                max_output_tokens: 64,
                stream: false,
            },
            &|_| {},
            &CancellationToken::new(),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(err500, AiError::Http { status: 500, .. }),
        "got {err500:?}"
    );
    assert!(!err500.to_string().contains(secret));
    if let AiError::Http { detail, .. } = &err500 {
        assert!(detail.contains("[REDACTED_API_KEY]"));
    }
}

#[tokio::test]
async fn openai_compatible_chat_completion_and_legacy_tools_delegate() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "Compat answer",
                    "tool_calls": [{"id":"c1","type":"function","function":{"name":"lookup","arguments":"{\"a\":2}"}}]
                },
                "finish_reason": "tool_calls"
            }],
            "usage": {"prompt_tokens": 9, "completion_tokens": 4}
        })))
        .mount(&server)
        .await;
    let gw = OpenAiCompatibleGateway::new(runtime(
        "openai_compatible",
        &format!("{}/v1", server.uri()),
        None,
    ));
    let out = gw
        .chat_completion(
            ChatRequest {
                system: String::new(),
                messages: vec![ChatTurnMessage::user("hi")],
                tools: vec![tool_spec("lookup")],
                max_output_tokens: 100,
                stream: false,
            },
            &|_| {},
            &CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(out.text, "Compat answer");
    assert_eq!(out.tool_calls[0].arguments, json!({"a": 2}));

    let legacy = gw
        .complete_with_tools(
            ChatCompletionRequest {
                messages: vec![ChatMessage {
                    role: "user".to_string(),
                    content: "hi".to_string(),
                }],
                tools: vec![tool_spec("lookup")],
                max_output_tokens: None,
            },
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(legacy.text.as_deref(), Some("Compat answer"));
    assert_eq!(legacy.tool_calls.len(), 1);
}
