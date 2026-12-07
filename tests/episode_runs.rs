//! Synthetic source integration: real SQL, leases and frozen daily M1/M2 products.
#[path = "common/comparison_body_queries.rs"]
mod comparison_body_queries;
#[path = "common/comparison_cli.rs"]
mod comparison_cli;
#[path = "common/comparison_cli_reads.rs"]
mod comparison_cli_reads;
#[path = "common/comparison_cohorts.rs"]
mod comparison_cohorts;
#[path = "common/comparison_detection.rs"]
mod comparison_detection;
#[path = "common/comparison_feature_range.rs"]
mod comparison_feature_range;
#[path = "common/comparison_feature_sources.rs"]
mod comparison_feature_sources;
#[path = "common/comparison_frozen_inputs.rs"]
mod comparison_frozen_inputs;
#[path = "common/comparison_group_sources.rs"]
mod comparison_group_sources;
#[path = "common/comparison_http.rs"]
mod comparison_http;
#[path = "common/comparison_http_reads.rs"]
mod comparison_http_reads;
#[path = "common/comparison_linear_preparation.rs"]
mod comparison_linear_preparation;
#[path = "common/comparison_link_sources.rs"]
mod comparison_link_sources;
#[path = "common/comparison_market_sources.rs"]
mod comparison_market_sources;
#[path = "common/comparison_member_sources.rs"]
mod comparison_member_sources;
#[path = "common/comparison_model_persistence.rs"]
mod comparison_model_persistence;
#[path = "common/comparison_model_publication.rs"]
mod comparison_model_publication;
#[path = "common/comparison_model_restoration.rs"]
mod comparison_model_restoration;
#[path = "common/comparison_model_storage.rs"]
mod comparison_model_storage;
#[path = "common/comparison_news_sources.rs"]
mod comparison_news_sources;
#[path = "common/comparison_page_queries.rs"]
mod comparison_page_queries;
#[path = "common/comparison_pages.rs"]
mod comparison_pages;
#[path = "common/comparison_prediction_persistence.rs"]
mod comparison_prediction_persistence;
#[path = "common/comparison_prediction_preparation.rs"]
mod comparison_prediction_preparation;
#[path = "common/comparison_prediction_publication.rs"]
mod comparison_prediction_publication;
#[path = "common/comparison_price_sources.rs"]
mod comparison_price_sources;
#[path = "common/comparison_queries.rs"]
mod comparison_queries;
#[path = "common/comparison_registration.rs"]
mod comparison_registration;
#[path = "common/comparison_report_export.rs"]
mod comparison_report_export;
#[path = "common/comparison_report_input.rs"]
mod comparison_report_input;
#[path = "common/comparison_report_render.rs"]
mod comparison_report_render;
#[path = "common/comparison_request.rs"]
mod comparison_request;
#[path = "common/comparison_responses.rs"]
mod comparison_responses;
#[path = "common/comparison_samples.rs"]
mod comparison_samples;
#[path = "common/comparison_state_sources.rs"]
mod comparison_state_sources;
#[path = "common/comparison_statistics_persistence.rs"]
mod comparison_statistics_persistence;
#[path = "common/comparison_statistics_preparation.rs"]
mod comparison_statistics_preparation;
#[path = "common/comparison_statistics_restoration.rs"]
mod comparison_statistics_restoration;
#[path = "common/comparison_storage_budget.rs"]
mod comparison_storage_budget;
#[path = "common/comparison_summary_persistence.rs"]
mod comparison_summary_persistence;
#[path = "common/comparison_summary_preparation.rs"]
mod comparison_summary_preparation;
#[path = "common/comparison_summary_storage.rs"]
mod comparison_summary_storage;
#[path = "common/comparison_training.rs"]
mod comparison_training;
#[path = "common/comparison_tuning_preparation.rs"]
mod comparison_tuning_preparation;
#[path = "common/comparison_work_plan.rs"]
mod comparison_work_plan;
#[path = "common/comparison_worker.rs"]
mod comparison_worker;
#[path = "common/comparison_worker_numeric.rs"]
mod comparison_worker_numeric;
#[path = "common/history_capacity.rs"]
mod history_capacity;
#[path = "common/history_compatibility.rs"]
mod history_compatibility;
#[path = "common/history_interfaces.rs"]
mod history_interfaces;
#[path = "common/history_ownership.rs"]
mod history_ownership;
#[path = "common/history_plan_guards.rs"]
mod history_plan_guards;
#[path = "common/history_queries.rs"]
mod history_queries;
#[path = "common/history_recovery.rs"]
mod history_recovery;
#[path = "common/history_reports.rs"]
mod history_reports;
#[path = "common/history_sources.rs"]
mod history_sources;
#[path = "common/history_storage.rs"]
mod history_storage;
#[path = "common/history_worker.rs"]
mod history_worker;
#[path = "common/m1.rs"]
mod m1;
#[path = "common/outcome_interfaces.rs"]
mod outcome_interfaces;
#[path = "common/outcome_sources.rs"]
mod outcome_sources;
#[path = "common/outcome_storage.rs"]
mod outcome_storage;
#[path = "common/research_capability_sources.rs"]
mod research_capability_sources;
#[path = "common/research_cli.rs"]
mod research_cli;
#[path = "common/research_groups.rs"]
mod research_groups;
#[path = "common/research_http.rs"]
mod research_http;
#[path = "common/research_lineage.rs"]
mod research_lineage;
#[path = "common/research_links.rs"]
mod research_links;
#[path = "common/research_market.rs"]
mod research_market;
#[path = "common/research_member_evidence.rs"]
mod research_member_evidence;
#[path = "common/research_member_facts.rs"]
mod research_member_facts;
#[path = "common/research_member_market.rs"]
mod research_member_market;
#[path = "common/research_member_response.rs"]
mod research_member_response;
#[path = "common/research_members.rs"]
mod research_members;
#[path = "common/research_news.rs"]
mod research_news;
#[path = "common/research_outcomes.rs"]
mod research_outcomes;
#[path = "common/research_pages.rs"]
mod research_pages;
#[path = "common/research_persistence.rs"]
mod research_persistence;
#[path = "common/research_queries.rs"]
mod research_queries;
#[path = "common/research_registration.rs"]
mod research_registration;
#[path = "common/research_report_export.rs"]
mod research_report_export;
#[path = "common/research_report_render.rs"]
mod research_report_render;
#[path = "common/research_samples.rs"]
mod research_samples;
#[path = "common/research_source_index.rs"]
mod research_source_index;
#[path = "common/research_sources.rs"]
mod research_sources;
#[path = "common/research_state_episodes.rs"]
mod research_state_episodes;
#[path = "common/research_state_evidence.rs"]
mod research_state_evidence;
#[path = "common/research_state_market.rs"]
mod research_state_market;
#[path = "common/research_state_members.rs"]
mod research_state_members;
#[path = "common/research_states.rs"]
mod research_states;
#[path = "common/research_worker.rs"]
mod research_worker;
#[path = "common/state_interfaces.rs"]
mod state_interfaces;
#[path = "common/validation_agreement.rs"]
mod validation_agreement;
#[path = "common/validation_attribution.rs"]
mod validation_attribution;
#[path = "common/validation_attribution_candidates.rs"]
mod validation_attribution_candidates;
#[path = "common/validation_attribution_input.rs"]
mod validation_attribution_input;
#[path = "common/validation_comparison_original.rs"]
mod validation_comparison_original;
#[path = "common/validation_dependencies.rs"]
mod validation_dependencies;
#[path = "common/validation_dependency_cohorts.rs"]
mod validation_dependency_cohorts;
#[path = "common/validation_dependency_graph.rs"]
mod validation_dependency_graph;
#[path = "common/validation_dependency_inputs.rs"]
mod validation_dependency_inputs;
#[path = "common/validation_dependency_inventory.rs"]
mod validation_dependency_inventory;
#[path = "common/validation_dependency_preparation.rs"]
mod validation_dependency_preparation;
#[path = "common/validation_dependency_projection.rs"]
mod validation_dependency_projection;
#[path = "common/validation_discovery.rs"]
mod validation_discovery;
#[path = "common/validation_evaluation.rs"]
mod validation_evaluation;
#[path = "common/validation_evaluation_storage.rs"]
mod validation_evaluation_storage;
#[path = "common/validation_history_children.rs"]
mod validation_history_children;
#[path = "common/validation_history_complete.rs"]
mod validation_history_complete;
#[path = "common/validation_history_gaps.rs"]
mod validation_history_gaps;
#[path = "common/validation_input_preparation.rs"]
mod validation_input_preparation;
#[path = "common/validation_input_reads.rs"]
mod validation_input_reads;
#[path = "common/validation_input_recovery_faults.rs"]
mod validation_input_recovery_faults;
#[path = "common/validation_input_recovery_interruptions.rs"]
mod validation_input_recovery_interruptions;
#[path = "common/validation_input_restoration.rs"]
mod validation_input_restoration;
#[path = "common/validation_market_days.rs"]
mod validation_market_days;
#[path = "common/validation_matrix_population.rs"]
mod validation_matrix_population;
#[path = "common/validation_planning_failure.rs"]
mod validation_planning_failure;
#[path = "common/validation_planning_inventory.rs"]
mod validation_planning_inventory;
#[path = "common/validation_preparation_storage.rs"]
mod validation_preparation_storage;
#[path = "common/validation_registered_sources.rs"]
mod validation_registered_sources;
#[path = "common/validation_release_calibrations.rs"]
mod validation_release_calibrations;
#[path = "common/validation_release_context.rs"]
mod validation_release_context;
#[path = "common/validation_release_matrix.rs"]
mod validation_release_matrix;
#[path = "common/validation_release_requirements.rs"]
mod validation_release_requirements;
#[path = "common/validation_release_source.rs"]
mod validation_release_source;
#[path = "common/validation_release_sources.rs"]
mod validation_release_sources;
#[path = "common/validation_retrospective_sources.rs"]
mod validation_retrospective_sources;
#[path = "common/validation_rolling_audit.rs"]
mod validation_rolling_audit;
#[path = "common/validation_rolling_labels.rs"]
mod validation_rolling_labels;
#[path = "common/validation_schema.rs"]
mod validation_schema;
#[path = "common/validation_sensitivity.rs"]
mod validation_sensitivity;
#[path = "common/validation_sensitivity_scenarios.rs"]
mod validation_sensitivity_scenarios;
#[path = "common/validation_sensitivity_source.rs"]
mod validation_sensitivity_source;
#[path = "common/validation_statistics_recovery.rs"]
mod validation_statistics_recovery;
#[path = "common/validation_statistics_registration.rs"]
mod validation_statistics_registration;
#[path = "common/validation_statistics_storage.rs"]
mod validation_statistics_storage;
#[path = "common/validation_strata_inventory.rs"]
mod validation_strata_inventory;
#[path = "common/validation_strata_population.rs"]
mod validation_strata_population;
#[path = "common/validation_stratification.rs"]
mod validation_stratification;
#[path = "common/validation_threshold.rs"]
mod validation_threshold;
#[path = "common/validation_threshold_statistics.rs"]
mod validation_threshold_statistics;
#[path = "common/validation_threshold_units.rs"]
mod validation_threshold_units;
use dx::application::state_runs::*;
use dx::domain::state_request::{StatePreviousRequest, StateRunRequest, StateSourceRequest};
use dx::{
    application::{
        daily_report::ReportRepository, direct_inputs::*, episode_runs::*, m1_worker::*,
        news_discovery::NewsRepository, theme_runs::*,
    },
    domain::{
        daily_report::*,
        direct_inputs::*,
        episode_contract::EpisodeTransition,
        episode_request::EpisodeRunRequest,
        episode_tracking::EpisodeStep,
        m1_job::{M1Commit, M1Lease},
        news_input::NewsReadRequest,
        news_result::EventRelationRequest,
        policy::content_hash,
        source_read::DailyReadRequest,
        theme_result::ThemeRunRequest,
    },
    infrastructure::{direct_sources::DirectSources, facts::PgStore},
};
use sqlx::PgPool;
use tokio::sync::watch;
use uuid::Uuid;

