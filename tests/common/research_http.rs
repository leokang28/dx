//! Published routes with real PostgreSQL, synthetic sealed M1-M3 inputs.
use super::*;
use dx::application::{
    research_pages::*, research_persistence::ResearchPersistenceRepository, research_queries::*,
    research_runs::ResearchRepository,
};
use tower::ServiceExt;

async fn http_raw(
    app: &axum::Router,
    method: &str,
    uri: &str,
    bytes: Vec<u8>,
) -> (u16, serde_json::Value) {
    let response = app
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", "application/json")
                .body(axum::body::Body::from(bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    assert!(response.headers().contains_key("x-request-id"));
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), RESEARCH_PAGE_BYTES)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}
async fn http(
    app: &axum::Router,
    method: &str,
    uri: &str,
    value: Option<serde_json::Value>,
) -> (u16, serde_json::Value) {
    http_raw(
        app,
        method,
        uri,
        value
            .map(|v| serde_json::to_vec(&v).unwrap())
            .unwrap_or_default(),
    )
    .await
}
async fn fixture(
    pool: &PgPool,
) -> (
    PgStore,
    dx::domain::research_request::ResearchRunRequest,
    Uuid,
) {
    let pool = pool.clone();
    tokio::spawn(async move {
        let (store, history, parent) = super::research_sources::setup(&pool).await;
        super::research_sources::drive_to(&store, parent, 2).await;
        let view = super::research_sources::view(&store, parent, 1, history.sources[1].as_of).await;
        (store, super::research_sources::request(&[view]), parent)
    })
    .await
    .unwrap()
}
fn value<T: serde::Serialize>(value: &T) -> Option<serde_json::Value> {
    Some(serde_json::to_value(value).unwrap())
}
fn error(response: (u16, serde_json::Value), status: u16, code: &str) {
    assert_eq!(response.0, status, "{}", response.1);
    assert_eq!(response.1["error"]["code"], code);
    assert_eq!(response.1["error"]["retryable"], false);
    assert!(response.1["error"].get("field").is_some());
}

#[sqlx::test(migrations = "./migrations")]
async fn research_http_registers_and_reads_all_fixed_samples_exclusions_and_original_clocks(
    pool: PgPool,
) {
    let (store, request, _) = fixture(&pool).await;
    let app = dx::api::router(store.clone());
    let old = super::research_registration::old_products(&pool).await;
    let rules = http(&app, "GET", "/research/rules", None).await;
    assert_eq!(rules.0, 200);
    assert_eq!(
        rules.1["rules"],
        serde_json::to_value(&request.rules).unwrap()
    );
    let queued = http(&app, "POST", "/research/jobs", value(&request)).await;
    assert_eq!(queued.0, 202, "{}", queued.1);
    assert_eq!(queued.1["state"], "queued");
    assert!(queued.1["run_id"].is_null());
    assert_eq!(
        queued,
        http(&app, "POST", "/research/jobs", value(&request)).await
    );
    let id: Uuid = serde_json::from_value(queued.1["job_id"].clone()).unwrap();
    let input = store.research_registration(id).await.unwrap();
    let at = (input.registered_at + chrono::Duration::days(1))
        .to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
    let uri = format!("/research/runs/{id}?read_as_of={at}");
    let empty = http(&app, "GET", &uri, None).await;
    assert_eq!(empty.0, 200);
    assert_eq!(empty.1["partial"], true);
    assert_eq!(empty.1["committed_samples"], 0);
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
        .await
        .unwrap();
    let done = http(&app, "GET", &format!("/research/jobs/{id}"), None).await;
    assert_eq!(done.0, 200);
    assert_eq!(done.1["state"], "succeeded");
    assert_eq!(done.1["completed_units"], done.1["total_units"]);
    assert_eq!(done.1["run_id"], id.to_string());
    let response = http(&app, "GET", &uri, None).await;
    assert_eq!(response.0, 200, "{}", response.1);
    let view: ResearchView = serde_json::from_value(response.1.clone()).unwrap();
    view.validate().unwrap();
    assert!(!view.partial);
    assert_eq!(view.configuration, input.request);
    assert_eq!(
        view.result.as_ref().unwrap().content,
        store.research_result(id).await.unwrap()
    );
    let result_uri = format!("/research/runs/{id}/result");
    let result = http(&app, "POST", &result_uri, value(&view.context)).await;
    assert_eq!(result.0, 200);
    assert_eq!(result.1, serde_json::to_value(&view.result).unwrap());
    assert_eq!(result.1["content"]["model_fitted"], false);
    assert_eq!(result.1["content"]["research_eligible"], false);
    let mut progress = ResearchPageProgress::new(&view).unwrap();
    for batch in 0..view.batches.len() {
        let page = ResearchPageRequest {
            context: view.context.clone(),
            batch,
        };
        let samples = http(
            &app,
            "POST",
            &format!("/research/runs/{id}/pages"),
            value(&page),
        )
        .await;
        let exclusions = http(
            &app,
            "POST",
            &format!("/research/runs/{id}/exclusions"),
            value(&page),
        )
        .await;
        assert_eq!(samples.0, 200, "{}", samples.1);
        assert_eq!(exclusions.0, 200, "{}", exclusions.1);
        let samples: ResearchSamplePage = serde_json::from_value(samples.1).unwrap();
        let exclusions: ResearchExclusionPage = serde_json::from_value(exclusions.1).unwrap();
        progress
            .accept_with_exclusions(&samples, &exclusions)
            .unwrap();
    }
    assert_eq!(progress.finish().unwrap(), view.counts);
    assert_eq!(response, http(&app, "GET", &uri, None).await);
    assert_eq!(old, super::research_registration::old_products(&pool).await);
}

