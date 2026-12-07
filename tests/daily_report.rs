#[path = "common/m1.rs"]
mod fixture;
use dx::{
    application::{daily_report::*, m1_worker::*, market_discovery::*, news_discovery::*},
    domain::{daily_report::*, m1_job::*},
};
use sqlx::PgPool;
#[sqlx::test]
async fn daily_report_retains_all_outcomes_and_frozen_repeat(pool: PgPool) {
    let (store, sources, request) = fixture::fixture(&pool).await;
    let job = store.create_report_job(&request).await.unwrap();
    assert_eq!(store.create_report_job(&request).await.unwrap().id, job.id);
    let mut conflicting = request.clone();
    conflicting.market_rules.amount_ratio_cutoff = "3".into();
    assert_eq!(
        store
            .create_report_job(&conflicting)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    let done = run_m1_owned(&store, &sources, lease, stop).await.unwrap();
    assert_eq!((done.state.as_str(), done.checkpoint), ("succeeded", 3));
    let report = store.sealed_report(job.id).await.unwrap();
    assert_eq!(report.summary.overall_status, "partial");
    assert_eq!(report.summary.research_eligibility.status, "blocked");
    let counts = &report.summary.counts;
    assert_eq!(
        (
            counts.source_news_articles,
            counts.news_candidates,
            counts.securities
        ),
        (5, 5, 20)
    );
    assert_eq!(counts.news_response_counts["not_evaluable_no_mapping"], 2);
    assert_eq!(counts.news_response_counts["anomaly_observed"], 1);
    assert_eq!(counts.news_response_counts["no_registered_anomaly"], 1);
    assert_eq!(counts.news_response_counts["partially_evaluated"], 1);
    assert_eq!(counts.return_statuses["missing_adjustment_factor"], 1);
    assert_eq!(report.summary.data_quality.reasons, vec!["news_rejected:1"]);
    let mut news = store.news_result(report.news_run_id).await.unwrap();
    let market = store.market_result(report.market_run_id).await.unwrap();
    news.similarities.status = "comparison_budget_exceeded".into();
    let quality = store
        .report_input_quality(request.input_manifest_id)
        .await
        .unwrap();
    let (partial, _) = summarize(
        &request,
        &report.summary.input_content_hash,
        &quality,
        &news,
        &market,
    )
    .unwrap();
    assert_eq!(partial.news_status.status, "partial");
    assert_eq!(
        partial.news_status.reasons,
        vec!["similarity_comparison_budget_exceeded"]
    );
    let context = ReportReadContext {
        as_of: request.as_of,
        mode: request.mode,
        input_manifest_id: request.input_manifest_id,
    };
    context.validate_report(&report).unwrap();
    let mut wrong = context.clone();
    wrong.as_of += chrono::Duration::seconds(1);
    assert!(wrong.validate_report(&report).is_err());
    // Later source evidence is excluded by frozen primary-key membership.
    sqlx::query("INSERT INTO news_article VALUES('late','synthetic','late','2026-10-08 01:00Z','000001.SZ 新订单','000001.SZ 新订单',NULL)").execute(&pool).await.unwrap();
    let repeated = store
        .create_report_job(&DailyReportRequest {
            intent_key: "repeat-independent".into(),
            ..request
        })
        .await
        .unwrap();
    let lease = store.claim_m1(Some(repeated.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &sources, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    assert_eq!(
        store.sealed_report(repeated.id).await.unwrap().content_hash,
        report.content_hash
    );
    assert_eq!(
        store.sealed_report(job.id).await.unwrap().content_hash,
        report.content_hash
    );
    for sql in [
        "DELETE FROM candidate_report",
        "UPDATE report_news_context SET response_status='hidden'",
        "UPDATE candidate_report_intent SET business_hash='changed'",
    ] {
        assert!(sqlx::query(sql).execute(&pool).await.is_err());
    }
}
#[sqlx::test]
async fn stale_owner_and_cancel_cannot_seal_components(pool: PgPool) {
    let (store, sources, request) = fixture::fixture(&pool).await;
    let job = store.create_report_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (run, similarities) = prepare_news(&store, &sources, request.news_request(job.id))
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let next = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    assert_eq!(
        store
            .commit_m1(
                &lease,
                M1Commit::NewsRun {
                    id: run.id,
                    similarities: similarities.clone()
                }
            )
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert!(
        !sqlx::query_scalar::<_, bool>("SELECT sealed FROM news_discovery_run WHERE id=$1")
            .bind(run.id)
            .fetch_one(&pool)
            .await
            .unwrap()
    );
    let committed = store
        .commit_m1(
            &next,
            M1Commit::NewsRun {
                id: run.id,
                similarities,
            },
        )
        .await
        .unwrap();
    assert_eq!(committed.checkpoint, 1);
    let next = M1Lease {
        job: committed,
        ..next
    };
    let (market, output) = prepare_market(&store, &sources, request.market_request(job.id))
        .await
        .unwrap();
    store.cancel_m1(job.id).await.unwrap();
    assert_eq!(
        store
            .commit_m1(
                &next,
                M1Commit::MarketRun {
                    id: market.id,
                    output: Box::new(output)
                }
            )
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert!(
        !sqlx::query_scalar::<_, bool>("SELECT sealed FROM market_discovery_run WHERE id=$1")
            .bind(market.id)
            .fetch_one(&pool)
            .await
            .unwrap()
    );
    assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 1);
    assert!(store.sealed_report(job.id).await.is_err());
}
#[sqlx::test]
async fn changed_source_fails_without_empty_success(pool: PgPool) {
    let (store, sources, request) = fixture::fixture(&pool).await;
    let job = store.create_report_job(&request).await.unwrap();
    sqlx::query("UPDATE news_article SET content='changed' WHERE public_id='normal'")
        .execute(&pool)
        .await
        .unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    let failed = run_m1_owned(&store, &sources, lease, stop).await.unwrap();
    assert_eq!(failed.state, "failed");
    assert_eq!(failed.checkpoint, 0);
    assert_eq!(failed.last_error.as_deref(), Some("source_changed"));
    assert!(store.sealed_report(job.id).await.is_err());
}

#[sqlx::test]
async fn market_source_failure_preserves_committed_news_and_empty_input_is_explicit(pool: PgPool) {
    use dx::application::direct_inputs::{DirectInputRepository, DirectSource, persist_unit};
    let (store, sources, request) = fixture::fixture(&pool).await;
    let job = store.create_report_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (news, similarities) = prepare_news(&store, &sources, request.news_request(job.id))
        .await
        .unwrap();
    let next = store
        .commit_m1(
            &lease,
            M1Commit::NewsRun {
                id: news.id,
                similarities,
            },
        )
        .await
        .unwrap();
    sqlx::query("UPDATE stock_daily SET close=close+0.01 WHERE code='000001.SZ'")
        .execute(&pool)
        .await
        .unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    let failed = run_m1_owned(&store, &sources, M1Lease { job: next, ..lease }, stop)
        .await
        .unwrap();
    assert_eq!(
        (
            failed.state.as_str(),
            failed.checkpoint,
            failed.last_error.as_deref()
        ),
        ("failed", 1, Some("source_changed"))
    );
    assert!(store.news_result(news.id).await.unwrap().run.sealed);
    assert!(store.sealed_report(job.id).await.is_err());
    // Known-empty windows are sealed explicitly; a source error never reaches this state.
    sqlx::raw_sql("TRUNCATE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    let plan = store
        .manifest(request.input_manifest_id)
        .await
        .unwrap()
        .plan;
    let input = store
        .create_manifest("empty-report-input", &plan)
        .await
        .unwrap();
    for (i, scope) in plan.units.iter().enumerate() {
        let read = sources.capture(scope).await.unwrap();
        persist_unit(&store, input.id, i, &read).await.unwrap();
    }
    store.seal_manifest(input.id).await.unwrap();
    let empty = store
        .create_report_job(&DailyReportRequest {
            intent_key: "empty-report".into(),
            input_manifest_id: input.id,
            ..request
        })
        .await
        .unwrap();
    let lease = store.claim_m1(Some(empty.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &sources, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let report = store.sealed_report(empty.id).await.unwrap();
    assert_eq!(
        (
            report.summary.counts.source_news_articles,
            report.summary.counts.news_candidates,
            report.summary.counts.securities
        ),
        (0, 0, 0)
    );
    assert_eq!(report.summary.graph_status.status, "partial");
    assert_eq!(
        report.summary.graph_status.reasons,
        vec!["no_qualified_return_universe"]
    );
}