async fn state_fixture(
    pool: &PgPool,
) -> (PgStore, DirectSources, DailyReportRequest, StateRunRequest) {
    let (store, sources, base) = m1::fixture(pool).await;
    let root_request = source(&store, &sources, &base, "state-root").await;
    let root_job = store.create_episode_job(&root_request).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, root_job.id).await;
    let root = store.episode_step(root_job.id).await.unwrap();
    let episode = root
        .snapshots
        .iter()
        .find(|s| s.observation.members == ["000001.SZ"])
        .unwrap()
        .episode_id
        .clone();
    let mut next = next_day(pool, &store, &sources, &base, 1, true).await;
    next.previous_run_id = Some(root_job.id);
    let next_job = store.create_episode_job(&next).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, next_job.id).await;
    let request:StateRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"state-window","episode_id":episode,"sources":[{"episode_run_id":root_job.id,"as_of":root_request.context.as_of,"member_run_id":null},{"episode_run_id":next_job.id,"as_of":next.context.as_of,"member_run_id":null}],"prior_member_run_id":null,"previous":null})).unwrap();
    (store, sources, base, request)
}

fn state_commit(id: Uuid, output: &dx::domain::state_tracking::StateResult) -> M1Commit {
    M1Commit::StateRun {
        id,
        output: Box::new(output.clone()),
    }
}

