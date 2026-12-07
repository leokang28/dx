//! Real HTTP, CLI and TCP export contracts over synthetic sealed PostgreSQL sources.
use super::{outcome_sources::fixture, *};
use chrono::Duration;
use dx::{
    application::{
        error::AppError,
        outcome_queries::{OutcomePageRequest, OutcomeQueryRepository},
        outcome_runs::{OutcomeRepository, prepare_outcome},
    },
    domain::{
        outcome_access::OutcomeTarget, outcome_measure::OutcomeStatus,
        outcome_request::OutcomePreviousRequest, outcome_version::OutcomeRevisionKind,
    },
};
use sqlx::ConnectOptions;
use std::{collections::BTreeMap, path::Path, process::Command};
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
            body.map(|value| serde_json::to_vec(&value).unwrap())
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

fn successful(output: std::process::Output) -> serde_json::Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

async fn export(path: &Path, dir: &Path, url: &str) -> std::process::Output {
    let (path, dir, url) = (path.to_owned(), dir.to_owned(), url.to_owned());
    tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args(["30s", "bash", "scripts/outcome-report.sh"])
            .arg(path)
            .arg(dir)
            .env("DX_API_URL", url)
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}

fn artifacts(path: &Path) -> BTreeMap<&'static str, Vec<u8>> {
    [
        "request.json",
        "created.json",
        "status.json",
        "result.json",
        "detail.json",
        "windows.jsonl",
        "query.json",
        "summary.md",
    ]
    .into_iter()
    .map(|name| (name, std::fs::read(path.join(name)).unwrap()))
    .collect()
}

#[derive(Clone, Copy)]
enum Corruption {
    MissingWindow,
    MissingEligibility,
}
async fn corrupt_windows(
    axum::extract::State(kind): axum::extract::State<Corruption>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let corrupt = request.uri().path().ends_with("/windows");
    let response = next.run(request).await;
    if !corrupt || !response.status().is_success() {
        return response;
    }
    let bytes = axum::body::to_bytes(response.into_body(), 128 * 1024 * 1024)
        .await
        .unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    match kind {
        Corruption::MissingWindow => {
            value["items"].as_array_mut().unwrap().pop();
        }
        Corruption::MissingEligibility => {
            value["items"][0]["eligibility"]
                .as_object_mut()
                .unwrap()
                .remove("analysis_price_return");
        }
    }
    axum::Json(value).into_response()
}

fn conflict(error: AppError, field: &str) {
    match error {
        AppError::Domain(error) => {
            assert_eq!(error.code, "context_conflict");
            assert_eq!(error.field, field);
        }
        other => panic!("expected context_conflict/{field}, got {other:?}"),
    }
}

#[sqlx::test]
async fn outcome_interfaces_cli_and_http_reject_mismatched_version_metadata(pool: PgPool) {
    let (store, _, request) = fixture(&pool).await;
    let job = store.create_outcome_job(&request).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, job.id).await;
    let later = request.evaluation_as_of + Duration::seconds(1);
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql("ALTER TABLE theme_outcome_run DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_outcome_run SET evaluation_as_of=$2,visible_from=$2 WHERE id=$1")
        .bind(job.id)
        .bind(later)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE theme_outcome_run ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let at = later.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let app = dx::api::router(store);
    assert_eq!(
        http(
            &app,
            "GET",
            &format!("/outcomes/runs/{}/detail?as_of={at}", job.id),
            None
        )
        .await
        .0,
        409
    );
    let output = cli(
        &pool,
        &["outcome-result", &job.id.to_string(), "--as-of", &at],
    );
    assert!(
        !output.status.success(),
        "CLI accepted metadata that differs from the sealed result"
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("outcome_detail"));
}

