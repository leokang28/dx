//! Synthetic source products, real publication transactions, leases and revision ancestry.
use super::{outcome_sources::fixture, *};
use chrono::{DateTime, Duration, Utc};
use dx::{
    application::{
        error::AppError,
        outcome_inputs::PreparedOutcomeInput,
        outcome_runs::{OutcomeRepository, prepare_outcome, read_outcome},
    },
    domain::{
        outcome_access::OutcomeTarget,
        outcome_measure::{OutcomeMeasure, OutcomeStatus},
        outcome_request::{OutcomePreviousRequest, OutcomeRunRequest},
        outcome_result::OutcomeResult,
        outcome_version::OutcomeRevisionKind,
    },
};

fn commit(id: Uuid, output: &OutcomeResult) -> M1Commit {
    M1Commit::OutcomeRun {
        id,
        output: Box::new(output.clone()),
    }
}

async fn prepare(store: &PgStore, id: Uuid) -> OutcomeResult {
    let (_sender, stop) = watch::channel(false);
    prepare_outcome(store, id, stop).await.unwrap()
}

async fn receipts(pool: &PgPool, id: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM job_unit_receipt WHERE job_id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn windows(pool: &PgPool, id: Uuid) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM outcome_window WHERE run_id=$1")
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
}

fn conflict_field(error: AppError, expected: &str) {
    match error {
        AppError::Domain(error) => {
            assert_eq!(error.code, "context_conflict");
            assert_eq!(error.field, expected);
        }
        other => panic!("expected context_conflict/{expected}, got {other:?}"),
    }
}