#[sqlx::test]
async fn state_runs_sql_rejects_episode_identity_outside_selected_branch(pool: PgPool) {
    let (store, _, _, request) = state_fixture(&pool).await;
    let job = store.create_state_job(&request).await.unwrap();
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) SELECT $2,kind,'state-false-identity',request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at FROM m1_job WHERE id=$1").bind(job.id).bind(id).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO theme_state_intent(job_id,episode_id,prior_member_run_id,previous_run_id,previous_as_of,business_hash,payload,frozen_input,input_hash) SELECT $2,repeat('a',64),prior_member_run_id,previous_run_id,previous_as_of,business_hash,jsonb_set(payload,'{episode_id}',to_jsonb(repeat('a',64))),jsonb_set(frozen_input,'{input,episode_id}',to_jsonb(repeat('a',64))),input_hash FROM theme_state_intent WHERE job_id=$1").bind(job.id).bind(id).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO theme_state_source(job_id,ordinal,episode_run_id,report_id,member_run_id,as_of,episode_hash,report_hash,member_hash) SELECT $2,ordinal,episode_run_id,report_id,member_run_id,as_of,episode_hash,report_hash,member_hash FROM theme_state_source WHERE job_id=$1").bind(job.id).bind(id).execute(&mut *tx).await.unwrap();
    let error = tx.commit().await.unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    assert!(store.m1_job(id).await.is_err());
}

#[sqlx::test]
async fn state_runs_worker_seals_repeatably_and_preserves_immutable_sources(pool: PgPool) {
    let (store, _, _, request) = state_fixture(&pool).await;
    let (a, b) = tokio::join!(
        store.create_state_job(&request),
        store.create_state_job(&request)
    );
    let job = a.unwrap();
    assert_eq!(job.id, b.unwrap().id);
    finish(&store, &FrozenEvidenceOnly, job.id).await;
    let result = store.state_result(job.id).await.unwrap();
    assert_eq!(result.snapshots.len(), 2);
    let as_of = request.sources.last().unwrap().as_of;
    assert!(read_state(&store, job.id, as_of).await.unwrap().sealed);
    assert_eq!(
        read_state(&store, job.id, as_of + chrono::Duration::seconds(1))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let mut duplicate = request.clone();
    duplicate.intent_key = "state-window-repeat".into();
    let again = store.create_state_job(&duplicate).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, again.id).await;
    assert_eq!(
        result.content_hash,
        store.state_result(again.id).await.unwrap().content_hash
    );
    let mut conflict = request.clone();
    conflict.episode_id = "f".repeat(64);
    assert_eq!(
        store.create_state_job(&conflict).await.unwrap_err().code(),
        "context_conflict"
    );
    for sql in [
        "UPDATE theme_state_intent SET input_hash=repeat('a',64) WHERE job_id=$1",
        "DELETE FROM theme_state_source WHERE job_id=$1",
        "UPDATE theme_state_snapshot SET state='inactive' WHERE run_id=$1",
        "UPDATE theme_state_run SET content_hash=repeat('a',64) WHERE id=$1",
    ] {
        assert!(
            sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
                .bind(job.id)
                .execute(&pool)
                .await
                .is_err()
        );
    }
    assert_eq!(
        store.state_result(job.id).await.unwrap().content_hash,
        result.content_hash
    );
    // A new SQL intent with no source rows must fail at commit, not remain an orphan.
    let mut tx = pool.begin().await.unwrap();
    let id = Uuid::new_v4();
    sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) SELECT $2,kind,'state-incomplete-sql',request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at FROM m1_job WHERE id=$1").bind(job.id).bind(id).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO theme_state_intent(job_id,episode_id,prior_member_run_id,previous_run_id,previous_as_of,business_hash,payload,frozen_input,input_hash) SELECT $2,episode_id,prior_member_run_id,previous_run_id,previous_as_of,business_hash,payload,frozen_input,input_hash FROM theme_state_intent WHERE job_id=$1").bind(job.id).bind(id).execute(&mut *tx).await.unwrap();
    assert!(tx.commit().await.is_err());
    assert!(store.m1_job(id).await.is_err());
    // Retry resolves the registered intent even if upstream raw tables disappear.
    sqlx::raw_sql("DROP TABLE stock_daily; DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(store.create_state_job(&request).await.unwrap().id, job.id);
}

