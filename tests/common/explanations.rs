#![allow(dead_code)]
#[path = "m1.rs"]
mod m1;
use dx::{
    application::{
        daily_report::ReportRepository, m1_worker::*, member_runs::MemberRepository, theme_runs::*,
    },
    domain::{
        explanation_request::{ExplanationRequest, ExplanationRules},
        member_request::MemberRunRequest,
        theme_result::ThemeRunRequest,
    },
    infrastructure::facts::PgStore,
};
use serde_json::json;
use sqlx::PgPool;
pub async fn fixture(pool: &PgPool, article: Option<&str>) -> (PgStore, ExplanationRequest) {
    let (store, sources, r) = m1::fixture_with_news(pool, article).await;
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
    let context = json!({"as_of":report.as_of,"mode":report.mode,"input_manifest_id":report.input_manifest_id});
    let request: ThemeRunRequest = serde_json::from_value(
        json!({"intent_key":"synthetic-explanation","report_id":report.id,"context":context}),
    )
    .unwrap();
    let job = store.create_theme_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let request=serde_json::from_value(json!({"report_id":report.id,"context":context,"security_id":"000001.SZ","evidence_run_ids":[job.id],"member_run_ids":[],"rule_version":ExplanationRules::baseline().version})).unwrap();
    (store, request)
}
pub async fn with_member(store: &PgStore, request: &mut ExplanationRequest, theme: &str) {
    let member:MemberRunRequest=serde_json::from_value(json!({"intent_key":"synthetic-explanation-member","evidence_run_id":request.evidence_run_ids[0],"theme_id":theme,"freeze_report_id":request.report_id,"evaluation_report_id":request.report_id,"evaluation_context":request.context,"rules":dx::domain::member_rules::MemberRules::baseline(),"numeric_environment":env!("DX_NUMERIC_ENV")})).unwrap();
    let job = store.create_member_job(&member).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    request.member_run_ids.push(job.id);
}
pub async fn snapshot(pool: &PgPool) -> serde_json::Value {
    sqlx::query_scalar("SELECT jsonb_build_object('jobs',(SELECT count(*) FROM m1_job),'reports',(SELECT jsonb_agg(content_hash ORDER BY id) FROM candidate_report),'evidence',(SELECT jsonb_agg(content_hash ORDER BY id) FROM theme_evidence_run),'members',(SELECT jsonb_agg(content_hash ORDER BY id) FROM theme_member_run),'links',(SELECT count(*) FROM theme_link))").fetch_one(pool).await.unwrap()
}
