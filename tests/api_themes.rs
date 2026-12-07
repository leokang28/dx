#[path = "common/m1.rs"]
mod fixture;
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use dx::{
    api::router,
    application::{daily_report::ReportRepository, m1_worker::*, theme_runs::*},
    domain::theme_result::ThemeRunRequest,
};
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;
async fn call(
    app: &axum::Router,
    method: &str,
    url: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut request = Request::builder().method(method).uri(url);
    let body = if let Some(body) = body {
        request = request.header("content-type", "application/json");
        Body::from(body.to_string())
    } else {
        Body::empty()
    };
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    assert!(response.headers().contains_key("x-request-id"));
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}
#[sqlx::test]
async fn creation_context_filters_cursors_and_frozen_source_trace(pool: PgPool) {
    let (store, sources, r) = fixture::fixture(&pool).await;
    let report_job = store.create_report_job(&r).await.unwrap();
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
    let app = router(store.clone());
    let body = serde_json::json!({"intent_key":"api-theme","report_id":report.id,"context":{"as_of":report.as_of,"mode":report.mode,"input_manifest_id":report.input_manifest_id}});
    let request: ThemeRunRequest = serde_json::from_value(body.clone()).unwrap();
    let (status, created) = call(&app, "POST", "/themes/jobs", Some(body.clone())).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert!(created["run_id"].is_null());
    assert!(created.get("generation").is_none());
    assert!(created.get("owner_token").is_none());
    let id = created["job_id"].as_str().unwrap();
    let uuid = id.parse().unwrap();
    assert_eq!(
        call(&app, "POST", "/themes/jobs", Some(body.clone()))
            .await
            .1["job_id"],
        id
    );
    let mut bad = body.clone();
    bad["unknown"] = true.into();
    assert_eq!(
        call(&app, "POST", "/themes/jobs", Some(bad)).await.0,
        StatusCode::BAD_REQUEST
    );
    let mut wrong = body.clone();
    wrong["context"]["mode"] = "strict_live".into();
    assert_eq!(
        call(&app, "POST", "/themes/jobs", Some(wrong)).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let mut conflicting = body.clone();
    conflicting["retry"] = serde_json::to_value(&request.retry).unwrap();
    conflicting["retry"]["max_attempts"] = 4.into();
    assert_eq!(
        call(&app, "POST", "/themes/jobs", Some(conflicting))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let query = format!(
        "as_of={}&mode=exploratory&input_manifest_id={}",
        report.as_of.to_rfc3339().replace('+', "%2B"),
        report.input_manifest_id
    );
    let base = format!("/themes/runs/{id}");
    assert_eq!(
        call(&app, "GET", &format!("{base}?{query}"), None).await.0,
        StatusCode::NOT_FOUND
    );
    let prepared = project_theme(&store, &request).await.unwrap();
    store.start_theme_run(uuid, &prepared.output).await.unwrap();
    for suffix in ["", "/observations", "/links"] {
        assert_eq!(
            call(&app, "GET", &format!("{base}{suffix}?{query}"), None)
                .await
                .0,
            StatusCode::CONFLICT
        );
    }
    let lease = store.claim_m1(Some(uuid)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let (status, result) = call(&app, "GET", &format!("{base}?{query}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["summary"]["business"]["status"], "unavailable");
    assert!(result.get("prepared_hash").is_none());
    assert_eq!(
        call(&app, "GET", &base, None).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(
            &app,
            "GET",
            &format!(
                "{base}?{}",
                query.replace("exploratory", "historical_public")
            ),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let future = format!(
        "as_of={}&mode=exploratory&input_manifest_id={}",
        (report.as_of + chrono::Duration::days(1))
            .to_rfc3339()
            .replace('+', "%2B"),
        report.input_manifest_id
    );
    assert_eq!(
        call(&app, "GET", &format!("{base}/links?{future}"), None)
            .await
            .0,
        StatusCode::CONFLICT
    );
    for (collection, field, expected) in [
        (
            "observations",
            "observation",
            &prepared.output.observation_hashes,
        ),
        ("links", "link", &prepared.output.link_hashes),
    ] {
        let mut ids = Vec::new();
        let mut cursor = None::<String>;
        loop {
            let url = format!(
                "{base}/{collection}?{query}&limit=2{}",
                cursor
                    .as_ref()
                    .map(|c| format!("&cursor={c}"))
                    .unwrap_or_default()
            );
            let (status, page) = call(&app, "GET", &url, None).await;
            assert_eq!(status, StatusCode::OK);
            for item in page["items"].as_array().unwrap() {
                ids.push(item["value"][field]["id"].as_str().unwrap().to_owned());
            }
            cursor = page["next_cursor"].as_str().map(str::to_owned);
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(ids, expected.keys().cloned().collect::<Vec<_>>());
    }
    let (_, first) = call(&app, "GET", &format!("{base}/links?{query}&limit=1"), None).await;
    let cursor = first["next_cursor"].as_str().unwrap();
    let item = &first["items"][0]["value"];
    assert_eq!(
        item["link"]["observation_id"],
        item["source"]["observation"]["id"]
    );
    assert_eq!(
        item["link"]["evidence"]["evidence"]["report_id"],
        report.id.to_string()
    );
    assert_eq!(
        item["link"]["evidence"]["evidence"]["anchor_evidence_id"],
        item["source"]["observation"]["content"]["observation"]["anchor_evidence_id"]
    );
    let security = item["link"]["evidence"]["security_id"].as_str().unwrap();
    let theme = item["link"]["theme_id"].as_str().unwrap();
    for url in [
        format!("{base}/observations?{query}&cursor={cursor}"),
        format!("{base}/links?{query}&security_id={security}&cursor={cursor}"),
        format!("{base}/links?{query}&theme_id={theme}&cursor={cursor}"),
    ] {
        assert_eq!(call(&app, "GET", &url, None).await.0, StatusCode::CONFLICT);
    }
    for filter in [
        format!("security_id={security}"),
        format!("theme_id={theme}"),
        format!("security_id={security}&theme_id={theme}"),
    ] {
        let (status, page) =
            call(&app, "GET", &format!("{base}/links?{query}&{filter}"), None).await;
        assert_eq!(status, StatusCode::OK);
        let expected = prepared
            .links
            .iter()
            .filter(|l| {
                (!filter.contains("security_id") || l.evidence.security_id == security)
                    && (!filter.contains("theme_id") || l.theme_id == theme)
            })
            .map(|l| l.id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v["value"]["link"]["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
    }
    for bad in [
        "limit=21",
        "theme_id=x",
        "security_id=invalid",
        "cursor=broken",
        "unknown=true",
    ] {
        assert_eq!(
            call(&app, "GET", &format!("{base}/links?{query}&{bad}"), None)
                .await
                .0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("{base}/observations?{query}&security_id={security}"),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, empty) = call(
        &app,
        "GET",
        &format!("{base}/links?{query}&security_id=000099.SZ"),
        None,
    )
    .await;
    assert_eq!(empty["items"], serde_json::json!([]));
    assert!(empty["next_cursor"].is_null());
    let (_, status) = call(&app, "GET", &format!("/themes/jobs/{id}"), None).await;
    assert_eq!(status["run_id"], id);
    assert_eq!(
        call(&app, "GET", &format!("/themes/jobs/{}", report.id), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    let mut repeat = request.clone();
    repeat.intent_key = "api-repeat".into();
    let second = store.create_theme_job(&repeat).await.unwrap();
    let lease = store.claim_m1(Some(second.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
        .await
        .unwrap();
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("/themes/runs/{}/links?{query}&cursor={cursor}", second.id),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    repeat.intent_key = "api-cancel".into();
    let cancelled = store.create_theme_job(&repeat).await.unwrap();
    let (status, cancelled) = call(
        &app,
        "POST",
        &format!("/themes/jobs/{}/cancel", cancelled.id),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cancelled["state"], "cancelled");
    assert!(cancelled["run_id"].is_null());
    assert_eq!(
        call(&app, "GET", &format!("{base}?{query}"), None).await.1,
        result
    );
}