#[sqlx::test]
async fn state_runs_incomplete_staging_rolls_back_and_stale_owner_cannot_publish(pool: PgPool) {
    let (store, _, _, request) = state_fixture(&pool).await;
    let job = store.create_state_job(&request).await.unwrap();
    let old = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = watch::channel(false);
    let output = prepare_state(&store, job.id, stop).await.unwrap();
    assert_eq!(
        read_state(&store, job.id, request.sources[1].as_of)
            .await
            .unwrap_err()
            .code(),
        "not_ready"
    );
    assert!(store.state_result(job.id).await.is_err());
    // Simulate interruption after the first immutable checkpoint, in this test DB only.
    sqlx::raw_sql("ALTER TABLE theme_state_snapshot DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM theme_state_snapshot WHERE run_id=$1 AND ordinal=1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE theme_state_snapshot ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    assert!(
        store
            .commit_m1(&old, state_commit(job.id, &output))
            .await
            .is_err()
    );
    assert!(!store.state_run(job.id).await.unwrap().sealed);
    assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 0);
    let receipts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM m1_committed_unit WHERE job_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(receipts, 0);
    let mut corrupt = output.clone();
    corrupt.snapshots[0].reasons.push("corruption".into());
    assert_eq!(
        store
            .commit_m1(&old, state_commit(job.id, &corrupt))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    assert_eq!(
        store
            .commit_m1(&old, state_commit(job.id, &output))
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    assert_eq!(
        store.state_result(job.id).await.unwrap().content_hash,
        output.content_hash
    );
    let receipt: Uuid = sqlx::query_scalar(
        "SELECT state_run_id FROM m1_committed_unit WHERE job_id=$1 AND ordinal=0",
    )
    .bind(job.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(receipt, job.id);
}

#[sqlx::test]
async fn state_runs_continue_only_from_selected_sealed_branch(pool: PgPool) {
    let (store, sources, base, request) = state_fixture(&pool).await;
    let job = store.create_state_job(&request).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, job.id).await;
    let previous = store.state_result(job.id).await.unwrap();
    let mut next = next_day(&pool, &store, &sources, &base, 2, true).await;
    next.previous_run_id = Some(request.sources[1].episode_run_id);
    let episode_job = store.create_episode_job(&next).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, episode_job.id).await;
    let mut continuation = request.clone();
    continuation.intent_key = "state-continuation".into();
    continuation.sources = vec![StateSourceRequest {
        episode_run_id: episode_job.id,
        as_of: next.context.as_of,
        member_run_id: None,
    }];
    continuation.previous = Some(StatePreviousRequest {
        run_id: job.id,
        snapshot_as_of: request.sources[1].as_of,
    });
    let mut wrong = continuation.clone();
    wrong.previous.as_mut().unwrap().snapshot_as_of = request.sources[0].as_of;
    assert!(
        store.create_state_job(&wrong).await.is_err(),
        "a snapshot from the same run but wrong source predecessor is rejected"
    );
    let next_job = store.create_state_job(&continuation).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, next_job.id).await;
    let next_output = store.state_result(next_job.id).await.unwrap();
    assert_eq!(
        next_output.snapshots[0].previous_hash.as_deref(),
        Some(previous.snapshots[1].content_hash.as_str())
    );
    assert_eq!(
        store.state_result(job.id).await.unwrap().content_hash,
        previous.content_hash
    );
}

#[sqlx::test]
async fn state_runs_shutdown_during_staging_releases_and_recovers(pool: PgPool) {
    let (store, _, _, request) = state_fixture(&pool).await;
    let job = store.create_state_job(&request).await.unwrap();
    let (_sender, stop) = watch::channel(false);
    let output = prepare_state(&store, job.id, stop).await.unwrap();
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM theme_state_run WHERE id=$1 FOR UPDATE")
        .bind(job.id)
        .fetch_one(&mut *blocker)
        .await
        .unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let worker_store = store.clone();
    let (sender, stop) = watch::channel(false);
    let worker =
        tokio::spawn(
            async move { run_m1_owned(&worker_store, &FrozenEvidenceOnly, lease, stop).await },
        );
    tokio::time::timeout(std::time::Duration::from_secs(5),async {
        loop {
            let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock' AND query LIKE 'SELECT sealed FROM theme_state_run WHERE id=$1 FOR UPDATE%')").fetch_one(&pool).await.unwrap();
            if waiting {break;} tokio::task::yield_now().await;
        }
    }).await.expect("worker reaches state staging lock");
    sender.send(true).unwrap();
    let released = tokio::time::timeout(std::time::Duration::from_secs(3), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(released.state, "queued");
    assert_eq!(released.checkpoint, 0);
    assert!(!store.state_run(job.id).await.unwrap().sealed);
    blocker.rollback().await.unwrap();
    let lease = claim_released(&store, job.id).await;
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    assert_eq!(
        store.state_result(job.id).await.unwrap().content_hash,
        output.content_hash
    );
}

async fn finish(store: &PgStore, sources: &impl DirectSource, id: Uuid) {
    let lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    let (_sender, stop) = watch::channel(false);
    let result = run_m1_owned(store, sources, lease, stop).await.unwrap();
    assert_eq!(result.state, "succeeded", "{:?}", result);
}

fn commit(id: Uuid, step: &EpisodeStep) -> M1Commit {
    M1Commit::EpisodeRun {
        id,
        output: Box::new(step.clone()),
    }
}

// A terminating heartbeat may briefly own the job lock. Production polls too;
// SKIP LOCKED returning None is not evidence that a released job disappeared.
async fn claim_released(store: &PgStore, id: Uuid) -> M1Lease {
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if let Some(lease) = store.claim_m1(Some(id)).await.unwrap() {
                return lease;
            }
            assert_eq!(store.m1_job(id).await.unwrap().state, "queued");
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("released queued episode becomes claimable")
}

async fn omit_parent_run(
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::response::IntoResponse;
    let corrupt = request.uri().path().ends_with("/relations");
    let response = next.run(request).await;
    if !corrupt || !response.status().is_success() {
        return response;
    }
    let bytes = axum::body::to_bytes(response.into_body(), 10 * 1024 * 1024)
        .await
        .unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    for item in value["items"].as_array_mut().unwrap() {
        item["value"]
            .as_object_mut()
            .unwrap()
            .remove("parent_run_id");
    }
    axum::Json(value).into_response()
}
async fn source(
    store: &PgStore,
    sources: &DirectSources,
    request: &DailyReportRequest,
    key: &str,
) -> EpisodeRunRequest {
    let job = store.create_report_job(request).await.unwrap();
    finish(store, sources, job.id).await;
    let report = store.sealed_report(job.id).await.unwrap();
    let context = ReportReadContext {
        as_of: report.as_of,
        mode: report.mode,
        input_manifest_id: report.input_manifest_id,
    };
    let request:ThemeRunRequest=serde_json::from_value(serde_json::json!({"intent_key":format!("{key}-evidence"),"report_id":report.id,"context":context})).unwrap();
    let job = store.create_theme_job(&request).await.unwrap();
    finish(store, &FrozenEvidenceOnly, job.id).await;
    serde_json::from_value(serde_json::json!({"intent_key":key,"evidence_run_id":job.id,"context":context,"previous_run_id":null})).unwrap()
}

async fn next_day(
    pool: &PgPool,
    store: &PgStore,
    sources: &DirectSources,
    base: &DailyReportRequest,
    offset: i64,
    returned: bool,
) -> EpisodeRunRequest {
    let mut request = base.clone();
    let day = base.session_date + chrono::Duration::days(offset);
    request.session_date = day;
    request.as_of = base.as_of + chrono::Duration::days(offset);
    request.intent_key = format!("synthetic-daily-{offset}");
    sqlx::query("INSERT INTO stock_daily SELECT $1::date::timestamp,code,open,high,low,close,volume,openinterest,amount,adj_factor,turnover,totalcapital,floatcapital,pe_ttm,pe,pb FROM stock_daily WHERE time=$2 ON CONFLICT DO NOTHING")
        .bind(day).bind(base.session_date.and_hms_opt(0,0,0).unwrap()).execute(pool).await.unwrap();
    if returned {
        sqlx::query("INSERT INTO news_article SELECT $1,source,$1,$2,title,content,source_url FROM news_article WHERE public_id='anomaly'")
            .bind(format!("return-{offset}")).bind(request.as_of-chrono::Duration::hours(6)).execute(pool).await.unwrap();
    }
    request.calendar.from += chrono::Duration::days(offset);
    request.calendar.to += chrono::Duration::days(offset);
    request.calendar.days = (0..81)
        .map(|i| (request.calendar.from + chrono::Duration::days(i), true))
        .collect();
    request.calendar.source_content_hash = content_hash(&request.calendar.days).unwrap();
    request.calendar.version = format!("synthetic-calendar-{offset}");
    request.calendar.observed_at = request.as_of;
    let mut units = vec![];
    let mut start = request.calendar.from;
    while start < request.calendar.to {
        let end = (start + chrono::Duration::days(7)).min(request.calendar.to);
        units.push(InputScope::Market(DailyReadRequest {
            from: start,
            to: end,
            as_of: request.as_of,
            securities: None,
        }));
        start = end;
    }
    units.push(InputScope::News(NewsReadRequest {
        from: request.as_of - chrono::Duration::days(1),
        to: request.as_of,
        as_of: request.as_of,
    }));
    let plan = InputPlan {
        version: "direct-plan-v1".into(),
        as_of: request.as_of,
        mode: request.mode,
        units,
    };
    let manifest = store
        .create_manifest(&format!("synthetic-input-{offset}"), &plan)
        .await
        .unwrap();
    for (i, scope) in plan.units.iter().enumerate() {
        let unit = sources.capture(scope).await.unwrap();
        persist_unit(store, manifest.id, i, &unit).await.unwrap();
    }
    store.seal_manifest(manifest.id).await.unwrap();
    request.input_manifest_id = manifest.id;
    source(store, sources, &request, &format!("episodes-{offset}")).await
}

#[sqlx::test]
async fn root_output_is_atomic_immutable_and_repeatable(pool: PgPool) {
    let (store, sources, base) = m1::fixture(&pool).await;
    let request = source(&store, &sources, &base, "episode-root").await;
    let (a, b) = tokio::join!(
        store.create_episode_job(&request),
        store.create_episode_job(&request)
    );
    let job = a.unwrap();
    assert_eq!(job.id, b.unwrap().id);
    assert!(store.episode_step(job.id).await.is_err());
    let mut changed = request.clone();
    changed.retry.max_attempts += 1;
    assert_eq!(
        store.create_episode_job(&changed).await.unwrap_err().code(),
        "context_conflict"
    );
    finish(&store, &FrozenEvidenceOnly, job.id).await;
    let step = store.episode_step(job.id).await.unwrap();
    assert_eq!(step.snapshots.len(), 5);
    assert!(
        step.snapshots
            .iter()
            .all(|s| s.transition == EpisodeTransition::Started)
    );
    let receipt: Uuid =
        sqlx::query_scalar("SELECT episode_run_id FROM m1_committed_unit WHERE job_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(receipt, job.id);
    assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 1);
    assert!(
        sqlx::query("DELETE FROM episode_snapshot WHERE run_id=$1")
            .bind(job.id)
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("UPDATE episode_run SET step=step WHERE id=$1")
            .bind(job.id)
            .execute(&pool)
            .await
            .is_err()
    );
    changed = request.clone();
    changed.intent_key = "independent-root".into();
    let repeat = store.create_episode_job(&changed).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, repeat.id).await;
    assert_eq!(
        store.episode_step(repeat.id).await.unwrap().content_hash,
        step.content_hash
    );
    assert_eq!(store.create_episode_job(&request).await.unwrap().id, job.id);
}

