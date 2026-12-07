use super::*;
use dx::application::state_queries::*;
use sqlx::ConnectOptions;
use std::{path::Path, process::Command};
use tower::ServiceExt;

async fn http(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> (u16, serde_json::Value) {
    let request = axum::http::Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(axum::body::Body::from(
            body.map(|v| serde_json::to_vec(&v).unwrap())
                .unwrap_or_default(),
        ))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), 128 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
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
async fn export(path: &Path, dir: &Path, url: &str) -> std::process::Output {
    let (path, dir, url) = (path.to_owned(), dir.to_owned(), url.to_owned());
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args(["30s", "bash", "scripts/state-report.sh"])
            .arg(path)
            .arg(dir)
            .env("DX_API_URL", url)
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}
async fn incomplete_state_page(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let corrupt = request.uri().path().ends_with("/snapshots");
    let response = next.run(request).await;
    if !corrupt || !response.status().is_success() {
        return response;
    }
    let bytes = axum::body::to_bytes(response.into_body(), 128 * 1024 * 1024)
        .await
        .unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    // Keep the count and state labels but remove the denominator evidence.
    value["items"][0]["frame"]
        .as_object_mut()
        .unwrap()
        .remove("diffusion");
    axum::Json(value).into_response()
}

#[sqlx::test]
async fn state_interfaces_cli_http_cursor_and_complete_tcp_export(pool: PgPool) {
    let (store, _, _, request) = state_fixture(&pool).await;
    let dir = std::env::temp_dir().join(format!("dx-states-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("input.json");
    std::fs::write(&path, serde_json::to_vec(&request).unwrap()).unwrap();
    let rules = Command::new(env!("CARGO_BIN_EXE_dx"))
        .arg("state-rules")
        .env_remove("DATABASE_URL")
        .current_dir(std::env::temp_dir())
        .output()
        .unwrap();
    assert!(rules.status.success());
    let rule_value: serde_json::Value = serde_json::from_slice(&rules.stdout).unwrap();
    assert_eq!(
        rule_value["rules"]["validation_status"],
        "unvalidated_research_parameters"
    );
    let checked = cli(&pool, &["state-request", path.to_str().unwrap()]);
    assert!(
        checked.status.success(),
        "{}",
        String::from_utf8_lossy(&checked.stderr)
    );
    let queued = cli(&pool, &["states", path.to_str().unwrap()]);
    assert!(
        queued.status.success(),
        "{}",
        String::from_utf8_lossy(&queued.stderr)
    );
    let queued: serde_json::Value = serde_json::from_slice(&queued.stdout).unwrap();
    let id: Uuid = queued["job"]["id"].as_str().unwrap().parse().unwrap();
    let as_of = request.sources[1].as_of;
    let at = as_of.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = dx::api::router(store.clone());
    let server_app = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, server_app).await.unwrap();
    });
    let (_sender, stop) = watch::channel(false);
    prepare_state(&store, id, stop).await.unwrap();
    for suffix in ["", "/snapshots"] {
        assert_eq!(
            http(
                &app,
                "GET",
                &format!("/states/runs/{id}{suffix}?as_of={at}"),
                None
            )
            .await
            .0,
            409
        );
    }
    let done = cli(&pool, &["states", path.to_str().unwrap(), "--run"]);
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let done: serde_json::Value = serde_json::from_slice(&done.stdout).unwrap();
    assert_eq!(done["job"]["state"], "succeeded");
    let repeated = cli(&pool, &["states", path.to_str().unwrap(), "--run"]);
    assert!(repeated.status.success());
    let repeated: serde_json::Value = serde_json::from_slice(&repeated.stdout).unwrap();
    assert_eq!(done["result"], repeated["result"]);
    let summary = cli(&pool, &["state-result", &id.to_string(), "--as-of", &at]);
    assert!(summary.status.success());
    assert!(
        !cli(&pool, &["state-result", &id.to_string()])
            .status
            .success()
    );
    let response = http(&app, "GET", &format!("/states/runs/{id}?as_of={at}"), None).await;
    assert_eq!(response.0, 200);
    assert_eq!(response.1, done["result"]);
    assert_eq!(http(&app, "GET", "/states/rules", None).await.1, rule_value);
    for suffix in [
        format!("/states/runs/{id}"),
        format!("/states/runs/{id}/snapshots?as_of={at}&limit=22"),
    ] {
        let response = http(&app, "GET", &suffix, None).await;
        assert_eq!(response.0, 400);
        assert!(response.1["error"]["code"].is_string());
    }
    let created = http(
        &app,
        "POST",
        "/states/jobs",
        Some(serde_json::to_value(&request).unwrap()),
    )
    .await;
    assert_eq!(created.0, 202);
    assert_eq!(created.1["job_id"], id.to_string());
    let mut invalid = request.clone();
    invalid.rules.version = "unknown".into();
    assert_eq!(
        http(
            &app,
            "POST",
            "/states/jobs",
            Some(serde_json::to_value(&invalid).unwrap())
        )
        .await
        .0,
        400
    );
    let source_id = request.sources[0].episode_run_id;
    assert_eq!(
        http(
            &app,
            "POST",
            &format!("/states/jobs/{source_id}/cancel"),
            None
        )
        .await
        .0,
        404
    );
    let mut q = StatePageRequest {
        run_id: id,
        as_of,
        limit: 1,
        after: None,
    };
    let first = store.state_page(&q).await.unwrap();
    assert_eq!(first.items.len(), 1);
    assert!(first.next_cursor.is_some());
    q.after = first.next_cursor;
    let second = store.state_page(&q).await.unwrap();
    assert_eq!(second.items.len(), 1);
    assert!(second.next_cursor.is_none());
    assert_eq!(
        second.items[0].previous_hash.as_deref(),
        Some(first.items[0].content_hash.as_str())
    );
    let qpath = dir.join("page.json");
    std::fs::write(&qpath, serde_json::to_vec(&q).unwrap()).unwrap();
    let cli_page = cli(&pool, &["state-page", qpath.to_str().unwrap()]);
    assert!(cli_page.status.success());
    let cli_page: serde_json::Value = serde_json::from_slice(&cli_page.stdout).unwrap();
    assert_eq!(cli_page, serde_json::to_value(&second).unwrap());
    let cursor = q.after.as_ref().unwrap();
    assert_eq!(
        http(
            &app,
            "GET",
            &format!("/states/runs/{id}/snapshots?as_of={at}&limit=2&after={cursor}"),
            None
        )
        .await
        .0,
        409
    );
    let mut cross = q.clone();
    cross.as_of -= chrono::Duration::days(1);
    assert!(store.state_page(&cross).await.is_err());
    let mut another = request.clone();
    another.intent_key = "state-other-cursor".into();
    let other = store.create_state_job(&another).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, other.id).await;
    cross = q.clone();
    cross.run_id = other.id;
    assert!(store.state_page(&cross).await.is_err());
    let mut cancelled = request.clone();
    cancelled.intent_key = "state-cancel".into();
    let cancelled = store.create_state_job(&cancelled).await.unwrap();
    let response = http(
        &app,
        "POST",
        &format!("/states/jobs/{}/cancel", cancelled.id),
        None,
    )
    .await;
    assert_eq!(response.0, 200);
    assert_eq!(response.1["state"], "cancelled");
    assert!(store.claim_m1(Some(cancelled.id)).await.unwrap().is_none());
    let out = dir.join("report");
    let exported = export(&path, &out, &url).await;
    assert!(
        exported.status.success(),
        "{}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let before = std::fs::read(out.join("summary.md")).unwrap();
    assert_eq!(
        std::fs::read_to_string(out.join("snapshots.jsonl"))
            .unwrap()
            .lines()
            .count(),
        2
    );
    assert!(String::from_utf8_lossy(&before).contains("exploratory"));
    assert!(export(&path, &out, &url).await.status.success());
    assert_eq!(std::fs::read(out.join("summary.md")).unwrap(), before);
    server.abort();
    let app =
        dx::api::router(store.clone()).layer(axum::middleware::from_fn(incomplete_state_page));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bad_url = format!("http://{}", listener.local_addr().unwrap());
    let bad_server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });
    assert!(
        !export(&path, &dir.join("corrupt"), &bad_url)
            .await
            .status
            .success()
    );
    assert!(!dir.join("corrupt/summary.md").exists());
    assert!(!export(&path, &out, &bad_url).await.status.success());
    assert_eq!(std::fs::read(out.join("summary.md")).unwrap(), before);
    bad_server.abort();
    std::fs::remove_dir_all(dir).unwrap();
}
