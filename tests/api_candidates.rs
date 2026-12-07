#[path = "common/m1.rs"]
mod fixture;
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use dx::{
    api::router,
    application::{daily_report::ReportRepository, m1_worker::*},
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
    let body = if let Some(b) = body {
        request = request.header("content-type", "application/json");
        Body::from(b.to_string())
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
    let bytes = to_bytes(response.into_body(), 9 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}
#[sqlx::test]
async fn candidate_creation_context_pagination_and_frozen_evidence(pool: PgPool) {
    let (store, sources, request) = fixture::fixture(&pool).await;
    let app = router(store.clone());
    let body = serde_json::to_value(&request).unwrap();
    let (status, created) = call(&app, "POST", "/candidate/jobs", Some(body.clone())).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let id = created["job_id"].as_str().unwrap();
    assert!(created.get("owner_token").is_none());
    assert!(created.get("generation").is_none());
    assert_eq!(
        call(&app, "POST", "/candidate/jobs", Some(body.clone()))
            .await
            .1["job_id"],
        created["job_id"]
    );
    let mut changed = body.clone();
    changed["market_rules"]["amount_ratio_cutoff"] = "3".into();
    assert_eq!(
        call(&app, "POST", "/candidate/jobs", Some(changed)).await.0,
        StatusCode::CONFLICT
    );
    let mut bad = body.clone();
    bad["unexpected"] = true.into();
    assert_eq!(
        call(&app, "POST", "/candidate/jobs", Some(bad)).await.0,
        StatusCode::BAD_REQUEST
    );
    let mut strict = body;
    strict["mode"] = "strict_live".into();
    assert_eq!(
        call(&app, "POST", "/candidate/jobs", Some(strict)).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let lease = store
        .claim_m1(Some(id.parse().unwrap()))
        .await
        .unwrap()
        .unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &sources, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let base = format!("/candidate/reports/{id}");
    let query = format!(
        "as_of={}&mode=exploratory&input_manifest_id={}",
        request.as_of.to_rfc3339().replace('+', "%2B"),
        request.input_manifest_id
    );
    assert_eq!(
        call(&app, "GET", &base, None).await.0,
        StatusCode::BAD_REQUEST
    );
    let wrong = query.replace("exploratory", "strict_live");
    assert_eq!(
        call(&app, "GET", &format!("{base}?{wrong}"), None).await.0,
        StatusCode::CONFLICT
    );
    let (status, report) = call(&app, "GET", &format!("{base}?{query}"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(report["summary"]["counts"]["news_candidates"], 5);
    let (mut ordinals, mut cursor) = (Vec::new(), None::<String>);
    loop {
        let url = format!(
            "{base}/news?{query}&limit=2{}",
            cursor
                .as_ref()
                .map(|c| format!("&cursor={c}"))
                .unwrap_or_default()
        );
        let (s, page) = call(&app, "GET", &url, None).await;
        assert_eq!(s, StatusCode::OK);
        for item in page["items"].as_array().unwrap() {
            ordinals.push(item["value"]["candidate"]["ordinal"].as_u64().unwrap());
        }
        cursor = page["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    assert_eq!(ordinals, vec![0, 1, 2, 3, 4]);
    let (_, first) = call(&app, "GET", &format!("{base}/news?{query}&limit=2"), None).await;
    let cursor = first["next_cursor"].as_str().unwrap();
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("{base}/securities?{query}&cursor={cursor}"),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    for endpoint in ["securities", "groups", "edges"] {
        assert_eq!(
            call(
                &app,
                "GET",
                &format!("{base}/{endpoint}?{query}&limit=3"),
                None
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    assert_eq!(
        call(&app, "GET", &format!("{base}/news?{query}&limit=21"), None)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let (_, before) = call(
        &app,
        "GET",
        &format!("{base}/news/0/evidence?{query}"),
        None,
    )
    .await;
    assert!(!before["items"].as_array().unwrap().is_empty());
    sqlx::query("INSERT INTO news_article VALUES('future','synthetic','future','2026-10-09 01:00Z','000001.SZ 订单','000001.SZ 订单',NULL)").execute(&pool).await.unwrap();
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("{base}/news/0/evidence?{query}"),
            None
        )
        .await
        .1,
        before
    );
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("{base}/news/100/evidence?{query}"),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let state = call(&app, "GET", &format!("/candidate/jobs/{id}"), None)
        .await
        .1;
    assert_eq!(state["report_id"], id);
    let cancel = store
        .create_report_job(&dx::domain::daily_report::DailyReportRequest {
            intent_key: "api-cancel".into(),
            ..request
        })
        .await
        .unwrap();
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/candidate/jobs/{}/cancel", cancel.id),
            None
        )
        .await
        .1["state"],
        "cancelled"
    );
}
