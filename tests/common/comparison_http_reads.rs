//! Fixed public HTTP bodies over real PostgreSQL and synthetic sealed inputs.
use super::comparison_body_queries::{damage, ready, repair, view};
use super::*;
use dx::application::{
    comparison_body_queries::{read_comparison_model, read_comparison_summary},
    comparison_page_queries::ComparisonPageReader,
    comparison_pages::ComparisonExclusionFilter,
    comparison_queries::{ComparisonQueryRepository, ComparisonReadContext, ComparisonViewRequest},
    comparison_responses::{directory_response, exclusion_response},
    comparison_runs::ComparisonRepository,
};
use dx::domain::research_capabilities::ResearchBaseline;
use serde_json::{Value, json};
use std::time::Duration;
use tower::ServiceExt;

async fn raw(
    app: &axum::Router,
    method: &str,
    uri: &str,
    bytes: Vec<u8>,
    media: &str,
) -> (u16, Vec<u8>) {
    let response = app
        .clone()
        .oneshot(
            axum::http::Request::builder()
                .method(method)
                .uri(uri)
                .header("content-type", media)
                .body(axum::body::Body::from(bytes))
                .unwrap(),
        )
        .await
        .unwrap();
    Uuid::parse_str(
        response
            .headers()
            .get("x-request-id")
            .unwrap()
            .to_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        response.headers().get("content-type").unwrap(),
        "application/json"
    );
    let status = response.status().as_u16();
    let bytes = axum::body::to_bytes(response.into_body(), 128 * 1024 * 1024)
        .await
        .unwrap()
        .to_vec();
    let text = std::str::from_utf8(&bytes).unwrap();
    assert!(!text.contains("\"owner_token\"") && !text.contains("\"generation\""));
    (status, bytes)
}
async fn post(
    app: &axum::Router,
    id: Uuid,
    suffix: &str,
    input: &impl serde::Serialize,
) -> (u16, Vec<u8>) {
    raw(
        app,
        "POST",
        &format!("/comparison/runs/{id}/{suffix}"),
        serde_json::to_vec(input).unwrap(),
        "application/json",
    )
    .await
}
fn ok(response: (u16, Vec<u8>)) -> Value {
    assert_eq!(response.0, 200, "{}", String::from_utf8_lossy(&response.1));
    serde_json::from_slice(&response.1).unwrap()
}
fn error(response: (u16, Vec<u8>), status: u16, code: &str) {
    assert_eq!(
        response.0,
        status,
        "{}",
        String::from_utf8_lossy(&response.1)
    );
    let v: Value = serde_json::from_slice(&response.1).unwrap();
    assert_eq!(v["error"]["code"], code);
    assert_eq!(v["error"]["retryable"], false);
    assert!(v["error"].get("field").is_some());
    assert!(v.get("payload").is_none());
}
fn uri(context: &ComparisonReadContext) -> String {
    format!(
        "/comparison/runs/{}?read_as_of={}",
        context.job_id,
        context
            .read_as_of
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true)
    )
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_http_read_complete_original_bodies_all_models_axes_and_repeat(pool: PgPool) {
    let (store, reg, full) = ready(&pool).await;
    let app = dx::api::router(store.clone());
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let old = super::research_registration::old_products(&pool).await;
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    let expected = serde_json::to_vec(&directory_response(&full, 0, &|| Ok(())).unwrap()).unwrap();
    let directory = raw(&app, "GET", &uri(&full.context), vec![], "application/json").await;
    assert_eq!(directory, (200, expected.clone()));
    assert_eq!(
        post(&app, reg.job_id(), "view", &full.context).await,
        (200, expected)
    );
    for baseline in ResearchBaseline::ALL {
        let source = read_comparison_model(&store, &full.context, baseline, &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(
            ok(post(
                &app,
                reg.job_id(),
                "model",
                &json!({"context":full.context,"baseline":baseline})
            )
            .await),
            super::comparison_responses::assert_model(&source)
        );
    }
    let source = read_comparison_summary(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        ok(post(&app, reg.job_id(), "summary", &full.context).await),
        super::comparison_responses::assert_summary(&source)
    );
    drop(source);
    let reader = ComparisonPageReader::open(&store, &full.context, &|| Ok(()))
        .await
        .unwrap();
    let source = reader.prediction_page(0, 0, &|| Ok(())).await.unwrap();
    let expected = super::comparison_responses::assert_prediction(
        reader.view(),
        &source,
        reader.retained_bytes().unwrap(),
    );
    drop(source);
    let request = json!({"context":full.context,"input_page":0});
    let first = post(&app, reg.job_id(), "pages", &request).await;
    assert_eq!(ok(first.clone()), expected);
    assert_eq!(post(&app, reg.job_id(), "pages", &request).await, first);
    for axis in [
        None,
        Some("prediction_input"),
        Some("label_use"),
        Some("prediction_output"),
        Some("outcome_evaluation"),
    ] {
        let filter = if let Some(axis) = axis {
            json!({"baseline":"B0","axis":axis})
        } else {
            json!({})
        };
        let source = reader
            .exclusions(
                0,
                serde_json::from_value::<ComparisonExclusionFilter>(filter.clone()).unwrap(),
                0,
                &|| Ok(()),
            )
            .await
            .unwrap();
        let expected = serde_json::to_vec(
            &exclusion_response(
                reader.view(),
                &source,
                reader.retained_bytes().unwrap(),
                &|| Ok(()),
            )
            .unwrap(),
        )
        .unwrap();
        let request = if axis.is_none() {
            request.clone()
        } else {
            json!({"context":full.context,"input_page":0,"filter":filter})
        };
        assert_eq!(
            post(&app, reg.job_id(), "exclusions", &request).await,
            (200, expected)
        );
    }
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_http_read_rejects_invalid_body_query_mixed_context_and_missing_publication(
    pool: PgPool,
) {
    let p = pool.clone();
    let (store, request) =
        tokio::spawn(async move { super::comparison_registration::ready(&p).await })
            .await
            .unwrap();
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let full = view(&store, id).await;
    assert!(full.partial);
    let app = dx::api::router(store.clone());
    let before = super::comparison_worker::facts(&pool, id).await;
    for bad in [
        format!("/comparison/runs/{id}"),
        format!("/comparison/runs/{id}?read_as_of=invalid"),
        format!("{}&unknown=true", uri(&full.context)),
    ] {
        error(
            raw(&app, "GET", &bad, vec![], "application/json").await,
            400,
            "invalid_schema",
        );
    }
    error(
        raw(
            &app,
            "GET",
            &format!("{}&through_units=777", uri(&full.context)),
            vec![],
            "application/json",
        )
        .await,
        409,
        "context_conflict",
    );
    error(
        raw(
            &app,
            "GET",
            "/comparison/runs/not-id?read_as_of=2026-01-01T00:00:00Z",
            vec![],
            "application/json",
        )
        .await,
        400,
        "invalid_schema",
    );
    for (suffix, input) in [
        ("view", json!(full.context)),
        ("summary", json!(full.context)),
        ("model", json!({"context":full.context,"baseline":"B0"})),
        ("pages", json!({"context":full.context,"input_page":0})),
        ("exclusions", json!({"context":full.context,"input_page":0})),
    ] {
        let path = format!("/comparison/runs/{id}/{suffix}");
        for bytes in [vec![], b"null".to_vec(), b"{".to_vec()] {
            error(
                raw(&app, "POST", &path, bytes, "application/json").await,
                400,
                "invalid_schema",
            );
        }
        error(
            raw(&app, "POST", &path, vec![b' '; 8193], "application/json").await,
            413,
            "payload_too_large",
        );
        error(
            raw(
                &app,
                "POST",
                &path,
                serde_json::to_vec(&input).unwrap(),
                "text/plain",
            )
            .await,
            400,
            "invalid_schema",
        );
        let mut unknown = input.clone();
        unknown["extra"] = true.into();
        error(
            post(&app, id, suffix, &unknown).await,
            400,
            "invalid_schema",
        );
        error(
            post(&app, Uuid::new_v4(), suffix, &input).await,
            409,
            "context_conflict",
        );
        let mut mixed = input.clone();
        if suffix == "view" || suffix == "summary" {
            mixed["view_hash"] = "f".repeat(64).into();
        } else {
            mixed["context"]["view_hash"] = "f".repeat(64).into();
        }
        error(
            post(&app, id, suffix, &mixed).await,
            409,
            "context_conflict",
        );
        if suffix != "view" {
            error(post(&app, id, suffix, &input).await, 404, "not_found");
        }
    }
    for (suffix, input, status, code) in [
        (
            "model",
            json!({"context":full.context,"baseline":"B7"}),
            400,
            "invalid_schema",
        ),
        (
            "model",
            json!({"context":full.context}),
            400,
            "invalid_schema",
        ),
        (
            "pages",
            json!({"context":full.context,"input_page":-1}),
            400,
            "invalid_schema",
        ),
        (
            "pages",
            json!({"context":full.context,"input_page":512}),
            409,
            "context_conflict",
        ),
        (
            "exclusions",
            json!({"context":full.context,"input_page":0,"filter":null}),
            400,
            "invalid_schema",
        ),
        (
            "exclusions",
            json!({"context":full.context,"input_page":0,"filter":{"axis":"other"}}),
            400,
            "invalid_schema",
        ),
    ] {
        error(post(&app, id, suffix, &input).await, status, code);
    }
    assert_eq!(super::comparison_worker::facts(&pool, id).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_http_read_cancelled_prefix_keeps_original_and_hides_future_results(
    pool: PgPool,
) {
    let p = pool.clone();
    let (store, reg, models, prepared) =
        tokio::spawn(async move { super::comparison_prediction_publication::published(&p).await })
            .await
            .unwrap();
    drop((models, prepared));
    let full = view(&store, reg.job_id()).await;
    assert!(full.partial);
    let ordinal = full
        .units
        .iter()
        .find(|u| {
            matches!(
                u.unit.work,
                dx::application::comparison_work_plan::ComparisonWorkKind::Prediction { .. }
            )
        })
        .unwrap()
        .unit
        .ordinal;
    let prefix = store
        .comparison_view(&ComparisonViewRequest {
            job_id: reg.job_id(),
            read_as_of: full.context.read_as_of,
            through_units: Some(ordinal),
        })
        .await
        .unwrap();
    let app = dx::api::router(store.clone());
    let input = json!({"context":full.context,"input_page":0});
    let page = post(&app, reg.job_id(), "pages", &input).await;
    ok(page.clone());
    for suffix in ["pages", "exclusions"] {
        error(
            post(
                &app,
                reg.job_id(),
                suffix,
                &json!({"context":prefix.context,"input_page":0}),
            )
            .await,
            404,
            "not_found",
        );
    }
    store.cancel_m1(reg.job_id()).await.unwrap();
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    assert_eq!(post(&app, reg.job_id(), "pages", &input).await, page);
    assert_eq!(
        ok(post(&app, reg.job_id(), "view", &full.context).await)["payload"]["view"],
        json!(full)
    );
    ok(post(
        &app,
        reg.job_id(),
        "model",
        &json!({"context":full.context,"baseline":"B0"}),
    )
    .await);
    error(
        post(&app, reg.job_id(), "summary", &full.context).await,
        404,
        "not_found",
    );
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_http_read_same_root_body_and_physical_reference_damage_are_rejected(
    pool: PgPool,
) {
    let (store, reg, full) = ready(&pool).await;
    let app = dx::api::router(store.clone());
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    for (table, condition, set, model) in [
        (
            "comparison_model",
            "AND baseline='B0'",
            "content=jsonb_set(content,'{model,prepared,model,random_seed}',to_jsonb('ffffffffffffffff'::text))",
            true,
        ),
        (
            "comparison_prediction_batch",
            "AND input_page=0",
            "content=jsonb_set(content,'{samples,0,triggers,0,components,0,score}',to_jsonb('123.45'::text))",
            false,
        ),
        (
            "comparison_prediction_model",
            "AND baseline='B0'",
            "",
            false,
        ),
    ] {
        let original = damage(&pool, reg.job_id(), table, condition, set).await;
        if model {
            error(
                post(
                    &app,
                    reg.job_id(),
                    "model",
                    &json!({"context":full.context,"baseline":"B0"}),
                )
                .await,
                409,
                "context_conflict",
            );
        }
        for suffix in ["summary", "pages", "exclusions"] {
            let input = if suffix == "summary" {
                json!(full.context)
            } else {
                json!({"context":full.context,"input_page":0})
            };
            error(
                post(&app, reg.job_id(), suffix, &input).await,
                409,
                "context_conflict",
            );
        }
        repair(&pool, reg.job_id(), table, condition, original).await;
    }
    ok(post(
        &app,
        reg.job_id(),
        "pages",
        &json!({"context":full.context,"input_page":0}),
    )
    .await);
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_http_read_zero_is_complete_and_unselected_not_missing_page(pool: PgPool) {
    let p = pool.clone();
    let (store, id) = tokio::spawn(async move {
        let (store, original) = super::comparison_model_persistence::empty_source(&p).await;
        let id = store
            .create_comparison_job(&super::comparison_samples::request(&original))
            .await
            .unwrap()
            .id;
        let (_sender, stop) = watch::channel(false);
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
            .await
            .unwrap();
        (store, id)
    })
    .await
    .unwrap();
    let full = view(&store, id).await;
    assert!(!full.partial && full.original.counts.registered == 0);
    let app = dx::api::router(store.clone());
    let before = super::comparison_worker::facts(&pool, id).await;
    for baseline in ResearchBaseline::ALL {
        let source = read_comparison_model(&store, &full.context, baseline, &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(
            ok(post(
                &app,
                id,
                "model",
                &json!({"context":full.context,"baseline":baseline})
            )
            .await),
            super::comparison_responses::assert_model(&source)
        );
    }
    let summary = ok(post(&app, id, "summary", &full.context).await);
    assert_eq!(
        summary["payload"]["summary"]["original_counts"]["registered"],
        0
    );
    assert_eq!(
        summary["payload"]["summary"]["detection"]["research_eligible"],
        false
    );
    for suffix in ["pages", "exclusions"] {
        error(
            post(
                &app,
                id,
                suffix,
                &json!({"context":full.context,"input_page":0}),
            )
            .await,
            404,
            "not_found",
        );
    }
    assert_eq!(super::comparison_worker::facts(&pool, id).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_http_read_retains_long_budget_and_invalid_requests_do_not_wait_for_database(
    pool: PgPool,
) {
    let (store, reg, full) = ready(&pool).await;
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(25))
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let reader = PgStore::new(single.clone());
    let app = dx::api::router(reader);
    let before = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let held = single.acquire().await.unwrap();
    error(
        tokio::time::timeout(
            Duration::from_secs(1),
            post(
                &app,
                reg.job_id(),
                "model",
                &json!({"context":full.context,"baseline":"B7"}),
            ),
        )
        .await
        .unwrap(),
        400,
        "invalid_schema",
    );
    let (app2, context) = (app.clone(), full.context.clone());
    let pending = tokio::spawn(async move { post(&app2, context.job_id, "view", &context).await });
    tokio::time::sleep(Duration::from_secs(16)).await;
    assert!(
        !pending.is_finished(),
        "fixed read must survive the old15s generic timeout"
    );
    drop(held);
    let response = tokio::time::timeout(Duration::from_secs(30), pending)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ok(response)["payload"]["view"], json!(full));
    single.close().await;
    let failed = post(&app, reg.job_id(), "view", &full.context).await;
    assert_eq!(failed.0, 503);
    let failed: Value = serde_json::from_slice(&failed.1).unwrap();
    assert_eq!(failed["error"]["code"], "storage_unavailable");
    assert!(failed.get("payload").is_none());
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        before
    );
    assert_eq!(store.m1_job(reg.job_id()).await.unwrap().state, "succeeded");
}
