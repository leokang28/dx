//! Unified NDJSON heartbeat streaming and OpenAI-compatible SSE upstream pump.
use super::{AiAssistantConfig, ChatMessage, FALLBACK_AI_MODEL, build_grounded_messages};
use crate::infrastructure::http_client::{
    HttpScheme, ParsedUrl, redact_secrets, shared_tls_connector,
};
use axum::body::{Body, Bytes};
use futures_core::Stream;
use rustls_pki_types::ServerName;
use std::{
    convert::Infallible,
    pin::Pin,
    task::{Context, Poll},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader},
    net::TcpStream,
    sync::mpsc,
    time::timeout,
};

pub(super) struct MpscBytesStream {
    pub(super) rx: mpsc::Receiver<std::result::Result<Bytes, Infallible>>,
}

impl Stream for MpscBytesStream {
    type Item = std::result::Result<Bytes, Infallible>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.rx.poll_recv(cx)
    }
}

fn ndjson_line(val: &serde_json::Value) -> Bytes {
    let mut s = serde_json::to_string(val).unwrap_or_else(|_| "{}".into());
    s.push('\n');
    Bytes::from(s)
}

async fn send_frame(
    tx: &mpsc::Sender<std::result::Result<Bytes, Infallible>>,
    val: serde_json::Value,
) -> bool {
    tx.send(Ok(ndjson_line(&val))).await.is_ok()
}

/// Spawn a live chunked `application/x-ndjson` `Body` streaming either an OpenAI-compatible SSE
/// endpoint (with real `heartbeat_interval` ping injection during upstream silence) OR the
/// deterministic local fact-grounded summary fallback when `DX_AI_BASE_URL` is unconfigured.
pub fn spawn_ai_ndjson_body(
    config: AiAssistantConfig,
    mode: &'static str,
    facts_hash: String,
    facts_json: String,
    user_prompt: Option<String>,
    fallback_chunks: Vec<String>,
) -> Body {
    let (tx, rx) = mpsc::channel::<std::result::Result<Bytes, Infallible>>(64);
    tokio::spawn(async move {
        let external = config.is_external_configured();
        let active_model = if external {
            config.model.clone()
        } else {
            FALLBACK_AI_MODEL.to_string()
        };

        let meta = serde_json::json!({
            "type": "meta",
            "mode": mode,
            "model": active_model,
            "grounded_facts_hash": facts_hash,
            "fallback": !external,
            "compliance_guardrail": true,
            "heartbeat_secs": config.heartbeat_interval.as_secs(),
        });
        if !send_frame(&tx, meta).await {
            return;
        }

        if !external {
            for chunk in fallback_chunks {
                if !send_frame(
                    &tx,
                    serde_json::json!({
                        "type": "delta",
                        "text": chunk,
                    }),
                )
                .await
                {
                    return;
                }
            }
            let _ = send_frame(
                &tx,
                serde_json::json!({
                    "type": "done",
                    "finish_reason": "deterministic_fallback",
                }),
            )
            .await;
            return;
        }

        let messages = build_grounded_messages(mode, &facts_json, user_prompt.as_deref());
        let base_url = config.base_url.clone().unwrap_or_default();
        if let Err(err_msg) = stream_openai_compatible(
            &base_url,
            config.api_key.as_deref(),
            &config.model,
            &messages,
            config.heartbeat_interval,
            config.stream_timeout,
            &tx,
        )
        .await
        {
            let _ = send_frame(
                &tx,
                serde_json::json!({
                    "type": "error",
                    "message": redact_secrets(&err_msg),
                }),
            )
            .await;
        }
    });

    Body::from_stream(MpscBytesStream { rx })
}