#[sqlx::test]
async fn stale_owner_cannot_publish_and_staging_survives_takeover(pool: PgPool) {
    let (store, sources, base) = m1::fixture(&pool).await;
    let request = source(&store, &sources, &base, "episode-recovery").await;
    let job = store.create_episode_job(&request).await.unwrap();
    let old = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = watch::channel(false);
    let step = prepare_episode(&store, job.id, stop).await.unwrap();
    assert!(!store.episode_run(job.id).await.unwrap().sealed);
    assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 0);
    let recorded: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT min(recorded_at) FROM episode_snapshot WHERE run_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    assert_eq!(
        store
            .commit_m1(
                &old,
                M1Commit::EpisodeRun {
                    id: job.id,
                    output: Box::new(step.clone())
                }
            )
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    assert_eq!(
        store.episode_step(job.id).await.unwrap().content_hash,
        step.content_hash
    );
    let after: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT min(recorded_at) FROM episode_snapshot WHERE run_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(recorded, after);
    assert!(store.claim_m1(Some(job.id)).await.unwrap().is_none());
}

#[sqlx::test]
async fn six_day_expiry_restart_preserves_old_chain_and_rejects_skips(pool: PgPool) {
    use dx::application::episode_queries::*;
    let (store, sources, base) = m1::fixture(&pool).await;
    let request = source(&store, &sources, &base, "episode-history").await;
    let root = store.create_episode_job(&request).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, root.id).await;
    let original = store.episode_step(root.id).await.unwrap();
    let mut previous = root.id;
    for offset in 1..=5 {
        let mut request = next_day(&pool, &store, &sources, &base, offset, offset == 5).await;
        request.previous_run_id = Some(previous);
        if offset > 1 {
            let mut skipped = request.clone();
            skipped.intent_key = "skipped-trading-day".into();
            skipped.previous_run_id = Some(root.id);
            assert_eq!(
                store.create_episode_job(&skipped).await.unwrap_err().code(),
                "context_conflict"
            );
        }
        let job = store.create_episode_job(&request).await.unwrap();
        finish(&store, &FrozenEvidenceOnly, job.id).await;
        let step = store.episode_step(job.id).await.unwrap();
        assert_eq!(step.context.sequence, offset as u32);
        let mut q = EpisodePageRequest {
            run_id: job.id,
            as_of: step.context.as_of,
            collection: EpisodeCollection::Absences,
            limit: 2,
            after: None,
        };
        let mut absences = std::collections::BTreeMap::new();
        loop {
            let page = store.episode_page(&q).await.unwrap();
            for item in page.items {
                let EpisodeItem::Absence(a) = item else {
                    panic!("absence");
                };
                assert!(absences.insert(a.episode_id.clone(), a).is_none());
            }
            q.after = page.next_cursor;
            if q.after.is_none() {
                break;
            }
        }
        assert_eq!(absences.len(), step.absences.len());
        for a in &step.absences {
            assert_eq!(
                serde_json::to_value(&absences[&a.episode_id]).unwrap(),
                serde_json::to_value(a).unwrap()
            );
        }
        if offset == 4 {
            assert!(step.absences.iter().all(|a| a.continuation_expired));
            assert_eq!(store.episode_run(job.id).await.unwrap().frontier, 0);
        }
        if offset == 5 {
            assert!(
                step.snapshots
                    .iter()
                    .any(|s| s.transition == EpisodeTransition::Restarted)
            );
            assert!(step.snapshots.iter().all(|s| {
                original
                    .snapshots
                    .iter()
                    .all(|old| old.episode_id != s.episode_id)
            }));
        }
        if offset == 5 {
            q.collection = EpisodeCollection::Relations;
            q.limit = 1;
            let relations = store.episode_page(&q).await.unwrap();
            assert_eq!(relations.items.len(), 1);
            let EpisodeItem::Relation(relation) = &relations.items[0] else {
                panic!("relation");
            };
            assert_eq!(relation.parent_run_id, root.id);
            assert_eq!(relation.transition, EpisodeTransition::Restarted);
            q.collection = EpisodeCollection::Timeline;
            q.as_of = original.context.as_of;
            q.limit = 128;
            let history = store.episode_page(&q).await.unwrap();
            assert_eq!(history.items.len(), original.snapshots.len());
            assert!(history.items.iter().all(|item|matches!(item,EpisodeItem::Snapshot(s) if s.context.as_of==original.context.as_of)));
            // Actual TCP corruption keeps counts and all snapshot parents intact but
            // omits the parent's run identity; it must never publish a report.
            let app =
                dx::api::router(store.clone()).layer(axum::middleware::from_fn(omit_parent_run));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                axum::serve(listener, app).await.unwrap();
            });
            let dir = std::env::temp_dir().join(format!("dx-episode-parent-{}", Uuid::new_v4()));
            std::fs::create_dir(&dir).unwrap();
            let path = dir.join("request.json");
            std::fs::write(&path, serde_json::to_vec(&request).unwrap()).unwrap();
            let output = dir.join("report");
            let export_dir = output.clone();
            let result = tokio::task::spawn_blocking(move || {
                std::process::Command::new("timeout")
                    .args(["30s", "bash", "scripts/episode-report.sh"])
                    .arg(path)
                    .arg(export_dir)
                    .env("DX_API_URL", url)
                    .output()
                    .unwrap()
            })
            .await
            .unwrap();
            assert!(!result.status.success());
            assert!(!output.join("summary.md").exists());
            server.abort();
            std::fs::remove_dir_all(dir).unwrap();
        }
        previous = job.id;
    }
    assert_eq!(
        store.episode_step(root.id).await.unwrap().content_hash,
        original.content_hash
    );
}