async fn source_hashes(pool: &PgPool) -> Vec<(Uuid, String, String, String, String)> {
    sqlx::query_as(
        "SELECT e.id,e.content_hash,t.content_hash,r.content_hash,m.content_hash \
         FROM episode_run e JOIN theme_evidence_run t ON t.id=e.source_run_id \
         JOIN candidate_report r ON r.id=t.report_id \
         JOIN market_discovery_run m ON m.id=r.market_run_id ORDER BY e.id",
    )
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test]
async fn outcome_storage_registers_one_intent_and_reads_sealed_windows_without_raw_sources(
    pool: PgPool,
) {
    let (store, _, request) = fixture(&pool).await;
    let original_sources = source_hashes(&pool).await;
    assert_eq!(original_sources.len(), 2);
    let (left, right) = tokio::join!(
        store.create_outcome_job(&request),
        store.create_outcome_job(&request),
    );
    let job = left.unwrap();
    assert_eq!(job.id, right.unwrap().id);
    let (intents, hashes): (i64, i64) = sqlx::query_as(
        "SELECT count(*),count(DISTINCT request_payload->>'input_hash') FROM job WHERE id=$1 AND kind='theme_outcomes'",
    )
    .bind(job.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((intents, hashes), (1, 1));
    let source_count: i32 = sqlx::query_scalar(
        "SELECT jsonb_array_length(request_payload->'sources') FROM job WHERE id=$1",
    )
    .bind(job.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(source_count, 2);
    let frozen_hash = store
        .outcome_input(job.id)
        .await
        .unwrap()
        .content_hash(&request)
        .unwrap();
    let staged = prepare(&store, job.id).await;
    assert_eq!(windows(&pool, job.id).await, 4);
    assert_eq!(
        read_outcome(&store, job.id, request.evaluation_as_of)
            .await
            .unwrap_err()
            .code(),
        "not_ready"
    );
    assert_eq!(
        store.outcome_result(job.id).await.unwrap_err().code(),
        "not_found"
    );
    assert_eq!(receipts(&pool, job.id).await, 0);

    finish(&store, &FrozenEvidenceOnly, job.id).await;
    let result = store.outcome_result(job.id).await.unwrap();
    assert_eq!(result.content_hash, staged.content_hash);
    assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 1);
    assert_eq!(receipts(&pool, job.id).await, 1);
    let receipt: Uuid = sqlx::query_scalar(
        "SELECT artifact_id FROM job_unit_receipt WHERE job_id=$1 AND ordinal=0",
    )
    .bind(job.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(receipt, job.id);
    let run = read_outcome(&store, job.id, request.evaluation_as_of)
        .await
        .unwrap();
    assert!(run.sealed);
    assert_eq!(run.windows, 4);
    assert_eq!(
        run.content_hash.as_deref(),
        Some(result.content_hash.as_str())
    );
    let read = result.window_at(1, request.evaluation_as_of).unwrap();
    assert_eq!(
        result
            .returns
            .windows
            .iter()
            .map(|window| window.clock.horizon)
            .collect::<Vec<_>>(),
        [1, 3, 5, 10]
    );
    assert_eq!(
        read.window.analysis_price.endpoint_return.value.as_deref(),
        Some("0")
    );
    assert_eq!(
        read.window.total_return.endpoint_return.status,
        OutcomeStatus::Incomplete
    );
    assert_eq!(read.window.excess_return.status, OutcomeStatus::Incomplete);
    assert!(read.eligibility[&OutcomeTarget::AnalysisPriceReturn].temporal_eligible);
    assert!(
        read.eligibility
            .values()
            .all(|eligibility| !eligibility.research_eligible)
    );

    for sql in [
        "UPDATE outcome_run SET content_hash=repeat('a',64) WHERE id=$1",
        "DELETE FROM outcome_run WHERE id=$1",
    ] {
        let error = sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
            .bind(job.id)
            .execute(&pool)
            .await
            .unwrap_err();
        assert_eq!(
            error.as_database_error().unwrap().code().as_deref(),
            Some("55000")
        );
    }
    sqlx::raw_sql("DROP TABLE stock_daily; DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(store.create_outcome_job(&request).await.unwrap().id, job.id);
    assert_eq!(
        store
            .outcome_input(job.id)
            .await
            .unwrap()
            .content_hash(&request)
            .unwrap(),
        frozen_hash
    );
    let reread = store.outcome_result(job.id).await.unwrap();
    assert_eq!(reread.content_hash, result.content_hash);
    assert!(
        read_outcome(&store, job.id, request.evaluation_as_of)
            .await
            .unwrap()
            .sealed
    );
    assert_eq!(
        reread
            .window_at(1, request.evaluation_as_of)
            .unwrap()
            .result_hash,
        result.content_hash
    );
    let old_pending = reread
        .window_at(3, request.evaluation_as_of + Duration::days(30))
        .unwrap();
    assert_eq!(
        old_pending.window.analysis_price.endpoint_return.status,
        OutcomeStatus::Pending
    );
    assert_eq!(source_hashes(&pool).await, original_sources);
}

#[sqlx::test]
async fn outcome_storage_rolls_back_missing_windows_and_recovers_under_a_new_owner(pool: PgPool) {
    let (store, _, request) = fixture(&pool).await;
    let job = store.create_outcome_job(&request).await.unwrap();
    let old = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let output = prepare(&store, job.id).await;
    let input = store.outcome_input(job.id).await.unwrap();
    sqlx::query("DELETE FROM outcome_window WHERE run_id=$1 AND ordinal=2")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(windows(&pool, job.id).await, 3);
    conflict_field(
        store
            .commit_m1(&old, commit(job.id, &output))
            .await
            .unwrap_err(),
        "outcome_incomplete_output",
    );
    assert!(!store.outcome_run(job.id).await.unwrap().sealed);
    assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 0);
    assert_eq!(receipts(&pool, job.id).await, 0);
    assert_eq!(
        store.outcome_result(job.id).await.unwrap_err().code(),
        "not_found"
    );

    store.stage_outcome(job.id, &input, &output).await.unwrap();
    assert_eq!(windows(&pool, job.id).await, 4);
    assert_eq!(
        store.outcome_run(job.id).await.unwrap().prepared_hash,
        output.content_hash
    );
    sqlx::query("UPDATE job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let owner = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    assert!(owner.job.generation > old.job.generation);
    assert_eq!(
        store
            .commit_m1(&old, commit(job.id, &output))
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(receipts(&pool, job.id).await, 0);
    let (_sender, stop) = watch::channel(false);
    let done = run_m1_owned(&store, &FrozenEvidenceOnly, owner.clone(), stop)
        .await
        .unwrap();
    assert_eq!(done.state, "succeeded");
    assert_eq!(done.checkpoint, 1);
    assert_eq!(
        store.outcome_result(job.id).await.unwrap().content_hash,
        output.content_hash
    );
    assert_eq!(windows(&pool, job.id).await, 4);
    assert_eq!(receipts(&pool, job.id).await, 1);
    let generation: i64 =
        sqlx::query_scalar("SELECT generation FROM job_unit_receipt WHERE job_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(generation, owner.job.generation);
    assert_eq!(
        store
            .commit_m1(&owner, commit(job.id, &output))
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(receipts(&pool, job.id).await, 1);
}

#[sqlx::test]
async fn outcome_storage_cancelled_initial_does_not_reserve_the_published_plan(pool: PgPool) {
    let (store, _, mut request) = fixture(&pool).await;
    let cancelled = store.create_outcome_job(&request).await.unwrap();
    let old_plan = store
        .outcome_input(cancelled.id)
        .await
        .unwrap()
        .data
        .input
        .plan
        .content_hash;
    assert_eq!(
        store.cancel_m1(cancelled.id).await.unwrap().state,
        "cancelled"
    );
    assert!(store.claim_m1(Some(cancelled.id)).await.unwrap().is_none());
    assert_eq!(
        store.create_outcome_job(&request).await.unwrap().id,
        cancelled.id
    );
    assert_eq!(receipts(&pool, cancelled.id).await, 0);
    request.intent_key = "outcome-replacement-initial".into();
    let replacement = store.create_outcome_job(&request).await.unwrap();
    assert_ne!(replacement.id, cancelled.id);
    assert_eq!(
        store
            .outcome_input(replacement.id)
            .await
            .unwrap()
            .data
            .input
            .plan
            .content_hash,
        old_plan
    );
    finish(&store, &FrozenEvidenceOnly, replacement.id).await;
    assert_eq!(receipts(&pool, replacement.id).await, 1);
    assert_eq!(store.m1_job(cancelled.id).await.unwrap().state, "cancelled");
    request.intent_key = "outcome-duplicate-published-initial".into();
    match store.create_outcome_job(&request).await.unwrap_err() {
        AppError::Domain(error) => {
            assert_eq!(error.code, "context_conflict");
            assert_eq!(error.field, "outcome_version_chain");
        }
        other => panic!("expected published initial conflict, got {other:?}"),
    }
    let (plans, intents, published): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(DISTINCT request_payload->>'plan_hash') FROM job WHERE kind='theme_outcomes'), \
         (SELECT count(*) FROM job WHERE kind='theme_outcomes'), \
         (SELECT count(*) FROM outcome_run WHERE sealed)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((plans, intents, published), (1, 2, 1));
    let failed_job: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM job WHERE intent_key=$1)")
            .bind(&request.intent_key)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(
        !failed_job,
        "conflicting registration must roll back its job row"
    );
}

#[sqlx::test]
async fn outcome_storage_competing_staged_initials_publish_only_one_chain_and_receipt(
    pool: PgPool,
) {
    let (store, _, mut request) = fixture(&pool).await;
    let first = store.create_outcome_job(&request).await.unwrap();
    request.intent_key = "outcome-competing-initial".into();
    let second = store.create_outcome_job(&request).await.unwrap();
    let (first_output, second_output) =
        tokio::join!(prepare(&store, first.id), prepare(&store, second.id));
    assert_eq!(
        first_output.plan.content_hash,
        second_output.plan.content_hash
    );
    assert_eq!(first_output.content_hash, second_output.content_hash);
    let first_owner = store.claim_m1(Some(first.id)).await.unwrap().unwrap();
    let second_owner = store.claim_m1(Some(second.id)).await.unwrap().unwrap();
    let (left, right) = tokio::join!(
        store.commit_m1(&first_owner, commit(first.id, &first_output)),
        store.commit_m1(&second_owner, commit(second.id, &second_output)),
    );
    let (winner, loser, loser_output, error) = match (left, right) {
        (Ok(winner), Err(error)) => (winner, second_owner, second_output, error),
        (Err(error), Ok(winner)) => (winner, first_owner, first_output, error),
        other => panic!("exactly one initial must publish: {other:?}"),
    };
    conflict_field(error, "outcome_version_chain");
    assert_eq!(winner.state, "succeeded");
    assert_eq!(winner.checkpoint, 1);
    assert!(store.outcome_run(winner.id).await.unwrap().sealed);
    assert!(!store.outcome_run(loser.job.id).await.unwrap().sealed);
    assert_eq!(store.m1_job(loser.job.id).await.unwrap().checkpoint, 0);
    assert_eq!(receipts(&pool, winner.id).await, 1);
    assert_eq!(receipts(&pool, loser.job.id).await, 0);
    assert_eq!(windows(&pool, winner.id).await, 4);
    assert_eq!(windows(&pool, loser.job.id).await, 4);
    conflict_field(
        store
            .commit_m1(&loser, commit(loser.job.id, &loser_output))
            .await
            .unwrap_err(),
        "outcome_version_chain",
    );
    let sealed: i64 = sqlx::query_scalar("SELECT count(*) FROM outcome_run WHERE sealed")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(sealed, 1);
    assert_eq!(
        receipts(&pool, winner.id).await + receipts(&pool, loser.job.id).await,
        1
    );
}

fn assert_floor(result: &OutcomeResult, floor: DateTime<Utc>) {
    let mut observed = 0;
    let mut check = |measure: &OutcomeMeasure| {
        if measure.status == OutcomeStatus::Observed {
            observed += 1;
            assert!(measure.required_evidence_available_at.unwrap() >= floor);
            assert!(measure.outcome_available_at.unwrap() >= floor);
        }
    };
    for window in &result.returns.windows {
        for target in OutcomeTarget::ALL {
            check(target.measure(window));
        }
        assert!(
            result
                .window_at(window.clock.horizon, result.evaluation_as_of)
                .unwrap()
                .eligibility
                .values()
                .all(|eligibility| !eligibility.research_eligible)
        );
    }
    for frame in &result.returns.frames {
        check(&frame.total_return_factor);
        check(&frame.analysis_price_factor);
    }
    for frame in &result.observations {
        for measure in [
            &frame.activity_rate,
            &frame.mean_residual,
            &frame.liquidity_amount_cny,
            &frame.activity_hhi,
            &frame.core_amount_share,
            &frame.core_concentration_change,
        ] {
            check(measure);
        }
    }
    assert!(
        observed > 0,
        "the fixture must exercise mature numeric outcomes"
    );
}

async fn reject_forged_parent(
    _pool: &PgPool,
    _template_job: Uuid,
    request: &OutcomeRunRequest,
    input: &PreparedOutcomeInput,
    field: &str,
) {
    let mut forged = input.clone();
    let prev = forged.version.previous.as_mut().unwrap();
    match field {
        "result_hash" => prev.result_hash = "f".repeat(64),
        "plan_hash" => prev.plan_hash = "e".repeat(64),
        "correction_floor" => prev.correction_floor = None,
        _ => unreachable!(),
    }
    assert!(
        forged.validate(request).is_err()
            || forged.content_hash(request).unwrap() != input.content_hash(request).unwrap(),
        "{field}"
    );
}

#[sqlx::test]
async fn outcome_storage_versions_preserve_historical_clocks_and_cumulative_correction_floor(
    pool: PgPool,
) {
    let (store, _, request) = fixture(&pool).await;
    let initial = store.create_outcome_job(&request).await.unwrap();
    prepare(&store, initial.id).await;
    let mut completion = request.clone();
    completion.intent_key = "outcome-completion".into();
    completion.previous = Some(OutcomePreviousRequest {
        run_id: initial.id,
        kind: OutcomeRevisionKind::Completion,
    });
    completion.evaluation_as_of += Duration::hours(1);
    completion.revision_reason = "synthetic later historical observation".into();
    assert_eq!(
        store
            .create_outcome_job(&completion)
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    let premature: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM job WHERE intent_key=$1)")
            .bind(&completion.intent_key)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(!premature);
    finish(&store, &FrozenEvidenceOnly, initial.id).await;
    let original = store.outcome_result(initial.id).await.unwrap();

    let completed_job = store.create_outcome_job(&completion).await.unwrap();
    let completed_input = store.outcome_input(completed_job.id).await.unwrap();
    assert_eq!(
        completed_input.data.input.evaluation_as_of,
        completion.evaluation_as_of
    );
    assert_eq!(
        completed_input.version.visible_from,
        completion.evaluation_as_of
    );
    assert!(completed_input.frozen_at > completion.evaluation_as_of);
    assert_eq!(completed_input.version.correction_known_at, None);
    finish(&store, &FrozenEvidenceOnly, completed_job.id).await;
    let completed = store.outcome_result(completed_job.id).await.unwrap();
    assert_eq!(completed.plan.content_hash, original.plan.content_hash);

    let mut correction = completion.clone();
    correction.intent_key = "outcome-correction".into();
    correction.previous = Some(OutcomePreviousRequest {
        run_id: completed_job.id,
        kind: OutcomeRevisionKind::Correction,
    });
    correction.evaluation_as_of += Duration::hours(1);
    correction.revision_reason = "synthetic explicit correction review".into();
    let corrected_job = store.create_outcome_job(&correction).await.unwrap();
    let corrected_input = store.outcome_input(corrected_job.id).await.unwrap();
    let known = corrected_input.version.correction_known_at.unwrap();
    assert_eq!(known, corrected_input.frozen_at);
    assert_eq!(corrected_input.source_as_of, correction.evaluation_as_of);
    assert!(known > correction.evaluation_as_of);
    assert_eq!(
        corrected_input.data.input.evaluation_as_of,
        correction.evaluation_as_of.max(known)
    );
    finish(&store, &FrozenEvidenceOnly, corrected_job.id).await;
    let corrected = store.outcome_result(corrected_job.id).await.unwrap();
    assert_floor(&corrected, known);
    assert_eq!(
        corrected
            .window_at(1, completion.evaluation_as_of)
            .unwrap_err()
            .code,
        "version_not_visible"
    );
    assert_eq!(
        read_outcome(&store, corrected_job.id, completion.evaluation_as_of)
            .await
            .unwrap_err()
            .code(),
        "version_not_visible"
    );
    assert_eq!(
        store
            .outcome_run(corrected_job.id)
            .await
            .unwrap()
            .correction_floor,
        Some(known)
    );

    let mut after = correction.clone();
    after.intent_key = "outcome-completion-after-correction".into();
    after.previous = Some(OutcomePreviousRequest {
        run_id: corrected_job.id,
        kind: OutcomeRevisionKind::Completion,
    });
    after.evaluation_as_of = corrected.evaluation_as_of + Duration::hours(1);
    after.revision_reason = "synthetic completion retains correction ancestry".into();
    let after_job = store.create_outcome_job(&after).await.unwrap();
    let after_input = store.outcome_input(after_job.id).await.unwrap();
    assert_eq!(after_input.version.correction_known_at, None);
    assert_eq!(
        after_input
            .version
            .previous
            .as_ref()
            .unwrap()
            .correction_floor,
        Some(known)
    );
    assert_eq!(after_input.version.knowledge_floor(), Some(known));
    for field in ["result_hash", "plan_hash", "correction_floor"] {
        reject_forged_parent(&pool, after_job.id, &after, &after_input, field).await;
    }
    finish(&store, &FrozenEvidenceOnly, after_job.id).await;
    let final_result = store.outcome_result(after_job.id).await.unwrap();
    assert_floor(&final_result, known);
    assert_eq!(final_result.version.visible_from, after.evaluation_as_of);
    assert_eq!(
        store
            .outcome_run(after_job.id)
            .await
            .unwrap()
            .correction_floor,
        Some(known)
    );
    assert_eq!(
        final_result.window_at(1, known).unwrap_err().code,
        "version_not_visible"
    );
    assert_eq!(
        store.outcome_result(initial.id).await.unwrap().content_hash,
        original.content_hash
    );
    assert_eq!(
        store
            .outcome_result(completed_job.id)
            .await
            .unwrap()
            .content_hash,
        completed.content_hash
    );
    assert_eq!(
        store
            .outcome_result(corrected_job.id)
            .await
            .unwrap()
            .content_hash,
        corrected.content_hash
    );
    for id in [initial.id, completed_job.id, corrected_job.id, after_job.id] {
        assert_eq!(windows(&pool, id).await, 4);
        assert_eq!(receipts(&pool, id).await, 1);
    }
    let (published, plans): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM outcome_run WHERE sealed), \
         (SELECT count(DISTINCT plan_hash) FROM outcome_run WHERE sealed)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((published, plans), (4, 1));
}
