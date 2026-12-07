#[path = "common/m1.rs"]
mod fixture;
use axum::{
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use dx::{
    api::router,
    application::{
        daily_report::ReportRepository, m1_worker::*, member_inputs::load_member_inputs,
        member_runs::*, theme_runs::*,
    },
    domain::{
        member_request::MemberRunRequest, member_rules::MemberRules, theme_result::ThemeRunRequest,
    },
};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
async fn call(
    app: &axum::Router,
    method: &str,
    url: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(url)
        .header("content-type", "application/json")
        .body(
            body.map(|b| Body::from(b.to_string()))
                .unwrap_or_else(Body::empty),
        )
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert!(response.headers().contains_key("x-request-id"));
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}
#[sqlx::test]
async fn member_api_checks_context_pages_filters_sources_and_cancel(pool: PgPool) {
    let (store, sources, r) = fixture::fixture_with_news(
        &pool,
        Some("000001.SZ签订订单；000002.SZ签订订单；000003.SZ签订订单"),
    )
    .await;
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
    let context = json!({"as_of":report.as_of,"mode":report.mode,"input_manifest_id":report.input_manifest_id});
    let theme: ThemeRunRequest = serde_json::from_value(
        json!({"intent_key":"synthetic-api-theme","report_id":report.id,"context":context}),
    )
    .unwrap();
    let projected = project_theme(&store, &theme).await.unwrap();
    let theme_id = projected
        .observations
        .iter()
        .find(|o| {
            projected
                .links
                .iter()
                .filter(|l| l.theme_id == o.theme_id)
                .count()
                >= 3
        })
        .unwrap()
        .theme_id
        .clone();
    let evidence = store.create_theme_job(&theme).await.unwrap();
    let lease = store.claim_m1(Some(evidence.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let app = router(store.clone());
    let (status, rules) = call(&app, "GET", "/members/rules", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        rules["rule_hash"],
        MemberRules::baseline().content_hash().unwrap()
    );
    let body = json!({"intent_key":"synthetic-api-members","evidence_run_id":evidence.id,"theme_id":theme_id,"freeze_report_id":report.id,"evaluation_report_id":report.id,"evaluation_context":context,"rules":rules["rules"],"numeric_environment":rules["numeric_environment"]});
    let request: MemberRunRequest = serde_json::from_value(body.clone()).unwrap();
    let (status, created) = call(&app, "POST", "/members/jobs", Some(body.clone())).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{created}");
    assert!(created["run_id"].is_null());
    for private in [
        "generation",
        "owner_token",
        "lease_until",
        "request_payload",
    ] {
        assert!(created.get(private).is_none());
    }
    let id = created["job_id"].as_str().unwrap();
    let uuid = id.parse().unwrap();
    assert_eq!(
        call(&app, "POST", "/members/jobs", Some(body.clone()))
            .await
            .1["job_id"],
        id
    );
    let mut bad = body.clone();
    bad["unknown"] = true.into();
    assert_eq!(
        call(&app, "POST", "/members/jobs", Some(bad)).await.0,
        StatusCode::BAD_REQUEST
    );
    let mut wrong = body.clone();
    wrong["evaluation_context"]["mode"] = "strict_live".into();
    assert_eq!(
        call(&app, "POST", "/members/jobs", Some(wrong)).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let mut conflict = body.clone();
    conflict["retry"] = serde_json::to_value(&request.retry).unwrap();
    conflict["retry"]["max_attempts"] = 4.into();
    assert_eq!(
        call(&app, "POST", "/members/jobs", Some(conflict)).await.0,
        StatusCode::CONFLICT
    );
    let query = format!(
        "as_of={}&mode=exploratory&input_manifest_id={}",
        report.as_of.to_rfc3339().replace('+', "%2B"),
        report.input_manifest_id
    );
    let base = format!("/members/runs/{id}");
    assert_eq!(
        call(&app, "GET", &format!("{base}?{query}"), None).await.0,
        StatusCode::NOT_FOUND
    );
    let prepared = project_members(
        &request,
        &load_member_inputs(&store, &request).await.unwrap(),
        || None,
    )
    .unwrap();
    store
        .start_member_run(uuid, &prepared.output)
        .await
        .unwrap();
    for suffix in ["", "/securities", "/pool"] {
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
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result.get("prepared_hash").is_none());
    assert_eq!(result["frozen_context"]["evidence_context"], context);
    assert_eq!(result["frozen_context"]["freeze_context"], context);
    assert_eq!(
        result["frozen_context"]["window"]["status"],
        "waiting_window"
    );
    assert_eq!(result["summary"]["counts"]["discovery"], 3);
    assert_eq!(
        call(&app, "GET", &base, None).await.0,
        StatusCode::BAD_REQUEST
    );
    for wrong in [
        query.replace("exploratory", "historical_public"),
        query.replace(
            &report.input_manifest_id.to_string(),
            &uuid::Uuid::new_v4().to_string(),
        ),
        query.replace("2026-10-08", "2026-10-09"),
    ] {
        assert_eq!(
            call(&app, "GET", &format!("{base}?{wrong}"), None).await.0,
            StatusCode::CONFLICT
        );
    }
    let mut saved_cursor = String::new();
    for (collection, field) in [("securities", "member"), ("pool", "security")] {
        let mut codes = Vec::new();
        let mut cursor = None::<String>;
        loop {
            let url = format!(
                "{base}/{collection}?{query}&limit=1{}",
                cursor
                    .as_ref()
                    .map(|c| format!("&cursor={c}"))
                    .unwrap_or_default()
            );
            let (status, page) = call(&app, "GET", &url, None).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            assert_eq!(page["content_hash"], result["content_hash"]);
            for item in page["items"].as_array().unwrap() {
                assert!(item["value"]["recorded_at"].is_string());
                codes.push(
                    item["value"][field]["security_id"]
                        .as_str()
                        .unwrap()
                        .to_owned(),
                );
                if collection == "pool" {
                    assert!(
                        !item["value"][field]["discovery_link_ids"]
                            .as_array()
                            .unwrap()
                            .is_empty()
                    );
                }
            }
            cursor = page["next_cursor"].as_str().map(str::to_owned);
            if collection == "securities" && saved_cursor.is_empty() {
                saved_cursor = cursor.clone().unwrap();
            }
            if cursor.is_none() {
                break;
            }
            assert!(codes.len() <= 3, "bounded complete traversal");
        }
        assert_eq!(codes, ["000001.SZ", "000002.SZ", "000003.SZ"]);
    }
    for suffix in [
        format!("pool?{query}&cursor={saved_cursor}"),
        format!("securities?{query}&membership=core&cursor={saved_cursor}"),
        format!("securities?{query}&security_id=000001.SZ&cursor={saved_cursor}"),
    ] {
        assert_eq!(
            call(&app, "GET", &format!("{base}/{suffix}"), None).await.0,
            StatusCode::CONFLICT
        );
    }
    for bad in [
        "limit=0",
        "limit=21",
        "membership=leader",
        "security_id=invalid",
        "cursor=broken",
        "unknown=true",
    ] {
        assert_eq!(
            call(
                &app,
                "GET",
                &format!("{base}/securities?{query}&{bad}"),
                None
            )
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("{base}/pool?{query}&membership=core"),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    for role in ["core", "responsive", "candidate"] {
        let (status, page) = call(
            &app,
            "GET",
            &format!("{base}/securities?{query}&membership={role}"),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let expected = prepared
            .rows
            .members
            .iter()
            .filter(|m| serde_json::to_value(m.membership).unwrap() == role)
            .map(|m| m.security_id.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            page["items"]
                .as_array()
                .unwrap()
                .iter()
                .map(|i| i["value"]["member"]["security_id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            expected
        );
    }
    let (_, single) = call(
        &app,
        "GET",
        &format!("{base}/securities?{query}&security_id=000002.SZ"),
        None,
    )
    .await;
    assert_eq!(single["items"].as_array().unwrap().len(), 1);
    let (_, empty) = call(
        &app,
        "GET",
        &format!("{base}/pool?{query}&security_id=000099.SZ"),
        None,
    )
    .await;
    assert_eq!(empty["items"], json!([]));
    assert!(empty["next_cursor"].is_null());
    assert_eq!(
        call(&app, "GET", &format!("/members/jobs/{id}"), None)
            .await
            .1["run_id"],
        id
    );
    for foreign in [report.id, evidence.id] {
        for (method, suffix) in [("GET", ""), ("POST", "/cancel")] {
            assert_eq!(
                call(
                    &app,
                    method,
                    &format!("/members/jobs/{foreign}{suffix}"),
                    None
                )
                .await
                .0,
                StatusCode::NOT_FOUND
            );
        }
        assert_eq!(store.m1_job(foreign).await.unwrap().state, "succeeded");
    }
    let mut repeat = request.clone();
    repeat.intent_key = "synthetic-api-repeat".into();
    let second = store.create_member_job(&repeat).await.unwrap();
    let lease = store.claim_m1(Some(second.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
        .await
        .unwrap();
    assert_eq!(
        call(
            &app,
            "GET",
            &format!(
                "/members/runs/{}/securities?{query}&cursor={saved_cursor}",
                second.id
            ),
            None
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    repeat.intent_key = "synthetic-api-cancel".into();
    let cancelled = store.create_member_job(&repeat).await.unwrap();
    let (status, cancelled) = call(
        &app,
        "POST",
        &format!("/members/jobs/{}/cancel", cancelled.id),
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
