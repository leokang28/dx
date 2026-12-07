#[path = "common/roles.rs"]
mod fixture;
use dx::{api::router, application::roles::query_roles};
use sqlx::PgPool;
use std::{path::Path, process::Command};
async fn export(dir: &Path, url: &str) -> std::process::Output {
    let dir = dir.to_owned();
    let url = url.to_owned();
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args(["35s", "bash", "scripts/role-report.sh"])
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
async fn report_preserves_six_roles_unknowns_and_exact_values_repeats_and_rejects_conflicts(
    pool: PgPool,
) {
    let (store, mut r) = fixture::fixture(&pool).await;
    let result = query_roles(&store, &r).await.unwrap();
    let before = fixture::base::snapshot(&pool).await;
    let dir = std::env::temp_dir().join(format!("dx-role-report-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("input.json"), serde_json::to_vec(&r).unwrap()).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = router(store);
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let first = export(&dir, &url).await;
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let files = ["request.json", "result.json", "summary.md", "roles.csv"];
    let contents = files
        .iter()
        .map(|p| std::fs::read(dir.join("output").join(p)).unwrap())
        .collect::<Vec<_>>();
    let summary = String::from_utf8(contents[2].clone()).unwrap();
    for phrase in [
        "首次异常",
        "历史领先",
        "弹性",
        "流动性",
        "趋势",
        "韧性",
        "证据不足",
        "并列",
        "bootstrap",
        "盘口深度",
        "因果仍未识别",
        "000001.SZ",
    ] {
        assert!(summary.contains(phrase), "{phrase}: {summary}");
    }
    assert_eq!(
        String::from_utf8(contents[3].clone())
            .unwrap()
            .lines()
            .count(),
        19
    );
    assert!(export(&dir, &url).await.status.success());
    for (file, content) in files.iter().zip(&contents) {
        assert_eq!(
            &std::fs::read(dir.join("output").join(file)).unwrap(),
            content
        );
    }
    r.member_run_id = uuid::Uuid::new_v4();
    std::fs::write(dir.join("input.json"), serde_json::to_vec(&r).unwrap()).unwrap();
    let conflict = export(&dir, &url).await;
    assert!(!conflict.status.success());
    assert!(String::from_utf8_lossy(&conflict.stderr).contains("已绑定不同请求"));
    assert_eq!(fixture::base::snapshot(&pool).await, before);
    server.abort();
    // A truncated success response must not overwrite any accepted output.
    let mut broken = serde_json::to_value(&result).unwrap();
    broken["members"][0]["evidence"]
        .as_array_mut()
        .unwrap()
        .pop();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = axum::Router::new().route(
        "/roles/query",
        axum::routing::post(move || async move { axum::Json(broken) }),
    );
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    std::fs::write(
        dir.join("input.json"),
        serde_json::to_vec(&result.request).unwrap(),
    )
    .unwrap();
    assert!(!export(&dir, &url).await.status.success());
    for (file, content) in files.iter().zip(contents) {
        assert_eq!(
            std::fs::read(dir.join("output").join(file)).unwrap(),
            content
        );
    }
    server.abort();
    std::fs::remove_dir_all(dir).unwrap();
}
