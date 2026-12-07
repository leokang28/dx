#[path = "common/m1.rs"]
mod fixture;
use dx::{
    api::router,
    application::{daily_report::ReportRepository, m1_worker::*, theme_runs::*},
    domain::{member_rules::MemberRules, theme_result::ThemeRunRequest},
};
use sqlx::PgPool;
use std::{path::Path, process::Command};
use uuid::Uuid;
async fn export(dir: &Path, url: &str) -> std::process::Output {
    let dir = dir.to_owned();
    let url = url.to_owned();
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args(["25s", "bash", "scripts/member-report.sh"])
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
async fn member_report_real_http_export_repeat_and_incomplete_rejection(pool: PgPool) {
    let (store, sources, request) = fixture::fixture_with_news(
        &pool,
        Some("000001.SZ签订订单；000002.SZ签订订单；000003.SZ签订订单"),
    )
    .await;
    let job = store.create_report_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &sources, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let report = store.sealed_report(job.id).await.unwrap();
    let context = serde_json::json!({"as_of":report.as_of,"mode":report.mode,"input_manifest_id":report.input_manifest_id});
    let theme: ThemeRunRequest = serde_json::from_value(serde_json::json!({"intent_key":"synthetic-theme-export","report_id":report.id,"context":context})).unwrap();
    let projection = project_theme(&store, &theme).await.unwrap();
    let theme_id = projection
        .observations
        .iter()
        .find(|o| {
            projection
                .links
                .iter()
                .filter(|l| l.theme_id == o.theme_id)
                .count()
                >= 3
        })
        .unwrap()
        .theme_id
        .clone();
    let job = store.create_theme_job(&theme).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let mut input = serde_json::json!({"intent_key":"synthetic-member-export","evidence_run_id":job.id,"theme_id":theme_id,"freeze_report_id":report.id,"evaluation_report_id":report.id,"evaluation_context":context,"rules":MemberRules::baseline(),"numeric_environment":env!("DX_NUMERIC_ENV")});
    let dir = std::env::temp_dir().join(format!("dx-member-report-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("input.json"), serde_json::to_vec(&input).unwrap()).unwrap();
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
    let output = dir.join("output");
    let summary = std::fs::read_to_string(output.join("summary.md")).unwrap();
    for expected in [
        "独立事实资格 core：3",
        "后续窗口尚未成熟",
        "bootstrap",
        "正式相对强度仍可能为unknown",
        "不是上涨概率",
        "000001.SZ",
        "recorded_at",
    ] {
        assert!(summary.contains(expected), "missing {expected}: {summary}");
    }
    let files = [
        "summary.md",
        "result.json",
        "securities.jsonl",
        "pool.jsonl",
        "members.csv",
    ];
    let before = files.map(|f| std::fs::read(output.join(f)).unwrap());
    let second = export(&dir, &url).await;
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    for (f, bytes) in files.into_iter().zip(before.iter()) {
        assert_eq!(&std::fs::read(output.join(f)).unwrap(), bytes);
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM theme_member_run WHERE sealed")
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
    input["intent_key"] = "synthetic-other-intent".into();
    std::fs::write(dir.join("input.json"), serde_json::to_vec(&input).unwrap()).unwrap();
    let different = export(&dir, &url).await;
    assert!(!different.status.success());
    assert!(String::from_utf8_lossy(&different.stderr).contains("不同请求"));
    sender.send(true).unwrap();
    worker.await.unwrap();
    server.abort();
    let render = || {
        Command::new("jq")
            .args(["-r", "--slurpfile", "securities"])
            .arg(output.join("securities.jsonl"))
            .args(["--slurpfile", "pool"])
            .arg(output.join("pool.jsonl"))
            .args(["-f", "scripts/member-summary.jq"])
            .arg(output.join("result.json"))
            .output()
            .unwrap()
    };
    std::fs::write(output.join("pool.jsonl"), "").unwrap();
    assert!(!render().status.success());
    // Synthetic rendering cases: qualified observations are not automatically passed tests.
    std::fs::write(output.join("pool.jsonl"), &before[3]).unwrap();
    let mut rows = String::from_utf8(before[2].clone())
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    let mut metadata: serde_json::Value = serde_json::from_slice(&before[1]).unwrap();
    metadata["summary"]["counts"]["core"] = 1.into();
    metadata["summary"]["counts"]["responsive"] = 1.into();
    metadata["summary"]["counts"]["candidate"] = 1.into();
    metadata["summary"]["null"]["status"] = "complete".into();
    metadata["frozen_context"]["window"]["status"] = "ready".into();
    metadata["frozen_context"]["response_kind"] = "prior_validated".into();
    for (row, role) in rows.iter_mut().zip(["core", "responsive", "candidate"]) {
        row["member"]["membership"] = role.into();
        row["member"]["response"]["observation"]["status"] = "qualified".into();
        row["member"]["response"]["passed"] = (role == "responsive").into();
        row["member"]["strength"]["relative_change"] = "0.010000000001".into();
    }
    std::fs::write(
        output.join("securities.jsonl"),
        rows.iter()
            .map(|r| r.to_string())
            .collect::<Vec<_>>()
            .join("\n"),
    )
    .unwrap();
    std::fs::write(
        output.join("result.json"),
        serde_json::to_vec(&metadata).unwrap(),
    )
    .unwrap();
    let rendered = render();
    assert!(rendered.status.success());
    let text = String::from_utf8(rendered.stdout).unwrap();
    for expected in [
        "共同响应确认",
        "尚待确认",
        "未通过阈值",
        "0.010000000001",
        "响应参考来自较早时点",
    ] {
        assert!(text.contains(expected));
    }
    metadata["summary"]["null"]["status"] = "incomplete".into();
    std::fs::write(
        output.join("result.json"),
        serde_json::to_vec(&metadata).unwrap(),
    )
    .unwrap();
    assert!(
        String::from_utf8(render().stdout)
            .unwrap()
            .contains("统计对照未完成")
    );
    std::fs::write(output.join("result.json"), &before[1]).unwrap();
    let rows = String::from_utf8(before[2].clone()).unwrap();
    let first_row = rows.lines().next().unwrap();
    std::fs::write(output.join("securities.jsonl"), [first_row; 3].join("\n")).unwrap();
    assert!(!render().status.success());
    assert_eq!(
        store.sealed_report(report.id).await.unwrap().content_hash,
        report.content_hash
    );
    std::fs::remove_dir_all(dir).unwrap();
}
