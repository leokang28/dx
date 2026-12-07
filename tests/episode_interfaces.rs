#[path = "common/m1.rs"]
mod m1;
use axum::{
    body::{Body, to_bytes},
    http::Request,
};
use dx::{
    api::router,
    application::{
        daily_report::ReportRepository, episode_queries::*, episode_runs::*, m1_worker::*,
        theme_runs::*,
    },
    domain::episode_request::EpisodeRunRequest,
    infrastructure::facts::PgStore,
};
use sqlx::{ConnectOptions, PgPool};
use std::{path::Path, process::Command};
use tower::ServiceExt;
use uuid::Uuid;

async fn fixture(pool: &PgPool) -> (PgStore, EpisodeRunRequest) {
    let (store, sources, r) = m1::fixture(pool).await;
    let job = store.create_report_job(&r).await.unwrap();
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
    let r=serde_json::from_value(serde_json::json!({"intent_key":"interface-evidence","report_id":report.id,"context":{"as_of":report.as_of,"mode":report.mode,"input_manifest_id":report.input_manifest_id}})).unwrap();
    let job = store.create_theme_job(&r).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let request=serde_json::from_value(serde_json::json!({"intent_key":"interface-episodes","evidence_run_id":job.id,"previous_run_id":null,"context":r.context})).unwrap();
    (store, request)
}
async fn http(app: axum::Router, request: Request<Body>) -> (u16, serde_json::Value) {
    let response = app.oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let body = to_bytes(response.into_body(), 10 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap())
}
fn cli(pool: &PgPool, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_dx"))
        .args(args)
        .env(
            "DATABASE_URL",
            pool.connect_options().to_url_lossy().as_str(),
        )
        .env_remove("DX_SOURCE_DATABASE_URL")
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap()
}
async fn export(request: &Path, dir: &Path, url: &str) -> std::process::Output {
    let (request, dir, url) = (request.to_owned(), dir.to_owned(), url.to_owned());
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args(["30s", "bash", "scripts/episode-report.sh"])
            .arg(request)
            .arg(dir)
            .env("DX_API_URL", url)
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}

async fn incomplete_page(
    request: Request<Body>,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let corrupt = request.uri().path().ends_with("/snapshots");
    let response = next.run(request).await;
    if !corrupt || !response.status().is_success() {
        return response;
    }
    let bytes = to_bytes(response.into_body(), 10 * 1024 * 1024)
        .await
        .unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    value["items"].as_array_mut().unwrap().pop();
    value["next_cursor"] = serde_json::Value::Null;
    axum::Json(value).into_response()
}

