use super::*;
use crate::infrastructure::deploy_config::{CapabilityBinding, CapabilityMode};
use chrono::{DateTime, Utc};
use std::{sync::Arc, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn wire_v1_similar_news_enforces_client_side_pit_cutoff() {
    use axum::{Json, Router, routing::post};
    let app = Router::new().route(
        "/v1/search/similar-news",
        post(|| async {
            Json(serde_json::json!({
                "items": [
                    {
                        "public_id": "past-1",
                        "published_at": "2026-12-01T08:00:00Z",
                        "title": "过往政策",
                        "snippet": "合法历史新闻",
                        "similarity_score": 0.88
                    },
                    {
                        "public_id": "future-leak",
                        "published_at": "2026-12-20T09:00:00Z",
                        "title": "未来新闻",
                        "snippet": "必须被客户端PIT过滤",
                        "similarity_score": 0.99
                    }
                ]
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let binding = CapabilityBinding {
        mode: CapabilityMode::External,
        provider: crate::infrastructure::ports::CapabilityProvider::WireV1,
        url: Some(format!("http://{addr}")),
        ..CapabilityBinding::default()
    };
    let gw = KnowledgeGateway::from_binding(&binding).unwrap();
    let cutoff = DateTime::parse_from_rfc3339("2026-12-10T00:00:00Z")
        .unwrap()
        .with_timezone(&Utc);
    let hits = gw
        .search_similar_news("算力政策", cutoff, 5, None)
        .await
        .unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].public_id, "past-1");
    server.abort();
}

#[tokio::test]
async fn extract_structured_roundtrips_against_local_http_contract() {
    use axum::{Json, Router, routing::post};
    let app = Router::new().route(
        "/v2/extract",
        post(|Json(body): Json<serde_json::Value>| async move {
            assert_eq!(body["task_id"], "dx-news-signal-l2-v1");
            assert!(body["output_schema"]["properties"]["authority_tier"].is_object());
            Json(serde_json::json!({
                "task_id": "dx-news-signal-l2-v1",
                "data": {
                    "authority_tier": "T1",
                    "horizon": "structural",
                    "novelty": "first_or_upgrade",
                    "notice_flag": "none",
                    "reason": "中央经济工作会议定调"
                },
                "schema_valid": true,
                "model": "deepseek-flash",
                "prompt_version": "structured-extract-v1",
                "repaired": false,
                "elapsed_ms": 12,
                "attempts": []
            }))
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

    let gw = KnowledgeGateway::from_url(&format!("http://{addr}")).unwrap();
    let schema = crate::domain::news_scoring::l2_extract_output_schema();
    let res = gw
        .extract_structured(
            "dx-news-signal-l2-v1",
            "中央经济工作会议：扩大内需",
            &[],
            "rubric",
            &schema,
            256,
        )
        .await
        .unwrap();
    assert!(res.schema_valid);
    assert_eq!(res.model, "deepseek-flash");
    assert_eq!(res.data["authority_tier"], "T1");
    server.abort();
}

#[tokio::test]
async fn http_pool_reuses_keep_alive_connection_and_recovers_from_stale_close() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let accepts = Arc::new(AtomicUsize::new(0));
    let accepts_srv = accepts.clone();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let conn_num = accepts_srv.fetch_add(1, Ordering::SeqCst) + 1;
            tokio::spawn(async move {
                let mut req_on_conn = 0usize;
                let mut buf = [0u8; 2048];
                while let Ok(n) = sock.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    req_on_conn += 1;
                    let body = format!("{{\"lastSeq\":{}}}", conn_num * 10 + req_on_conn);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    if sock.write_all(resp.as_bytes()).await.is_err() {
                        break;
                    }
                    // Close after 2 requests on conn #1 to exercise stale-socket auto-retry.
                    if conn_num == 1 && req_on_conn >= 2 {
                        break;
                    }
                }
            });
        }
    });

    let client = NewsFeedClient::from_url(&format!("http://{addr}")).unwrap();
    let s1 = client.get_cursor("c1").await.unwrap();
    let s2 = client.get_cursor("c1").await.unwrap();
    assert_eq!(s1, 11);
    assert_eq!(s2, 12);
    assert_eq!(
        accepts.load(Ordering::SeqCst),
        1,
        "two sequential calls should reuse a single keep-alive TCP connection"
    );

    // Give server a moment to close conn #1 after its 2nd response, then verify seamless retry.
    tokio::time::sleep(Duration::from_millis(30)).await;
    let s3 = client.get_cursor("c1").await.unwrap();
    assert_eq!(s3, 21);
    assert_eq!(accepts.load(Ordering::SeqCst), 2);
    server.abort();
}