async fn stream_openai_compatible(
    base_url: &str,
    api_key: Option<&str>,
    model: &str,
    messages: &[ChatMessage],
    heartbeat_interval: Duration,
    stream_timeout: Duration,
    out_tx: &mpsc::Sender<std::result::Result<Bytes, Infallible>>,
) -> std::result::Result<(), String> {
    let parsed = ParsedUrl::parse(base_url).map_err(|e| format!("invalid DX_AI_BASE_URL: {e}"))?;
    let endpoint_path = if parsed.base_path.ends_with("/v1") {
        format!("{}/chat/completions", parsed.base_path)
    } else if parsed.base_path.ends_with("/chat/completions") {
        parsed.base_path.clone()
    } else {
        format!("{}/v1/chat/completions", parsed.base_path)
    };

    let payload = serde_json::to_vec(&serde_json::json!({
        "model": model,
        "stream": true,
        "temperature": 0.2,
        "messages": messages,
    }))
    .map_err(|e| format!("serialize chat request failed: {e}"))?;

    let mut req_buf = Vec::with_capacity(512 + payload.len());
    req_buf.extend_from_slice(format!("POST {endpoint_path} HTTP/1.1\r\n").as_bytes());
    req_buf.extend_from_slice(format!("Host: {}\r\n", parsed.host_header()).as_bytes());
    req_buf.extend_from_slice(b"User-Agent: dx-v2-ai\r\n");
    req_buf.extend_from_slice(b"Accept: text/event-stream\r\n");
    req_buf.extend_from_slice(b"Content-Type: application/json\r\n");
    req_buf.extend_from_slice(b"Connection: close\r\n");
    if let Some(key) = api_key {
        req_buf.extend_from_slice(format!("Authorization: Bearer {key}\r\n").as_bytes());
    }
    req_buf.extend_from_slice(format!("Content-Length: {}\r\n\r\n", payload.len()).as_bytes());
    req_buf.extend_from_slice(&payload);

    let (line_tx, mut line_rx) = mpsc::channel::<std::result::Result<String, String>>(64);
    let connect_timeout = Duration::from_secs(15);
    let addr = format!("{}:{}", parsed.host, parsed.port);
    let host_for_tls = parsed.host.clone();
    let scheme = parsed.scheme.clone();

    let reader_task = tokio::spawn(async move {
        let tcp = match timeout(connect_timeout, TcpStream::connect(&addr)).await {
            Ok(Ok(s)) => s,
            Ok(Err(e)) => {
                let _ = line_tx
                    .send(Err(format!("upstream AI TCP connect failed: {e}")))
                    .await;
                return;
            }
            Err(_) => {
                let _ = line_tx
                    .send(Err("upstream AI TCP connect timeout".into()))
                    .await;
                return;
            }
        };
        let _ = tcp.set_nodelay(true);

        match scheme {
            HttpScheme::Http => {
                pump_sse_over_stream(tcp, &req_buf, connect_timeout, &line_tx).await;
            }
            HttpScheme::Https => {
                let server_name = match ServerName::try_from(host_for_tls) {
                    Ok(sn) => sn,
                    Err(_) => {
                        let _ = line_tx
                            .send(Err("invalid TLS server name for DX_AI_BASE_URL".into()))
                            .await;
                        return;
                    }
                };
                match timeout(
                    connect_timeout,
                    shared_tls_connector().connect(server_name, tcp),
                )
                .await
                {
                    Ok(Ok(tls)) => {
                        pump_sse_over_stream(tls, &req_buf, connect_timeout, &line_tx).await;
                    }
                    Ok(Err(e)) => {
                        let _ = line_tx
                            .send(Err(format!("upstream AI TLS handshake failed: {e}")))
                            .await;
                    }
                    Err(_) => {
                        let _ = line_tx
                            .send(Err("upstream AI TLS handshake timeout".into()))
                            .await;
                    }
                }
            }
        }
    });

    let started = Instant::now();
    let mut last_frame_at = Instant::now();
    let mut heartbeat = tokio::time::interval(heartbeat_interval);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Consume the immediate first tick so first ping fires after `heartbeat_interval`.
    heartbeat.tick().await;

    loop {
        if started.elapsed() >= stream_timeout {
            reader_task.abort();
            return Err("AI streaming request timed out".into());
        }
        tokio::select! {
            biased;
            maybe_line = line_rx.recv() => {
                match maybe_line {
                    Some(Ok(line)) => {
                        let trimmed = line.trim();
                        if trimmed.is_empty() || trimmed.starts_with(':') {
                            continue;
                        }
                        if let Some(data) = trimmed.strip_prefix("data:").map(str::trim) {
                            if data == "[DONE]" {
                                break;
                            }
                            if let Ok(json) = serde_json::from_str::<serde_json::Value>(data) {
                                let delta = &json["choices"][0]["delta"];
                                if let Some(text) = delta["content"].as_str()
                                    && !text.is_empty()
                                {
                                    last_frame_at = Instant::now();
                                    if !send_frame(out_tx, serde_json::json!({
                                        "type": "delta",
                                        "text": text,
                                    })).await {
                                        reader_task.abort();
                                        return Ok(());
                                    }
                                }
                            }
                        }
                    }
                    Some(Err(err_msg)) => {
                        reader_task.abort();
                        return Err(err_msg);
                    }
                    None => {
                        break;
                    }
                }
            }
            _ = heartbeat.tick() => {
                if last_frame_at.elapsed() >= heartbeat_interval {
                    last_frame_at = Instant::now();
                    if !send_frame(out_tx, serde_json::json!({ "type": "ping" })).await {
                        reader_task.abort();
                        return Ok(());
                    }
                }
            }
        }
    }

    reader_task.abort();
    let _ = send_frame(
        out_tx,
        serde_json::json!({
            "type": "done",
            "finish_reason": "stop",
        }),
    )
    .await;
    Ok(())
}

