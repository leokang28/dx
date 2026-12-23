use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::{sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[test]
fn parses_http_and_https_urls_and_rejects_userinfo() {
    let u1 = ParsedUrl::parse("https://api.example.com/v1/").unwrap();
    assert_eq!(u1.scheme, HttpScheme::Https);
    assert_eq!(u1.host, "api.example.com");
    assert_eq!(u1.port, 443);
    assert_eq!(u1.base_path, "/v1");
    assert_eq!(u1.host_header(), "api.example.com");

    let u2 = ParsedUrl::parse("http://[::1]:18090/base").unwrap();
    assert_eq!(u2.scheme, HttpScheme::Http);
    assert_eq!(u2.host, "::1");
    assert_eq!(u2.port, 18090);
    assert_eq!(u2.host_header(), "[::1]:18090");

    assert!(ParsedUrl::parse("https://user:pass@example.com").is_err());
    assert!(ParsedUrl::parse("ftp://example.com").is_err());
    // Verify TLS connector initializes cleanly with ring + webpki-roots.
    let _ = shared_tls_connector();
}

#[test]
fn redacts_tokens_keys_and_query_secrets() {
    let raw = "Authorization: Bearer secret123 failed on https://x.io?token=abc&ok=1 with sk-test99 and dxmcp_999";
    let red = redact_secrets(raw);
    assert!(!red.contains("secret123"));
    assert!(!red.contains("abc"));
    assert!(!red.contains("test99"));
    assert!(!red.contains("999"));
    assert!(red.contains("ok=1"));
    assert!(red.contains("Bearer [REDACTED]"));
}

#[tokio::test]
async fn client_does_not_retry_4xx_retries_5xx_and_opens_circuit_breaker() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_srv = hits.clone();

    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let c = hits_srv.fetch_add(1, Ordering::SeqCst);
            let mut buf = [0u8; 1024];
            let _ = sock.read(&mut buf).await;
            let req = String::from_utf8_lossy(&buf);
            let resp = if req.contains("GET /bad") {
                "HTTP/1.1 403 Forbidden\r\nContent-Length: 2\r\nConnection: close\r\n\r\nno"
            } else if req.contains("GET /flaky") && c < 2 {
                "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 3\r\nConnection: close\r\n\r\nerr"
            } else if req.contains("GET /always500") {
                "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 3\r\nConnection: close\r\n\r\nerr"
            } else {
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok"
            };
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    let client = OutboundHttpClient::new(
        &format!("http://{addr}"),
        OutboundAuth::Bearer("test-token".into()),
        OutboundRetryPolicy {
            timeout: Duration::from_secs(2),
            max_retries: 2,
            base_backoff: Duration::from_millis(10),
            cb_threshold: 3,
            cb_cooldown: Duration::from_secs(10),
        },
    )
    .unwrap();

    // 403 must NOT retry (hits increments by exactly 1).
    let r403 = client.request("GET", "/bad", None, &[]).await.unwrap();
    assert_eq!(r403.status, 403);
    assert_eq!(hits.load(Ordering::SeqCst), 1);

    // /flaky fails once (c=1 -> 503) then succeeds on retry (c=2 -> 200).
    let r200 = client.request("GET", "/flaky", None, &[]).await.unwrap();
    assert_eq!(r200.status, 200);
    assert_eq!(r200.body, b"ok");
    assert!(!client.is_circuit_open());

    // /always500 fails 3 times -> opens circuit breaker.
    let r500 = client
        .request("GET", "/always500", None, &[])
        .await
        .unwrap();
    assert_eq!(r500.status, 500);
    assert!(client.is_circuit_open());
    let blocked = client.request("GET", "/ok", None, &[]).await;
    assert!(blocked.is_err());
}