#[sqlx::test]
async fn wrong_hash_and_missing_staged_source_never_publish_or_advance(pool: PgPool) {
    let (store, sources, base) = m1::fixture(&pool).await;
    let request = source(&store, &sources, &base, "episode-incomplete").await;
    let job = store.create_episode_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = watch::channel(false);
    let step = prepare_episode(&store, job.id, stop).await.unwrap();
    let mut wrong = step.clone();
    wrong.content_hash = "e".repeat(64);
    assert_eq!(
        store
            .commit_m1(&lease, commit(job.id, &wrong))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert!(!store.episode_run(job.id).await.unwrap().sealed);
    assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 0);
    assert!(store.episode_step(job.id).await.is_err());

    let original_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM episode_source_observation WHERE run_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(original_count, 5);
    // Deliberate corruption only in SQLx's isolated synthetic test database.
    // The expected source count and all other staged rows stay unchanged.
    sqlx::raw_sql("ALTER TABLE episode_source_observation DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    let removed = sqlx::query("DELETE FROM episode_source_observation WHERE run_id=$1 AND observation_id=(SELECT min(observation_id) FROM episode_source_observation WHERE run_id=$1)")
        .bind(job.id).execute(&pool).await.unwrap().rows_affected();
    assert_eq!(removed, 1);
    sqlx::raw_sql("ALTER TABLE episode_source_observation ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .commit_m1(&lease, commit(job.id, &step))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert!(!store.episode_run(job.id).await.unwrap().sealed);
    assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 0);
    assert!(store.episode_step(job.id).await.is_err());
    let receipts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM m1_committed_unit WHERE job_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(receipts, 0);

    let input = store.episode_input(job.id).await.unwrap();
    store.stage_episode(job.id, &input, &step).await.unwrap();
    assert_eq!(
        store
            .commit_m1(&lease, commit(job.id, &step))
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    assert_eq!(
        store.episode_step(job.id).await.unwrap().content_hash,
        step.content_hash
    );
}

#[sqlx::test]
async fn cancelled_episode_cannot_publish_prepared_result(pool: PgPool) {
    let (store, sources, base) = m1::fixture(&pool).await;
    let request = source(&store, &sources, &base, "episode-cancelled").await;
    let job = store.create_episode_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = watch::channel(false);
    let step = prepare_episode(&store, job.id, stop).await.unwrap();
    assert_eq!(store.cancel_m1(job.id).await.unwrap().state, "cancelled");
    assert_eq!(
        store
            .commit_m1(&lease, commit(job.id, &step))
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert!(!store.episode_run(job.id).await.unwrap().sealed);
    assert!(store.episode_step(job.id).await.is_err());
    assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 0);
    assert!(store.claim_m1(Some(job.id)).await.unwrap().is_none());
    let attempt: String =
        sqlx::query_scalar("SELECT outcome FROM m1_attempt WHERE job_id=$1 AND generation=$2")
            .bind(job.id)
            .bind(lease.job.generation)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(attempt, "cancelled");
    let receipts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM m1_committed_unit WHERE job_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(receipts, 0);
}

#[sqlx::test]
async fn shutdown_while_staging_is_locked_releases_and_recovers(pool: PgPool) {
    let (store, sources, base) = m1::fixture(&pool).await;
    let request = source(&store, &sources, &base, "episode-shutdown").await;
    let job = store.create_episode_job(&request).await.unwrap();
    let (_sender, stop) = watch::channel(false);
    let prepared = prepare_episode(&store, job.id, stop).await.unwrap();
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM episode_run WHERE id=$1 FOR UPDATE")
        .bind(job.id)
        .fetch_one(&mut *blocker)
        .await
        .unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let worker_store = store.clone();
    let (sender, stop) = watch::channel(false);
    let worker =
        tokio::spawn(
            async move { run_m1_owned(&worker_store, &FrozenEvidenceOnly, lease, stop).await },
        );
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock' AND query LIKE 'SELECT id FROM episode_run WHERE id=$1 AND NOT sealed%')")
                .fetch_one(&pool).await.unwrap();
            if waiting { break; }
            tokio::task::yield_now().await;
        }
    }).await.expect("worker reaches the blocked episode staging lock");
    sender.send(true).unwrap();
    let released = tokio::time::timeout(std::time::Duration::from_secs(3), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(released.state, "queued");
    assert_eq!(released.checkpoint, 0);
    assert!(!store.episode_run(job.id).await.unwrap().sealed);
    assert!(store.episode_step(job.id).await.is_err());
    blocker.rollback().await.unwrap();
    let lease = claim_released(&store, job.id).await;
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    assert_eq!(
        store.episode_step(job.id).await.unwrap().content_hash,
        prepared.content_hash
    );
    let outcomes: Vec<String> =
        sqlx::query_scalar("SELECT outcome FROM m1_attempt WHERE job_id=$1 ORDER BY generation")
            .bind(job.id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(outcomes, ["released", "succeeded"]);
}

#[sqlx::test]
async fn unpublished_relation_evidence_is_not_visible_to_a_historical_episode(pool: PgPool) {
    let (store, sources, base) = m1::fixture(&pool).await;
    let request = source(&store, &sources, &base, "episode-unpublished").await;
    let old_events: Vec<String> = sqlx::query_scalar("SELECT id FROM news_event ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap();
    let later = next_day(&pool, &store, &sources, &base, 1, true).await;
    let (future_event, evidence_id, published): (String, Uuid, chrono::DateTime<chrono::Utc>) =
        sqlx::query_as("SELECT c.event_id,a.id,a.published_at FROM news_run_candidate c JOIN article_evidence a ON a.id=c.anchor_evidence_id WHERE a.published_at>$1 ORDER BY a.published_at,c.event_id LIMIT 1")
            .bind(request.context.as_of).fetch_one(&pool).await.unwrap();
    // Canonical news_event anchors stay immutable when a later occurrence reuses
    // the event. Read that occurrence's own evidence, and avoid a self relation.
    let old_event = old_events
        .into_iter()
        .find(|id| id != &future_event)
        .unwrap();
    assert!(published > request.context.as_of && published <= later.context.as_of);
    // Synthetic early receipt of a scheduled article, only in this isolated DB.
    // The source publication timestamp and all frozen discovery rows remain intact.
    sqlx::raw_sql("ALTER TABLE article_evidence DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE article_evidence SET first_read_at=$2 WHERE id=$1")
        .bind(evidence_id)
        .bind(request.context.as_of - chrono::Duration::hours(1))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE article_evidence ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    let relation = EventRelationRequest {
        from_event: old_event,
        to_event: future_event,
        kind: "updates".into(),
        evidence_id,
        effective_at: request.context.as_of,
        known_at: request.context.as_of,
        reason: "synthetic scheduled public evidence".into(),
    };
    store.append_relation(&relation).await.unwrap();
    let historical = store.create_episode_job(&request).await.unwrap();
    assert!(
        store
            .episode_input(historical.id)
            .await
            .unwrap()
            .event_relations
            .is_empty()
    );
    let later_job = store.create_episode_job(&later).await.unwrap();
    let visible = store.episode_input(later_job.id).await.unwrap();
    assert_eq!(visible.event_relations.len(), 1);
    assert_eq!(
        content_hash(&visible.event_relations[0].relation).unwrap(),
        content_hash(&relation).unwrap()
    );
    assert!(
        store
            .episode_input(historical.id)
            .await
            .unwrap()
            .event_relations
            .is_empty()
    );
}

#[sqlx::test]
async fn relation_visibility_and_late_append_preserve_frozen_intent(pool: PgPool) {
    let (store, sources, base) = m1::fixture(&pool).await;
    let request = source(&store, &sources, &base, "episode-relations").await;
    let events: Vec<(String, Uuid)> =
        sqlx::query_as("SELECT id,anchor_evidence_id FROM news_event ORDER BY id LIMIT 2")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(events.len(), 2);
    let as_of = request.context.as_of;
    let received: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT first_read_at FROM article_evidence WHERE id=$1")
            .bind(events[0].1)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        received > as_of,
        "the capture fixture normally retains the actual wall-clock receipt"
    );
    // Synthetic historical evidence clock, solely inside this isolated test DB.
    // This is time-filtering regression proof, not real-source historical qualification.
    sqlx::raw_sql("ALTER TABLE article_evidence DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE article_evidence SET first_read_at=$2 WHERE id=$1")
        .bind(events[0].1)
        .bind(as_of - chrono::Duration::days(1))
        .execute(&pool)
        .await
        .unwrap();
    sqlx::raw_sql("ALTER TABLE article_evidence ENABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    let visible = EventRelationRequest {
        from_event: events[0].0.clone(),
        to_event: events[1].0.clone(),
        kind: "updates".into(),
        evidence_id: events[0].1,
        effective_at: as_of - chrono::Duration::hours(3),
        known_at: as_of - chrono::Duration::hours(2),
        reason: "synthetic visible relation".into(),
    };
    let mut future_known = visible.clone();
    future_known.known_at = as_of + chrono::Duration::seconds(1);
    future_known.reason = "synthetic future knowledge".into();
    let mut future_effective = visible.clone();
    future_effective.effective_at = as_of + chrono::Duration::seconds(1);
    future_effective.reason = "synthetic future effective time".into();
    for relation in [&visible, &future_known, &future_effective] {
        store.append_relation(relation).await.unwrap();
    }
    let job = store.create_episode_job(&request).await.unwrap();
    let frozen = store.episode_input(job.id).await.unwrap();
    assert_eq!(frozen.event_relations.len(), 1);
    assert_eq!(
        content_hash(&frozen.event_relations[0].relation).unwrap(),
        content_hash(&visible).unwrap()
    );
    let original_hash = frozen.content_hash().unwrap();
    let mut late = visible.clone();
    late.reason = "synthetic late append with independently earlier known time".into();
    late.known_at = as_of - chrono::Duration::hours(1);
    store.append_relation(&late).await.unwrap();
    assert_eq!(store.create_episode_job(&request).await.unwrap().id, job.id);
    assert_eq!(
        store
            .episode_input(job.id)
            .await
            .unwrap()
            .content_hash()
            .unwrap(),
        original_hash
    );
    let mut independent = request;
    independent.intent_key = "episode-relations-new-intent".into();
    let new_job = store.create_episode_job(&independent).await.unwrap();
    let updated = store.episode_input(new_job.id).await.unwrap();
    assert_eq!(updated.event_relations.len(), 2);
    assert_ne!(updated.content_hash().unwrap(), original_hash);
    let hashes = updated
        .event_relations
        .iter()
        .map(|r| content_hash(&r.relation).unwrap())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        hashes,
        std::collections::BTreeSet::from([
            content_hash(&visible).unwrap(),
            content_hash(&late).unwrap()
        ])
    );
    finish(&store, &FrozenEvidenceOnly, job.id).await;
    assert_eq!(
        store.episode_step(job.id).await.unwrap().input_hash,
        original_hash
    );
}

