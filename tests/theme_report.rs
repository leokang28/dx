#[path = "common/m1.rs"]
mod fixture;
use dx::{
    api::router,
    application::{daily_report::ReportRepository, m1_worker::*, theme_runs::FrozenEvidenceOnly},
};
use sqlx::PgPool;
use std::{path::Path, process::Command};
use uuid::Uuid;
async fn export(dir: &Path, url: &str) -> std::process::Output {
    let dir = dir.to_owned();
    let url = url.to_owned();
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args(["25s", "bash", "scripts/link-report.sh"])
            .arg(dir)
            .env("DX_API_URL", url)
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}
#[sqlx::test]
async fn real_http_export_is_repeatable_and_preserves_source_trace(pool: PgPool) {
    let (store, sources, request) = fixture::fixture(&pool).await;
    let report_job = store.create_report_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(report_job.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &sources, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let report = store.sealed_report(report_job.id).await.unwrap();
    let dir = std::env::temp_dir().join(format!("dx-theme-report-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(
        dir.join("report.json"),
        serde_json::to_vec(&report).unwrap(),
    )
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = router(store.clone());
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let (sender, stop) = tokio::sync::watch::channel(false);
    let worker_store = store.clone();
    let worker = tokio::spawn(async move {
        run_m1_worker(&worker_store, &FrozenEvidenceOnly, stop, false, None)
            .await
            .unwrap();
    });
    let first = export(&dir, &url).await;
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let output = dir.join("theme-evidence");
    let summary = std::fs::read_to_string(output.join("summary.md")).unwrap();
    assert!(summary.contains("当前没有提供合格业务数据集"));
    assert!(summary.contains("明确证券代码"));
    assert!(summary.contains("000001.SZ"));
    assert!(summary.contains("没有股票关联"));
    assert_eq!(summary.matches("| 000001.SZ |").count(), 1);
    assert!(summary.contains("未关联示例"));
    let result = std::fs::read(output.join("result.json")).unwrap();
    let links = std::fs::read(output.join("links.jsonl")).unwrap();
    let observations = std::fs::read(output.join("observations.jsonl")).unwrap();
    let csv = std::fs::read(output.join("links.csv")).unwrap();
    let second = export(&dir, &url).await;
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    for (file, expected) in [
        ("summary.md", summary.as_bytes()),
        ("result.json", result.as_slice()),
        ("links.jsonl", links.as_slice()),
        ("observations.jsonl", observations.as_slice()),
        ("links.csv", csv.as_slice()),
    ] {
        assert_eq!(std::fs::read(output.join(file)).unwrap(), expected);
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM theme_evidence_run WHERE sealed")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    sender.send(true).unwrap();
    worker.await.unwrap();
    server.abort();
    // Refuse incomplete or duplicated local exports instead of publishing a summary.
    let render = || {
        Command::new("jq")
            .args(["-r", "--slurpfile", "observations"])
            .arg(output.join("observations.jsonl"))
            .args(["--slurpfile", "links"])
            .arg(output.join("links.jsonl"))
            .args(["-f", "scripts/theme-summary.jq"])
            .arg(output.join("result.json"))
            .output()
            .unwrap()
    };
    std::fs::write(output.join("observations.jsonl"), b"").unwrap();
    assert!(!render().status.success());
    std::fs::write(output.join("observations.jsonl"), &observations).unwrap();
    let rows = String::from_utf8(links).unwrap();
    let first_row = rows.lines().next().unwrap();
    let duplicated = rows
        .lines()
        .map(|_| first_row)
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(output.join("links.jsonl"), duplicated).unwrap();
    assert!(!render().status.success());
    assert_eq!(
        store.sealed_report(report.id).await.unwrap().content_hash,
        report.content_hash
    );
    std::fs::remove_dir_all(dir).unwrap();
}