#[sqlx::test]
async fn outcome_interfaces_cli_http_cursors_and_atomic_complete_tcp_export(pool: PgPool) {
    let (store, _, request) = fixture(&pool).await;
    let dir = std::env::temp_dir().join(format!("dx-outcomes-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("input.json");
    std::fs::write(&path, serde_json::to_vec(&request).unwrap()).unwrap();
    let rules = successful(
        Command::new(env!("CARGO_BIN_EXE_dx"))
            .arg("outcome-rules")
            .env_remove("DATABASE_URL")
            .env_remove("DX_SOURCE_DATABASE_URL")
            .current_dir(std::env::temp_dir())
            .output()
            .unwrap(),
    );
    assert_eq!(rules["rules"]["version"], "m3-outcome-v1");
    assert_eq!(
        rules["rules"]["validation_status"],
        "unvalidated_research_parameters"
    );
    let checked = successful(cli(&pool, &["outcome-request", path.to_str().unwrap()]));
    assert_eq!(checked, serde_json::to_value(&request).unwrap());
    let queued = successful(cli(&pool, &["outcomes", path.to_str().unwrap()]));
    assert_eq!(queued["job"]["state"], "queued");
    assert!(queued["result"].is_null());
    let id: Uuid = queued["job"]["id"].as_str().unwrap().parse().unwrap();
    let id_text = id.to_string();
    let at = request
        .evaluation_as_of
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let app = dx::api::router(store.clone());
    assert_eq!(
        http(&app, "GET", "/outcomes/rules", None).await,
        (200, rules)
    );
    let queued_status = http(&app, "GET", &format!("/outcomes/jobs/{id}"), None).await;
    assert_eq!(queued_status.0, 200);
    assert_eq!(queued_status.1["state"], "queued");
    assert!(queued_status.1["evaluation_as_of"].is_null());
    for suffix in ["", "/detail", "/windows"] {
        assert_eq!(
            http(
                &app,
                "GET",
                &format!("/outcomes/runs/{id}{suffix}?as_of={at}"),
                None
            )
            .await
            .0,
            404
        );
    }
    // A separate queued attempt may be cancelled without cancelling this intent.
    let mut cancelled_request = request.clone();
    cancelled_request.intent_key = "outcome-interface-cancel".into();
    let cancelled = http(
        &app,
        "POST",
        "/outcomes/jobs",
        Some(serde_json::to_value(&cancelled_request).unwrap()),
    )
    .await;
    assert_eq!(cancelled.0, 202);
    let cancelled_id = cancelled.1["job_id"].as_str().unwrap();
    let cancelled = http(
        &app,
        "POST",
        &format!("/outcomes/jobs/{cancelled_id}/cancel"),
        None,
    )
    .await;
    assert_eq!(cancelled.0, 200);
    assert_eq!(cancelled.1["state"], "cancelled");
    assert!(cancelled.1["evaluation_as_of"].is_null());
    let (_sender, stop) = watch::channel(false);
    prepare_outcome(&store, id, stop).await.unwrap();
    for suffix in ["", "/detail", "/windows"] {
        let response = http(
            &app,
            "GET",
            &format!("/outcomes/runs/{id}{suffix}?as_of={at}"),
            None,
        )
        .await;
        assert_eq!(response.0, 409);
        assert_eq!(response.1["error"]["code"], "not_ready");
    }
    let done = successful(cli(&pool, &["outcomes", path.to_str().unwrap(), "--run"]));
    assert_eq!(done["job"]["state"], "succeeded");
    let repeat = successful(cli(&pool, &["outcomes", path.to_str().unwrap(), "--run"]));
    assert_eq!(done["result"], repeat["result"]);
    assert_eq!(done["job"]["id"], repeat["job"]["id"]);
    let summary = successful(cli(&pool, &["outcome-result", &id_text, "--as-of", &at]));
    assert!(!cli(&pool, &["outcome-result", &id_text]).status.success());
    let metadata = http(
        &app,
        "GET",
        &format!("/outcomes/runs/{id}?as_of={at}"),
        None,
    )
    .await;
    assert_eq!(metadata.0, 200);
    assert_eq!(metadata.1, done["result"]);
    let detail = http(
        &app,
        "GET",
        &format!("/outcomes/runs/{id}/detail?as_of={at}"),
        None,
    )
    .await;
    assert_eq!(detail.0, 200);
    assert_eq!(detail.1, summary);
    let status = http(&app, "GET", &format!("/outcomes/jobs/{id}"), None).await;
    assert_eq!(
        status.1["evaluation_as_of"],
        serde_json::json!(request.evaluation_as_of)
    );
    let created = http(
        &app,
        "POST",
        "/outcomes/jobs",
        Some(serde_json::to_value(&request).unwrap()),
    )
    .await;
    assert_eq!(created.0, 202);
    assert_eq!(created.1["job_id"], id_text);
    assert_eq!(created.1["evaluation_as_of"], status.1["evaluation_as_of"]);

    for suffix in ["", "/detail", "/windows"] {
        for query in [
            String::new(),
            "?as_of=invalid".into(),
            format!("?as_of={at}&unknown=1"),
        ] {
            assert_eq!(
                http(
                    &app,
                    "GET",
                    &format!("/outcomes/runs/{id}{suffix}{query}"),
                    None
                )
                .await
                .0,
                400
            );
        }
        let early = (request.evaluation_as_of - Duration::seconds(1))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let response = http(
            &app,
            "GET",
            &format!("/outcomes/runs/{id}{suffix}?as_of={early}"),
            None,
        )
        .await;
        assert_eq!(response.0, 409);
        assert_eq!(response.1["error"]["code"], "version_not_visible");
    }
    for limit in [0, 5] {
        let response = http(
            &app,
            "GET",
            &format!("/outcomes/runs/{id}/windows?as_of={at}&limit={limit}"),
            None,
        )
        .await;
        assert_eq!(response.0, 400);
        assert_eq!(response.1["error"]["field"], "outcome_page");
    }
    let mut invalid = request.clone();
    invalid.rules.version = "unknown".into();
    let invalid_path = dir.join("invalid.json");
    std::fs::write(&invalid_path, serde_json::to_vec(&invalid).unwrap()).unwrap();
    assert!(
        !cli(&pool, &["outcome-request", invalid_path.to_str().unwrap()])
            .status
            .success()
    );
    let response = http(
        &app,
        "POST",
        "/outcomes/jobs",
        Some(serde_json::to_value(&invalid).unwrap()),
    )
    .await;
    assert_eq!(response.0, 400);
    assert_eq!(response.1["error"]["code"], "version_mismatch");
    let mut injected = serde_json::to_value(&request).unwrap();
    injected["known_at"] = serde_json::json!(at);
    assert_eq!(
        http(&app, "POST", "/outcomes/jobs", Some(injected)).await.0,
        400
    );
    for (method, suffix) in [("GET", ""), ("POST", "/cancel")] {
        assert_eq!(
            http(
                &app,
                method,
                &format!("/outcomes/jobs/{}{suffix}", request.episode_run_id),
                None
            )
            .await
            .0,
            404
        );
    }

    let mut page_request = OutcomePageRequest {
        run_id: id,
        as_of: request.evaluation_as_of,
        limit: 2,
        after: None,
    };
    let first = store.outcome_page(&page_request).await.unwrap();
    assert_eq!(first.items.len(), 2);
    assert!(first.next_cursor.is_some());
    let first_http = http(
        &app,
        "GET",
        &format!("/outcomes/runs/{id}/windows?as_of={at}&limit=2"),
        None,
    )
    .await;
    assert_eq!(first_http.0, 200);
    assert_eq!(first_http.1, serde_json::to_value(&first).unwrap());
    page_request.after = first.next_cursor.clone();
    let second = store.outcome_page(&page_request).await.unwrap();
    assert_eq!(second.items.len(), 2);
    assert!(second.next_cursor.is_none());
    assert_eq!(
        first
            .items
            .iter()
            .chain(&second.items)
            .map(|item| item.window.clock.horizon)
            .collect::<Vec<_>>(),
        [1, 3, 5, 10]
    );
    for item in first.items.iter().chain(&second.items) {
        assert_eq!(item.eligibility.len(), OutcomeTarget::ALL.len());
        assert!(
            item.eligibility
                .values()
                .all(|eligibility| !eligibility.research_eligible)
        );
    }
    assert!(first.items[0].eligibility[&OutcomeTarget::AnalysisPriceReturn].temporal_eligible);
    assert!(!first.items[1].eligibility[&OutcomeTarget::AnalysisPriceReturn].temporal_eligible);
    let page_path = dir.join("page.json");
    std::fs::write(&page_path, serde_json::to_vec(&page_request).unwrap()).unwrap();
    assert_eq!(
        successful(cli(&pool, &["outcome-page", page_path.to_str().unwrap()])),
        serde_json::to_value(&second).unwrap()
    );
    let default_page = http(
        &app,
        "GET",
        &format!("/outcomes/runs/{id}/windows?as_of={at}"),
        None,
    )
    .await;
    assert_eq!(default_page.0, 200);
    assert_eq!(default_page.1["items"].as_array().unwrap().len(), 4);
    let cursor = page_request.after.as_ref().unwrap();
    let mut cross = page_request.clone();
    cross.limit = 1;
    conflict(
        store.outcome_page(&cross).await.unwrap_err(),
        "outcome_cursor_context",
    );
    cross = page_request.clone();
    cross.as_of += Duration::hours(1);
    conflict(
        store.outcome_page(&cross).await.unwrap_err(),
        "outcome_cursor_context",
    );
    assert_eq!(
        http(
            &app,
            "GET",
            &format!("/outcomes/runs/{id}/windows?as_of={at}&limit=1&after={cursor}"),
            None
        )
        .await
        .0,
        409
    );
    let root = store.episode_step(request.episode_run_id).await.unwrap();
    let mut other = request.clone();
    other.intent_key = "outcome-other-cursor-plan".into();
    other.episode_id = root
        .snapshots
        .iter()
        .find(|snapshot| snapshot.observation.members.is_empty())
        .unwrap()
        .episode_id
        .clone();
    let other = store.create_outcome_job(&other).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, other.id).await;
    cross = page_request.clone();
    cross.run_id = other.id;
    conflict(
        store.outcome_page(&cross).await.unwrap_err(),
        "outcome_cursor_context",
    );
    let later = (request.evaluation_as_of + Duration::days(30))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let later = http(
        &app,
        "GET",
        &format!("/outcomes/runs/{id}/windows?as_of={later}"),
        None,
    )
    .await;
    assert_eq!(later.0, 200);
    assert_eq!(
        later.1["evaluation_as_of"],
        serde_json::json!(request.evaluation_as_of)
    );
    assert_eq!(
        later.1["items"][1]["window"]["analysis_price"]["endpoint_return"]["status"],
        "pending"
    );
    assert!(later.1["items"][1]["window"]["analysis_price"]["endpoint_return"]["value"].is_null());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let server_app = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, server_app).await.unwrap();
    });
    let out = dir.join("report");
    let exported = export(&path, &out, &url).await;
    assert!(
        exported.status.success(),
        "{}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let before = artifacts(&out);
    assert!(String::from_utf8_lossy(&before["summary.md"]).contains("exploratory"));
    let exported_windows = String::from_utf8(before["windows.jsonl"].clone())
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        exported_windows
            .iter()
            .map(|item| item["window"]["clock"]["horizon"].as_u64().unwrap())
            .collect::<Vec<_>>(),
        [1, 3, 5, 10]
    );
    let exported = export(&path, &out, &url).await;
    assert!(
        exported.status.success(),
        "{}",
        String::from_utf8_lossy(&exported.stderr)
    );
    assert_eq!(artifacts(&out), before);

    // A correction's client cutoff remains historical; the successful job must
    // tell export which later, server-frozen evaluation clock to read explicitly.
    let mut corrected = request.clone();
    corrected.intent_key = "outcome-interface-correction".into();
    corrected.previous = Some(OutcomePreviousRequest {
        run_id: id,
        kind: OutcomeRevisionKind::Correction,
    });
    corrected.evaluation_as_of += Duration::hours(1);
    corrected.revision_reason = "synthetic correction interface clock".into();
    let corrected_job = store.create_outcome_job(&corrected).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, corrected_job.id).await;
    let actual = store
        .outcome_run(corrected_job.id)
        .await
        .unwrap()
        .evaluation_as_of;
    assert!(actual > corrected.evaluation_as_of);
    let corrected_status = http(
        &app,
        "GET",
        &format!("/outcomes/jobs/{}", corrected_job.id),
        None,
    )
    .await;
    assert_eq!(corrected_status.0, 200);
    assert_eq!(
        corrected_status.1["evaluation_as_of"],
        serde_json::json!(actual)
    );
    let corrected_created = http(
        &app,
        "POST",
        "/outcomes/jobs",
        Some(serde_json::to_value(&corrected).unwrap()),
    )
    .await;
    assert_eq!(corrected_created.0, 202);
    assert_eq!(
        corrected_created.1["evaluation_as_of"],
        serde_json::json!(actual)
    );
    let terminal_cancel = http(
        &app,
        "POST",
        &format!("/outcomes/jobs/{}/cancel", corrected_job.id),
        None,
    )
    .await;
    assert_eq!(terminal_cancel.1["state"], "succeeded");
    assert_eq!(
        terminal_cancel.1["evaluation_as_of"],
        serde_json::json!(actual)
    );
    let corrected_path = dir.join("correction.json");
    std::fs::write(&corrected_path, serde_json::to_vec(&corrected).unwrap()).unwrap();
    let corrected_out = dir.join("correction-report");
    let exported = export(&corrected_path, &corrected_out, &url).await;
    assert!(
        exported.status.success(),
        "{}",
        String::from_utf8_lossy(&exported.stderr)
    );
    let corrected_artifacts = artifacts(&corrected_out);
    let query: serde_json::Value =
        serde_json::from_slice(&corrected_artifacts["query.json"]).unwrap();
    let metadata: serde_json::Value =
        serde_json::from_slice(&corrected_artifacts["result.json"]).unwrap();
    // The export canonicalizes fractional trailing zeros; compare the exact
    // instant rather than Chrono's three/six-digit JSON spelling.
    let query_as_of: chrono::DateTime<chrono::Utc> =
        serde_json::from_value(query["as_of"].clone()).unwrap();
    assert_eq!(query_as_of, actual);
    assert_eq!(
        metadata["source_as_of"],
        serde_json::json!(corrected.evaluation_as_of)
    );
    let exported = export(&corrected_path, &corrected_out, &url).await;
    assert!(
        exported.status.success(),
        "{}",
        String::from_utf8_lossy(&exported.stderr)
    );
    assert_eq!(artifacts(&corrected_out), corrected_artifacts);
    server.abort();

    for (name, corruption) in [
        ("missing-window", Corruption::MissingWindow),
        ("missing-eligibility", Corruption::MissingEligibility),
    ] {
        let app = dx::api::router(store.clone()).layer(axum::middleware::from_fn_with_state(
            corruption,
            corrupt_windows,
        ));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let bad_url = format!("http://{}", listener.local_addr().unwrap());
        let bad_server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let fresh = dir.join(name);
        assert!(!export(&path, &fresh, &bad_url).await.status.success());
        assert!(!fresh.join("summary.md").exists());
        assert!(!export(&path, &out, &bad_url).await.status.success());
        assert_eq!(
            artifacts(&out),
            before,
            "failed {name} must not replace a successful export"
        );
        bad_server.abort();
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[sqlx::test]
async fn outcome_interfaces_reject_missing_ordinal_and_corrupt_window_hash(pool: PgPool) {
    let (store, _, request) = fixture(&pool).await;
    let job = store.create_outcome_job(&request).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, job.id).await;
    let query = OutcomePageRequest {
        run_id: job.id,
        as_of: request.evaluation_as_of,
        limit: 1,
        after: None,
    };
    let original = store.outcome_page(&query).await.unwrap();
    let (horizon, content, hash): (i32, serde_json::Value, String) = sqlx::query_as(
        "SELECT horizon,content,content_hash FROM theme_outcome_window WHERE run_id=$1 AND ordinal=3",
    ).bind(job.id).fetch_one(&pool).await.unwrap();
    // Only this disposable database is modified. Commit the fault so the real
    // read-only repository connection sees it, then restore the exact saved row.
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql("ALTER TABLE theme_outcome_window DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("DELETE FROM theme_outcome_window WHERE run_id=$1 AND ordinal=3")
        .bind(job.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE theme_outcome_window ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    conflict(
        store.outcome_page(&query).await.unwrap_err(),
        "outcome_page_inventory",
    );
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql("ALTER TABLE theme_outcome_window DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO theme_outcome_window(run_id,ordinal,horizon,content,content_hash) VALUES($1,3,$2,$3,$4)")
        .bind(job.id).bind(horizon).bind(&content).bind(&hash).execute(&mut *tx).await.unwrap();
    sqlx::raw_sql("ALTER TABLE theme_outcome_window ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        serde_json::to_value(store.outcome_page(&query).await.unwrap()).unwrap(),
        serde_json::to_value(&original).unwrap()
    );

    let wrong_hash = if hash.bytes().all(|byte| byte == b'f') {
        "e".repeat(64)
    } else {
        "f".repeat(64)
    };
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql("ALTER TABLE theme_outcome_window DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_outcome_window SET content_hash=$2 WHERE run_id=$1 AND ordinal=3")
        .bind(job.id)
        .bind(wrong_hash)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE theme_outcome_window ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let mut full = query.clone();
    full.limit = 4;
    conflict(
        store.outcome_page(&full).await.unwrap_err(),
        "outcome_page_window_hash",
    );
    let mut tx = pool.begin().await.unwrap();
    sqlx::raw_sql("ALTER TABLE theme_outcome_window DISABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_outcome_window SET content_hash=$2 WHERE run_id=$1 AND ordinal=3")
        .bind(job.id)
        .bind(hash)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE theme_outcome_window ENABLE TRIGGER USER")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let restored = store.outcome_page(&full).await.unwrap();
    assert_eq!(restored.items.len(), 4);
    assert_eq!(
        restored.items[0]
            .window
            .analysis_price
            .endpoint_return
            .status,
        OutcomeStatus::Observed
    );
    assert_eq!(restored.content_hash, original.content_hash);
}