#[sqlx::test(migrations = "./migrations")]
async fn research_http_rejects_invalid_oversized_mixed_requests_and_foreign_cancellation(
    pool: PgPool,
) {
    let (store, request, parent) = fixture(&pool).await;
    let app = dx::api::router(store.clone());
    let job = store.create_research_job(&request).await.unwrap();
    let input = store.research_registration(job.id).await.unwrap();
    let view = store
        .research_view(&ResearchViewRequest {
            job_id: job.id,
            read_as_of: input.registered_at + chrono::Duration::days(1),
            through_batches: None,
            include_result: true,
        })
        .await
        .unwrap();
    let uri = format!("/research/runs/{}", job.id);
    for bad in [
        uri.clone(),
        format!("{uri}?read_as_of=invalid"),
        format!("{uri}?read_as_of=2026-01-01T00:00:00Z&unknown=true"),
    ] {
        error(http(&app, "GET", &bad, None).await, 400, "invalid_schema");
    }
    let mut bad = serde_json::to_value(&request).unwrap();
    bad["unknown"] = true.into();
    error(
        http(&app, "POST", "/research/jobs", Some(bad)).await,
        400,
        "invalid_schema",
    );
    error(
        http_raw(
            &app,
            "POST",
            "/research/jobs",
            vec![b' '; 8 * 1024 * 1024 + 1],
        )
        .await,
        413,
        "payload_too_large",
    );
    let missing = Uuid::new_v4();
    error(
        http(&app, "GET", &format!("/research/jobs/{missing}"), None).await,
        404,
        "not_found",
    );
    error(
        http(&app, "GET", "/research/jobs/bad-id", None).await,
        400,
        "invalid_schema",
    );
    let page = ResearchPageRequest {
        context: view.context.clone(),
        batch: 0,
    };
    for suffix in ["result", "pages", "exclusions"] {
        let body = if suffix == "result" {
            value(&view.context)
        } else {
            value(&page)
        };
        error(
            http(
                &app,
                "POST",
                &format!("/research/runs/{missing}/{suffix}"),
                body,
            )
            .await,
            409,
            "context_conflict",
        );
        error(
            http_raw(&app, "POST", &format!("{uri}/{suffix}"), vec![b' '; 8193]).await,
            413,
            "payload_too_large",
        );
        error(
            http_raw(&app, "POST", &format!("{uri}/{suffix}"), b"{".to_vec()).await,
            400,
            "invalid_schema",
        );
    }
    let mut context = view.context.clone();
    context.target_hash = "f".repeat(64);
    error(
        http(&app, "POST", &format!("{uri}/result"), value(&context)).await,
        409,
        "context_conflict",
    );
    error(
        http(&app, "POST", &format!("{uri}/pages"), value(&page)).await,
        409,
        "context_conflict",
    );
    error(
        http(&app, "POST", &format!("{uri}/result"), value(&view.context)).await,
        404,
        "not_found",
    );
    let original = serde_json::to_value(store.m1_job(parent).await.unwrap()).unwrap();
    error(
        http(&app, "GET", &format!("/research/jobs/{parent}"), None).await,
        404,
        "not_found",
    );
    error(
        http(
            &app,
            "POST",
            &format!("/research/jobs/{parent}/cancel"),
            None,
        )
        .await,
        404,
        "not_found",
    );
    assert_eq!(
        original,
        serde_json::to_value(store.m1_job(parent).await.unwrap()).unwrap()
    );
    assert_eq!(
        serde_json::to_value(&input).unwrap(),
        serde_json::to_value(store.research_registration(job.id).await.unwrap()).unwrap()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_http_cancel_keeps_partial_prefix_and_rejects_corrupt_actual_sample(pool: PgPool) {
    let (store, request, _) = fixture(&pool).await;
    let job = store.create_research_job(&request).await.unwrap();
    let input = store.research_registration(job.id).await.unwrap();
    let mut lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    lease.job = store
        .commit_research_batch(&lease, &input.prepared.batch(0, &request.rules).unwrap())
        .await
        .unwrap();
    let app = dx::api::router(store.clone());
    let at = (input.registered_at + chrono::Duration::days(1))
        .to_rfc3339_opts(chrono::SecondsFormat::Micros, true);
    let uri = format!(
        "/research/runs/{}?read_as_of={at}&through_batches=1&include_result=false",
        job.id
    );
    let before = http(&app, "GET", &uri, None).await;
    assert_eq!(before.0, 200);
    let view: ResearchView = serde_json::from_value(before.1.clone()).unwrap();
    assert!(view.partial);
    let page = ResearchPageRequest {
        context: view.context.clone(),
        batch: 0,
    };
    let pages_uri = format!("/research/runs/{}/pages", job.id);
    let original = http(&app, "POST", &pages_uri, value(&page)).await;
    assert_eq!(original.0, 200);
    let cancelled = http(
        &app,
        "POST",
        &format!("/research/jobs/{}/cancel", job.id),
        None,
    )
    .await;
    assert_eq!(cancelled.0, 200);
    assert_eq!(cancelled.1["state"], "cancelled");
    assert_eq!(cancelled.1["completed_units"], 1);
    assert_eq!(before, http(&app, "GET", &uri, None).await);
    assert_eq!(original, http(&app, "POST", &pages_uri, value(&page)).await);
    assert_eq!(
        serde_json::to_value(&input).unwrap(),
        serde_json::to_value(store.research_registration(job.id).await.unwrap()).unwrap()
    );
    error(
        http(
            &app,
            "POST",
            &format!("/research/runs/{}/result", job.id),
            value(&view.context),
        )
        .await,
        404,
        "not_found",
    );
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE research_sample SET content=jsonb_set(content,'{dependency,combined_group_id}',to_jsonb(repeat('f',64))) WHERE job_id=$1 AND ordinal=0")
        .bind(job.id).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    error(
        http(&app, "POST", &pages_uri, value(&page)).await,
        409,
        "context_conflict",
    );
    error(
        http(
            &app,
            "POST",
            &format!("/research/runs/{}/exclusions", job.id),
            value(&page),
        )
        .await,
        409,
        "context_conflict",
    );
}