async fn pump_sse_over_stream<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    req_buf: &[u8],
    write_timeout: Duration,
    line_tx: &mpsc::Sender<std::result::Result<String, String>>,
) {
    let mut reader = BufReader::new(stream);
    match timeout(write_timeout, async {
        reader.get_mut().write_all(req_buf).await?;
        reader.get_mut().flush().await
    })
    .await
    {
        Ok(Ok(())) => {}
        Ok(Err(e)) => {
            let _ = line_tx
                .send(Err(format!("upstream AI write failed: {e}")))
                .await;
            return;
        }
        Err(_) => {
            let _ = line_tx.send(Err("upstream AI write timeout".into())).await;
            return;
        }
    }

    let mut status_line = String::new();
    match reader.read_line(&mut status_line).await {
        Ok(0) => {
            let _ = line_tx
                .send(Err("upstream AI closed connection before status".into()))
                .await;
            return;
        }
        Ok(_) => {}
        Err(e) => {
            let _ = line_tx
                .send(Err(format!("upstream AI status read failed: {e}")))
                .await;
            return;
        }
    }
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let mut chunked = false;
    loop {
        let mut hline = String::new();
        match reader.read_line(&mut hline).await {
            Ok(0) => {
                let _ = line_tx
                    .send(Err("upstream AI truncated response headers".into()))
                    .await;
                return;
            }
            Ok(_) => {
                if hline == "\r\n" || hline == "\n" {
                    break;
                }
                if let Some((k, v)) = hline.split_once(':')
                    && k.trim().eq_ignore_ascii_case("transfer-encoding")
                    && v.to_ascii_lowercase().contains("chunked")
                {
                    chunked = true;
                }
            }
            Err(e) => {
                let _ = line_tx
                    .send(Err(format!("upstream AI header read failed: {e}")))
                    .await;
                return;
            }
        }
    }

    if !(200..300).contains(&status) {
        let mut err_body = vec![0u8; 512];
        let n = reader.read(&mut err_body).await.unwrap_or(0);
        let snippet = String::from_utf8_lossy(&err_body[..n]);
        let _ = line_tx
            .send(Err(format!(
                "upstream AI returned HTTP {status}: {}",
                snippet.trim()
            )))
            .await;
        return;
    }

    if chunked {
        let mut carry = Vec::<u8>::new();
        loop {
            let mut size_line = String::new();
            match reader.read_line(&mut size_line).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
            let hex_part = size_line.split(';').next().unwrap_or("").trim();
            let Ok(sz) = usize::from_str_radix(hex_part, 16) else {
                break;
            };
            if sz == 0 {
                break;
            }
            let mut chunk = vec![0u8; sz];
            if reader.read_exact(&mut chunk).await.is_err() {
                break;
            }
            let mut crlf = [0u8; 2];
            let _ = reader.read_exact(&mut crlf).await;
            carry.extend_from_slice(&chunk);
            while let Some(pos) = carry.iter().position(|&b| b == b'\n') {
                let line_bytes: Vec<u8> = carry.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line_bytes).into_owned();
                if line_tx.send(Ok(line)).await.is_err() {
                    return;
                }
            }
        }
        if !carry.is_empty() {
            let _ = line_tx
                .send(Ok(String::from_utf8_lossy(&carry).into_owned()))
                .await;
        }
    } else {
        loop {
            let mut line = String::new();
            match reader.read_line(&mut line).await {
                Ok(0) => break,
                Ok(_) => {
                    if line_tx.send(Ok(line)).await.is_err() {
                        return;
                    }
                }
                Err(e) => {
                    let _ = line_tx
                        .send(Err(format!("upstream AI stream read failed: {e}")))
                        .await;
                    return;
                }
            }
        }
    }
}