#[sqlx::test]
async fn cli_http_pages_and_tcp_export_keep_explicit_context(pool: PgPool) {
    let (store, r) = fixture(&pool).await;
    let dir = std::env::temp_dir().join(format!("dx-episodes-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("input.json");
    std::fs::write(&path, serde_json::to_vec(&r).unwrap()).unwrap();
    let queued = cli(&pool, &["episodes", path.to_str().unwrap()]);
    assert!(
        queued.status.success(),
        "{}",
        String::from_utf8_lossy(&queued.stderr)
    );
    let first: serde_json::Value = serde_json::from_slice(&queued.stdout).unwrap();
    let id: Uuid = first["job"]["id"].as_str().unwrap().parse().unwrap();
    let at = r
        .context
        .as_of
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    assert!(
        !cli(&pool, &["episode-result", &id.to_string(), "--as-of", &at])
            .status
            .success()
    );
    let run = cli(&pool, &["episodes", path.to_str().unwrap(), "--run"]);
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let done: serde_json::Value = serde_json::from_slice(&run.stdout).unwrap();
    assert_eq!(done["job"]["state"], "succeeded");
    let repeated = cli(&pool, &["episodes", path.to_str().unwrap(), "--run"]);
    assert!(repeated.status.success());
    let repeated: serde_json::Value = serde_json::from_slice(&repeated.stdout).unwrap();
    assert_eq!(done["result"], repeated["result"]);
    let result = cli(&pool, &["episode-result", &id.to_string(), "--as-of", &at]);
    assert!(result.status.success());
    let app = router(store.clone());
    let (status, value) = http(
        app.clone(),
        Request::builder()
            .uri(format!("/episodes/runs/{id}?as_of={at}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200);
    assert_eq!(value, done["result"]);
    for uri in [
        format!("/episodes/runs/{id}"),
        format!("/episodes/runs/{id}/snapshots?as_of={at}&limit=129"),
    ] {
        let (status, error) = http(
            app.clone(),
            Request::builder().uri(uri).body(Body::empty()).unwrap(),
        )
        .await;
        assert_eq!(status, 400);
        assert!(error["error"]["code"].is_string());
    }
    let mut query = EpisodePageRequest {
        run_id: id,
        as_of: r.context.as_of,
        collection: EpisodeCollection::Snapshots,
        limit: 2,
        after: None,
    };
    let mut ids = std::collections::BTreeSet::new();
    let mut first_cursor = None;
    loop {
        let page = store.episode_page(&query).await.unwrap();
        for item in page.items {
            let EpisodeItem::Snapshot(s) = item else {
                panic!("snapshot");
            };
            assert!(ids.insert(s.snapshot_id));
        }
        if first_cursor.is_none() {
            first_cursor = page.next_cursor.clone();
        }
        query.after = page.next_cursor;
        if query.after.is_none() {
            break;
        }
    }
    assert_eq!(ids.len(), 5);
    let mut independent = r.clone();
    independent.intent_key = "other-root".into();
    let other = store.create_episode_job(&independent).await.unwrap();
    let lease = store.claim_m1(Some(other.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    query.run_id = other.id;
    query.after = first_cursor;
    assert_eq!(
        store.episode_page(&query).await.unwrap_err().code(),
        "context_conflict"
    );
    query.after = None;
    query.collection = EpisodeCollection::Timeline;
    query.limit = 128;
    assert_eq!(store.episode_page(&query).await.unwrap().items.len(), 5);
    query.as_of -= chrono::Duration::seconds(1);
    assert!(store.episode_page(&query).await.unwrap().items.is_empty());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    let output = dir.join("export");
    let exported = export(&path, &output, &url).await;
    assert!(
        exported.status.success(),
        "{}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let summary = std::fs::read_to_string(output.join("summary.md")).unwrap();
    assert!(summary.contains("exploratory"));
    assert!(summary.contains("无映射"));
    let snapshots = std::fs::read(output.join("snapshots.jsonl")).unwrap();
    let again = export(&path, &output, &url).await;
    assert!(
        again.status.success(),
        "{}",
        String::from_utf8_lossy(&again.stderr)
    );
    assert_eq!(
        std::fs::read(output.join("summary.md")).unwrap(),
        summary.as_bytes()
    );
    assert_eq!(
        std::fs::read(output.join("snapshots.jsonl")).unwrap(),
        snapshots
    );
    let faulty = router(store.clone()).layer(axum::middleware::from_fn(incomplete_page));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let faulty_url = format!("http://{}", listener.local_addr().unwrap());
    let faulty_server = tokio::spawn(async move {
        axum::serve(listener, faulty).await.unwrap();
    });
    let incomplete = dir.join("incomplete");
    assert!(
        !export(&path, &incomplete, &faulty_url)
            .await
            .status
            .success()
    );
    assert!(!incomplete.join("summary.md").exists());
    assert!(!export(&path, &output, &faulty_url).await.status.success());
    assert_eq!(
        std::fs::read(output.join("summary.md")).unwrap(),
        summary.as_bytes()
    );
    faulty_server.abort();
    // Rendering incomplete or duplicated exports must fail before publishing a new summary.
    let render = || {
        Command::new("jq")
            .args(["-r", "--slurpfile", "snapshots"])
            .arg(output.join("snapshots.jsonl"))
            .args(["--slurpfile", "relations"])
            .arg(output.join("relations.jsonl"))
            .args(["--slurpfile", "absences"])
            .arg(output.join("absences.jsonl"))
            .args(["-f", "scripts/episode-summary.jq"])
            .arg(output.join("result.json"))
            .output()
            .unwrap()
    };
    std::fs::write(output.join("snapshots.jsonl"), b"").unwrap();
    assert!(!render().status.success());
    let rows = String::from_utf8(snapshots).unwrap();
    let duplicate = rows
        .lines()
        .map(|_| rows.lines().next().unwrap())
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(output.join("snapshots.jsonl"), duplicate).unwrap();
    assert!(!render().status.success());
    server.abort();
    std::fs::remove_dir_all(dir).unwrap();
}
