#[path = "common/explanations.rs"]
mod fixture;
use dx::{api::router, application::explanations::explain_security};
use sqlx::PgPool;
use std::{path::Path, process::Command};
async fn export(dir: &Path, url: &str) -> std::process::Output {
    let dir = dir.to_owned();
    let url = url.to_owned();
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args(["35s", "bash", "scripts/explanation-report.sh"])
            .arg(dir.join("input.json"))
            .arg(dir.join("output"))
            .env("DX_API_URL", url)
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}
#[sqlx::test]
async fn complete_readonly_report_repeats_and_rejects_request_or_response_mismatch(pool: PgPool) {
    let (store, mut r) = fixture::fixture(&pool, None).await;
    let result = explain_security(&store, &r).await.unwrap();
    let before = fixture::snapshot(&pool).await;
    let dir = std::env::temp_dir().join(format!("dx-explanation-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("input.json"), serde_json::to_vec(&r).unwrap()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = router(store.clone());
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let first = export(&dir, &url).await;
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let files = [
        "request.json",
        "result.json",
        "summary.md",
        "explanations.csv",
    ];
    let contents = files
        .iter()
        .map(|p| std::fs::read(dir.join("output").join(p)).unwrap())
        .collect::<Vec<_>>();
    let summary = String::from_utf8(contents[2].clone()).unwrap();
    for phrase in [
        "证据不足",
        "不是上涨概率",
        "明确提及",
        "收盘后",
        "因果仍未识别",
        "000001.SZ",
    ] {
        assert!(summary.contains(phrase), "{phrase}: {summary}");
    }
    assert!(export(&dir, &url).await.status.success());
    for (file, content) in files.iter().zip(contents) {
        assert_eq!(
            std::fs::read(dir.join("output").join(file)).unwrap(),
            content
        );
    }
    r.security_id = "000002.SZ".into();
    std::fs::write(dir.join("input.json"), serde_json::to_vec(&r).unwrap()).unwrap();
    let conflict = export(&dir, &url).await;
    assert!(!conflict.status.success());
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("已绑定不同请求"));
    assert_eq!(fixture::snapshot(&pool).await, before);
    server.abort();
    // An incomplete service response must never be presented as a successful empty report.
    let mut broken = serde_json::to_value(&result).unwrap();
    broken["explanations"] = serde_json::json!([]);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = axum::Router::new().route(
        "/explanations/query",
        axum::routing::post(move || async move { axum::Json(broken) }),
    );
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    std::fs::remove_dir_all(dir.join("output")).unwrap();
    std::fs::write(
        dir.join("input.json"),
        serde_json::to_vec(&result.request).unwrap(),
    )
    .unwrap();
    assert!(!export(&dir, &url).await.status.success());
    assert!(!dir.join("output/summary.md").exists());
    server.abort();
    std::fs::remove_dir_all(dir).unwrap();
}