#[sqlx::test]
async fn state_sources_freeze_prior_members_and_reuse_sealed_features_without_live_sources(
    pool: PgPool,
) {
    use dx::application::{member_runs::MemberRepository, state_inputs::StateSourceRepository};
    use dx::domain::{
        member_request::MemberRunRequest,
        state_request::{StateRunRequest, StateSourceRequest},
        state_rules::StateRules,
        state_tracking::track_states,
    };
    let (store, sources, mut base) = m1::fixture(&pool).await;
    // A legal sealed report may exceed 4 MiB due to its frozen entity dictionary.
    base.dictionary.entries = (1..=4000)
        .map(|n| dx::domain::news_entities::EntityName {
            security_id: format!("{n:06}.SZ"),
            names: vec![format!("synthetic-state-alias-{n}")],
            known_at: base.as_of,
            valid_from: None,
            valid_to: None,
            historical_verified: false,
            evidence: "e".repeat(1024),
        })
        .collect();
    base.validate().unwrap();
    assert!(serde_json::to_vec(&base).unwrap().len() > 4 * 1024 * 1024);
    let root_request = source(&store, &sources, &base, "state-source-root").await;
    let root_job = store.create_episode_job(&root_request).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, root_job.id).await;
    let root = store.episode_step(root_job.id).await.unwrap();
    let selected = root
        .snapshots
        .iter()
        .find(|s| s.observation.members == ["000001.SZ"])
        .unwrap();
    let evidence = store.theme_run(root_request.evidence_run_id).await.unwrap();
    let member:MemberRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"state-prior-members","evidence_run_id":evidence.id,"theme_id":selected.observation.theme_id().unwrap(),"freeze_report_id":evidence.report_id,"evaluation_report_id":evidence.report_id,"evaluation_context":evidence.context,"rules":dx::domain::member_rules::MemberRules::baseline(),"numeric_environment":env!("DX_NUMERIC_ENV")})).unwrap();
    let member_job = store.create_member_job(&member).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, member_job.id).await;
    let members = store.member_run(member_job.id).await.unwrap();
    assert_eq!(
        members.summary.as_ref().unwrap().counts.core,
        1,
        "fixture has a prior independent news confirmation"
    );
    let mut next = next_day(&pool, &store, &sources, &base, 1, true).await;
    next.previous_run_id = Some(root_job.id);
    let next_job = store.create_episode_job(&next).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, next_job.id).await;
    let request:StateRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"state-sealed-input","episode_id":selected.episode_id,"sources":[{"episode_run_id":next_job.id,"as_of":next.context.as_of,"member_run_id":null}],"prior_member_run_id":member_job.id,"previous":null})).unwrap();
    let prepared = store.freeze_state_input(&request).await.unwrap();
    assert_eq!(prepared.input.pool.len(), 1);
    assert!(prepared.input.pool[0].core);
    assert_eq!(prepared.input.days[0].observations.len(), 1);
    assert!(prepared.input.days[0].observations[0].raw_close.is_some());
    assert!(
        prepared.input.days[0].observations[0]
            .amount_baseline_cny
            .is_some()
    );
    let result = track_states(&prepared.input, &StateRules::baseline(), None).unwrap();
    assert_eq!(result.snapshots[0].frame.diffusion.frozen_denominator, 1);
    let hash = prepared.content_hash(&request).unwrap();
    sqlx::raw_sql("DROP TABLE stock_daily; DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .freeze_state_input(&request)
            .await
            .unwrap()
            .content_hash(&request)
            .unwrap(),
        hash
    );
    let mut wrong = request.clone();
    wrong.sources[0].as_of += chrono::Duration::seconds(1);
    assert!(store.freeze_state_input(&wrong).await.is_err());
    let mut wrong = request.clone();
    wrong.sources.insert(
        0,
        StateSourceRequest {
            episode_run_id: root_job.id,
            as_of: root_request.context.as_of,
            member_run_id: None,
        },
    );
    assert!(
        store.freeze_state_input(&wrong).await.is_err(),
        "same-day confirmation is not a prior pool"
    );
    // Corruption injection touches only this disposable test database.
    sqlx::raw_sql("ALTER TABLE daily_security_feature DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE daily_security_feature SET content_hash=repeat('a',64) WHERE security_id='000001.SZ'").execute(&pool).await.unwrap();
    assert_eq!(
        store
            .freeze_state_input(&request)
            .await
            .err()
            .unwrap()
            .code(),
        "context_conflict"
    );
}
#[path = "common/comparison_b0_preparation.rs"]
mod comparison_b0_preparation;

#[path = "common/validation_history_catalog.rs"]
mod validation_history_catalog;

#[path = "common/validation_holdout_encoding.rs"]
mod validation_holdout_encoding;

#[path = "common/validation_scan_document.rs"]
mod validation_scan_document;

#[path = "common/validation_first_record.rs"]
mod validation_first_record;
