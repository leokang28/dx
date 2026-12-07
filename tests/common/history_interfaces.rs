//! Synthetic sources, real PostgreSQL and the actual CLI/HTTP entry points.
use super::*;
use dx::application::{history_queries::*, history_runs::HistoryRepository};
use sqlx::ConnectOptions;
use std::{path::Path, process::Command};
use tower::ServiceExt;

async fn cli(pool: &PgPool, args: &[&str]) -> std::process::Output {
    let url = pool.connect_options().to_url_lossy().to_string();
    let args: Vec<_> = args.iter().map(|arg| arg.to_string()).collect();
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args(["120s", env!("CARGO_BIN_EXE_dx")])
            .args(args)
            .env("DATABASE_URL", url)
            .env_remove("DX_SOURCE_DATABASE_URL")
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}

fn successful(output: std::process::Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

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
            body.map(|body| serde_json::to_vec(&body).unwrap())
                .unwrap_or_default(),
        ))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), 160 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

fn write(path: &Path, value: &impl serde::Serialize) {
    std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

#[sqlx::test]
async fn history_interfaces_single_cli_drives_children_and_explicit_http_context(pool: PgPool) {
    let (store, _, request) = history_sources::fixture(&pool).await;
    let dir = std::env::temp_dir().join(format!("dx-history-interface-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("request.json");
    write(&file, &request);
    let file = file.to_str().unwrap();
    let rules = successful(
        Command::new(env!("CARGO_BIN_EXE_dx"))
            .arg("history-rules")
            .env_remove("DATABASE_URL")
            .env_remove("DX_SOURCE_DATABASE_URL")
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap(),
    );
    assert_eq!(rules["state_rules"]["version"], "m3-state-v2");
    assert_eq!(
        successful(cli(&pool, &["history-request", "--file", file]).await),
        serde_json::to_value(&request).unwrap()
    );
    let queued = successful(cli(&pool, &["history", "--file", file]).await);
    assert_eq!(queued["job"]["state"], "queued");
    assert!(queued["view"].is_null());
    let id: Uuid = serde_json::from_value(queued["job"]["id"].clone()).unwrap();
    let app = dx::api::router(store.clone());
    let status_uri = format!("/history/jobs/{id}");
    let (status, status_body) = http(&app, "GET", &status_uri, None).await;
    assert_eq!(status, 200);
    assert_eq!(status_body["completed_days"], 0);
    assert!(status_body["run_id"].is_null());
    let queued_http = http(
        &app,
        "POST",
        "/history/jobs",
        Some(serde_json::to_value(&request).unwrap()),
    )
    .await;
    assert_eq!(queued_http.0, 202);
    assert_eq!(queued_http.1["job_id"], id.to_string());
    let result = successful(cli(&pool, &["history", "--file", file, "--run"]).await);
    assert_eq!(result["job"]["state"], "succeeded");
    assert_eq!(result["progress"]["job"]["checkpoint"], 2);
    assert_eq!(result["progress"]["job"]["attempt_count"], 1);
    assert_eq!(result["view"]["partial"], false);
    assert!(result["error"].is_null());
    let repeated = successful(cli(&pool, &["history", "--file", file, "--run"]).await);
    assert_eq!(repeated, result);
    let view: HistoryView = serde_json::from_value(result["view"].clone()).unwrap();
    let view_request = HistoryViewRequest {
        parent_id: id,
        through_day: Some(1),
        as_of: request.sources[1].as_of,
    };
    let path = dir.join("view.json");
    write(&path, &view_request);
    assert_eq!(
        successful(cli(&pool, &["history-view", "--file", path.to_str().unwrap()]).await),
        result["view"]
    );
    let at = request.sources[1]
        .as_of
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let uri = format!("/history/runs/{id}?as_of={at}&through_day=1");
    assert_eq!(
        http(&app, "GET", &uri, None).await,
        (200, result["view"].clone())
    );
    for invalid in [
        format!("/history/runs/{id}"),
        format!("{uri}&unknown=true"),
        format!("/history/runs/{id}?as_of={at}&through_day=63"),
    ] {
        assert_eq!(http(&app, "GET", &invalid, None).await.0, 400);
    }
    let page = HistoryPageRequest {
        context: view.context.clone(),
        collection: HistoryCollection::Outcomes,
        day_index: Some(0),
        limit: 1,
        after: None,
    };
    let pages_uri = format!("/history/runs/{id}/pages");
    let page_body = http(
        &app,
        "POST",
        &pages_uri,
        Some(serde_json::to_value(&page).unwrap()),
    )
    .await;
    assert_eq!(page_body.0, 200, "{}", page_body.1);
    let parsed: HistoryPage = serde_json::from_value(page_body.1.clone()).unwrap();
    parsed.validate(&page).unwrap();
    let path = dir.join("page.json");
    write(&path, &page);
    assert_eq!(
        successful(cli(&pool, &["history-page", "--file", path.to_str().unwrap()]).await),
        page_body.1
    );
    let mut mixed = page.clone();
    mixed.context.parent_id = Uuid::new_v4();
    assert_eq!(
        http(
            &app,
            "POST",
            &pages_uri,
            Some(serde_json::to_value(&mixed).unwrap())
        )
        .await
        .0,
        409
    );
    let mut unknown = serde_json::to_value(&page).unwrap();
    unknown["unknown"] = true.into();
    assert_eq!(http(&app, "POST", &pages_uri, Some(unknown)).await.0, 400);
    let day_uri = format!("/history/runs/{id}/days/0");
    let detail = http(
        &app,
        "POST",
        &day_uri,
        Some(serde_json::to_value(&view.context).unwrap()),
    )
    .await;
    assert_eq!(detail.0, 200, "{}", detail.1);
    let context_path = dir.join("context.json");
    write(&context_path, &view.context);
    assert_eq!(
        successful(
            cli(
                &pool,
                &[
                    "history-day",
                    "--file",
                    context_path.to_str().unwrap(),
                    "--day",
                    "0"
                ]
            )
            .await
        ),
        detail.1
    );
    let complete = http(&app, "GET", &status_uri, None).await;
    assert_eq!(complete.1["completed_days"], 2);
    assert_eq!(complete.1["run_id"], id.to_string());
    std::fs::remove_dir_all(dir).unwrap();
}

#[sqlx::test]
async fn history_interfaces_cancel_preserves_external_sources_and_reports_partial(pool: PgPool) {
    let (store, state, request) = history_sources::fixture(&pool).await;
    let job = store.create_history_job(&request).await.unwrap();
    let app = dx::api::router(store.clone());
    let external = state.sources[0].episode_run_id;
    let original = store.m1_job(external).await.unwrap();
    assert_eq!(
        http(
            &app,
            "POST",
            &format!("/history/jobs/{external}/cancel"),
            None
        )
        .await
        .0,
        404
    );
    assert_eq!(store.m1_job(external).await.unwrap().state, original.state);
    let id = job.id.to_string();
    let cancelled = successful(cli(&pool, &["history-cancel", "--id", &id]).await);
    assert_eq!(cancelled["job"]["state"], "cancelled");
    assert_eq!(cancelled["job"]["checkpoint"], 0);
    assert_eq!(
        successful(cli(&pool, &["history-status", "--id", &id]).await),
        cancelled
    );
    let status = http(&app, "POST", &format!("/history/jobs/{id}/cancel"), None).await;
    assert_eq!(status.0, 200);
    assert_eq!(status.1["state"], "cancelled");
    assert!(status.1["run_id"].is_null());
    let dir = std::env::temp_dir().join(format!("dx-history-cancel-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("request.json");
    write(&path, &request);
    let stopped = cli(
        &pool,
        &["history", "--file", path.to_str().unwrap(), "--run"],
    )
    .await;
    assert!(!stopped.status.success());
    let output: serde_json::Value = serde_json::from_slice(&stopped.stdout).unwrap();
    assert_eq!(output["progress"]["job"]["state"], "cancelled");
    assert!(output["view"].is_null());
    assert_eq!(store.m1_job(external).await.unwrap().state, "succeeded");
    let mut bad = serde_json::to_value(&request).unwrap();
    bad["rules"]["version"] = "unknown".into();
    assert_eq!(http(&app, "POST", "/history/jobs", Some(bad)).await.0, 400);
    assert!(!cli(&pool, &["history", "--run"]).await.status.success());
    let large = axum::http::Request::builder()
        .method("POST")
        .uri("/history/jobs")
        .header("content-type", "application/json")
        .body(axum::body::Body::from(vec![b' '; 8 * 1024 * 1024 + 1]))
        .unwrap();
    assert_eq!(app.oneshot(large).await.unwrap().status(), 400);
    std::fs::remove_dir_all(dir).unwrap();
}
