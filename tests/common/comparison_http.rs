//! Real Axum routes and SQLx-owned synthetic publications; no user/source database writes.
use super::*;
use dx::application::{
    comparison_request::ComparisonRequest, comparison_runs::ComparisonRepository,
};
use serde_json::{Value, json};
use std::time::Duration;
use tower::ServiceExt;

async fn raw(
    app: &axum::Router,
    method: &str,
    uri: &str,
    bytes: Vec<u8>,
    content_type: &str,
) -> (u16, Value) {
    let response = app
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", content_type)
                .body(axum::body::Body::from(bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    let request_id = response
        .headers()
        .get("x-request-id")
        .unwrap()
        .to_str()
        .unwrap();
    Uuid::parse_str(request_id).unwrap();
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "application/json"
    );
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), 128 * 1024)
        .await
        .unwrap();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(!text.contains("owner_token") && !text.contains("generation"));
    (status, serde_json::from_slice(&bytes).unwrap())
}
async fn http(app: &axum::Router, method: &str, uri: &str, value: Option<Value>) -> (u16, Value) {
    raw(
        app,
        method,
        uri,
        value
            .map(|v| serde_json::to_vec(&v).unwrap())
            .unwrap_or_default(),
        "application/json",
    )
    .await
}
fn value(v: &impl serde::Serialize) -> Option<Value> {
    Some(serde_json::to_value(v).unwrap())
}
fn error(response: (u16, Value), status: u16, code: &str, retryable: bool) {
    assert_eq!(response.0, status, "{}", response.1);
    assert_eq!(response.1["error"]["code"], code);
    assert_eq!(response.1["error"]["retryable"], retryable);
    assert!(response.1["error"].get("field").is_some());
    assert_eq!(response.1.as_object().unwrap().len(), 1);
}
async fn fixture(pool: &PgPool) -> (PgStore, ComparisonRequest) {
    let pool = pool.clone();
    tokio::spawn(async move { super::comparison_registration::ready(&pool).await })
        .await
        .unwrap()
}
async fn count(pool: &PgPool, intent: &str) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM m1_job WHERE intent_key=$1")
        .bind(intent)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_http_control_registers_equivalent_intents_and_reports_actual_worker_state(
    pool: PgPool,
) {
    let (store, mut request) = fixture(&pool).await;
    request.score_threshold.threshold = "0.5000".into();
    let old = super::research_registration::old_products(&pool).await;
    let app = dx::api::router(store.clone());
    let rules = http(&app, "GET", "/comparison/rules", None).await;
    assert_eq!(rules.0, 200);
    assert_eq!(
        rules.1,
        json!({"rules":request.rules, "rule_hash":request.rules.content_hash().unwrap(), "build_fingerprint":dx::BUILD_FINGERPRINT})
    );
    let queued = http(&app, "POST", "/comparison/jobs", value(&request)).await;
    assert_eq!(queued.0, 202, "{}", queued.1);
    assert_eq!(queued.1["state"], "queued");
    assert_eq!(queued.1["completed_units"], 0);
    assert!(queued.1["run_id"].is_null() && queued.1["last_error"].is_null());
    assert_eq!(queued.1.as_object().unwrap().len(), 6);
    let id: Uuid = serde_json::from_value(queued.1["job_id"].clone()).unwrap();
    let input = store.comparison_registration(id).await.unwrap();
    let frozen = serde_json::to_vec(&input).unwrap();
    assert_eq!(input.request(), &request);
    assert_eq!(queued.1["total_units"], input.header().plan().units().len());
    assert_eq!(
        http(&app, "POST", "/comparison/jobs", value(&request)).await,
        queued
    );
    let normalized = request.normalized().unwrap();
    assert_eq!(normalized.score_threshold.threshold, "0.5");
    assert_eq!(
        http(&app, "POST", "/comparison/jobs", value(&normalized)).await,
        queued
    );
    assert_eq!(count(&pool, &request.intent_key).await, 1);
    let status_uri = format!("/comparison/jobs/{id}");
    assert_eq!(http(&app, "GET", &status_uri, None).await, (200, queued.1));
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    let worker = store.clone();
    tokio::spawn(async move {
        let (_sender, stop) = watch::channel(false);
        run_m1_worker(&worker, &FrozenEvidenceOnly, stop, true, Some(id))
            .await
            .unwrap();
    })
    .await
    .unwrap();
    let done = http(&app, "GET", &status_uri, None).await;
    assert_eq!(done.0, 200);
    assert_eq!(done.1["state"], "succeeded");
    assert_eq!(done.1["completed_units"], done.1["total_units"]);
    assert_eq!(done.1["run_id"], id.to_string());
    let before = super::comparison_worker::facts(&pool, id).await;
    assert_eq!(
        http(&app, "POST", "/comparison/jobs", value(&request)).await,
        (202, done.1.clone())
    );
    assert_eq!(
        http(&app, "POST", &format!("{status_uri}/cancel"), None).await,
        done
    );
    assert_eq!(super::comparison_worker::facts(&pool, id).await, before);
    assert_eq!(
        serde_json::to_vec(&store.comparison_registration(id).await.unwrap()).unwrap(),
        frozen
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_http_control_rejects_bad_bodies_identity_and_foreign_task_operations(
    pool: PgPool,
) {
    let (store, request) = fixture(&pool).await;
    let app = dx::api::router(store.clone());
    let old = super::research_registration::old_products(&pool).await;
    let mut unknown = serde_json::to_value(&request).unwrap();
    unknown["run"] = true.into();
    let mut missing = serde_json::to_value(&request).unwrap();
    missing.as_object_mut().unwrap().remove("original");
    let mut null = serde_json::to_value(&request).unwrap();
    null["original"] = Value::Null;
    for bad in [unknown, missing, null] {
        error(
            http(&app, "POST", "/comparison/jobs", Some(bad)).await,
            400,
            "invalid_schema",
            false,
        );
    }
    for bytes in [b"{".to_vec(), vec![], b"null".to_vec()] {
        error(
            raw(&app, "POST", "/comparison/jobs", bytes, "application/json").await,
            400,
            "invalid_schema",
            false,
        );
    }
    error(
        raw(
            &app,
            "POST",
            "/comparison/jobs",
            serde_json::to_vec(&request).unwrap(),
            "text/plain",
        )
        .await,
        400,
        "invalid_schema",
        false,
    );
    error(
        raw(
            &app,
            "POST",
            "/comparison/jobs",
            vec![b' '; 8 * 1024 * 1024 + 1],
            "application/json",
        )
        .await,
        413,
        "payload_too_large",
        false,
    );
    assert_eq!(count(&pool, &request.intent_key).await, 0);
    for (id, status, code) in [
        ("bad-id".to_owned(), 400, "invalid_schema"),
        (Uuid::new_v4().to_string(), 404, "not_found"),
        (request.original.job_id.to_string(), 404, "not_found"),
    ] {
        error(
            http(&app, "GET", &format!("/comparison/jobs/{id}"), None).await,
            status,
            code,
            false,
        );
        error(
            http(&app, "POST", &format!("/comparison/jobs/{id}/cancel"), None).await,
            status,
            code,
            false,
        );
    }
    error(
        http(&app, "GET", "/comparison/jobs", None).await,
        405,
        "method_not_allowed",
        false,
    );
    let first = http(&app, "POST", "/comparison/jobs", value(&request)).await;
    assert_eq!(first.0, 202, "{}", first.1);
    let id: Uuid = serde_json::from_value(first.1["job_id"].clone()).unwrap();
    let before = super::comparison_worker::facts(&pool, id).await;
    let mut conflict = request.clone();
    conflict.score_threshold.threshold = "0.6".into();
    error(
        http(&app, "POST", "/comparison/jobs", value(&conflict)).await,
        409,
        "context_conflict",
        false,
    );
    let mut wrong = request.clone();
    wrong.intent_key.push_str("-wrong");
    wrong.original.result_hash = Some("f".repeat(64));
    error(
        http(&app, "POST", "/comparison/jobs", value(&wrong)).await,
        409,
        "context_conflict",
        false,
    );
    assert_eq!(count(&pool, &wrong.intent_key).await, 0);
    error(
        http(&app, "GET", &format!("/research/jobs/{id}"), None).await,
        404,
        "not_found",
        false,
    );
    error(
        http(&app, "POST", &format!("/research/jobs/{id}/cancel"), None).await,
        404,
        "not_found",
        false,
    );
    assert_eq!(super::comparison_worker::facts(&pool, id).await, before);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_http_control_cancellation_keeps_original_publication_prefix(pool: PgPool) {
    let p = pool.clone();
    let (store, reg, models, prepared) =
        tokio::spawn(async move { super::comparison_prediction_publication::published(&p).await })
            .await
            .unwrap();
    drop((models, prepared));
    let app = dx::api::router(store.clone());
    let input = serde_json::to_vec(&reg).unwrap();
    let view = super::comparison_body_queries::view(&store, reg.job_id()).await;
    assert!(view.partial);
    let original = store.m1_job(reg.job_id()).await.unwrap();
    assert!(original.checkpoint > 0 && original.checkpoint < original.total_units);
    let old = super::research_registration::old_products(&pool).await;
    let uri = format!("/comparison/jobs/{}/cancel", reg.job_id());
    let cancelled = http(&app, "POST", &uri, None).await;
    assert_eq!(cancelled.0, 200, "{}", cancelled.1);
    assert_eq!(cancelled.1["state"], "cancelled");
    assert_eq!(cancelled.1["completed_units"], original.checkpoint);
    assert!(cancelled.1["run_id"].is_null());
    let after = super::comparison_worker::facts(&pool, reg.job_id()).await;
    assert_eq!(http(&app, "POST", &uri, None).await, cancelled);
    assert_eq!(
        http(&app, "POST", "/comparison/jobs", value(reg.request())).await,
        (202, cancelled.1)
    );
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        after
    );
    assert_eq!(
        serde_json::to_vec(&store.comparison_registration(reg.job_id()).await.unwrap()).unwrap(),
        input
    );
    use dx::application::comparison_queries::ComparisonQueryRepository;
    assert_eq!(
        serde_json::to_value(store.comparison_fixed_view(&view.context).await.unwrap()).unwrap(),
        serde_json::to_value(&view).unwrap()
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_http_control_real_lock_timeout_and_long_registration_keep_existing_budgets(
    pool: PgPool,
) {
    let (store, mut request) = fixture(&pool).await;
    let app = dx::api::router(store.clone());
    let old = super::research_registration::old_products(&pool).await;
    request.retry.unit_timeout_seconds = 1;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE m1_job IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let timed = tokio::time::timeout(
        Duration::from_secs(5),
        http(&app, "POST", "/comparison/jobs", value(&request)),
    )
    .await
    .unwrap();
    error(timed, 503, "work_timeout", true);
    lock.rollback().await.unwrap();
    assert_eq!(count(&pool, &request.intent_key).await, 0);
    request.retry.unit_timeout_seconds = 300;
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE m1_job IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let (create_app, status_app, body, id) = (
        app.clone(),
        app.clone(),
        value(&request),
        request.original.job_id,
    );
    let create =
        tokio::spawn(async move { http(&create_app, "POST", "/comparison/jobs", body).await });
    let status = tokio::spawn(async move {
        http(&status_app, "GET", &format!("/comparison/jobs/{id}"), None).await
    });
    // An actual pending database read proves the old 15s budget remains on status.
    error(
        tokio::time::timeout(Duration::from_secs(20), status)
            .await
            .unwrap()
            .unwrap(),
        503,
        "request_timeout",
        true,
    );
    assert!(
        !create.is_finished(),
        "registration must survive the old generic 15s budget"
    );
    lock.rollback().await.unwrap();
    let created = tokio::time::timeout(Duration::from_secs(120), create)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(created.0, 202, "{}", created.1);
    assert_eq!(count(&pool, &request.intent_key).await, 1);
    assert_eq!(
        http(&app, "POST", "/comparison/jobs", value(&request)).await,
        created
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}
