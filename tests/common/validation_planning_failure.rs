//! Actual terminal jobs with frozen originals; isolated PostgreSQL, no fake failure authority.
use super::*;
use dx::{
    application::{
        comparison_request::ComparisonRequest,
        comparison_runs::ComparisonRepository,
        error::AppError,
        research_runs::ResearchRepository,
        validation_manifest::{ValidationManifest, ValidationScenario, ValidationScenarioKind},
        validation_planning_failure::*,
        validation_sources::{ValidationComparisonTemplate, ValidationSourceSelection},
    },
    domain::{
        comparison_rules::{ComparisonRules, ComparisonThreshold},
        research_request::{ResearchComparison, ResearchRunRequest},
        validation_rules::ValidationRules,
        validation_scope::{ValidationComponent, ValidationFold},
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn manifest(r: &ResearchRunRequest, c: Option<&ComparisonRequest>) -> ValidationManifest {
    let template = c
        .map(|c| ValidationComparisonTemplate {
            intent_key: c.intent_key.clone(),
            score_threshold: c.score_threshold.clone(),
            outcome_event: c.outcome_event.clone(),
            rules: c.rules.clone(),
            retry: c.retry.clone(),
        })
        .unwrap_or(ValidationComparisonTemplate {
            intent_key: "synthetic-failed-comparison".into(),
            score_threshold: ComparisonThreshold {
                comparison: ResearchComparison::Ge,
                threshold: "0.5".into(),
            },
            outcome_event: None,
            rules: ComparisonRules::baseline(),
            retry: Default::default(),
        });
    let mut cutoff = template.score_threshold.clone();
    cutoff.threshold = if cutoff.value().unwrap().is_zero() {
        "1"
    } else {
        "0"
    }
    .into();
    ValidationManifest {
        target: r.target.clone(),
        track: r.track,
        folds: vec![ValidationFold {
            fold_id: "fold".into(),
            partitions: r.partitions.clone(),
        }],
        final_holdout_fold_id: "fold".into(),
        components: ValidationComponent::ALL,
        scenarios: vec![
            ValidationScenario {
                scenario_id: "main".into(),
                fold_id: "fold".into(),
                evaluation: ValidationScenarioKind::Main {
                    source: Box::new(ValidationSourceSelection::RegisteredRun {
                        research: Box::new(r.clone()),
                        research_build_fingerprint: dx::BUILD_FINGERPRINT.into(),
                        comparison: Box::new(template),
                        comparison_build_fingerprint: dx::BUILD_FINGERPRINT.into(),
                    }),
                },
            },
            ValidationScenario {
                scenario_id: "threshold".into(),
                fold_id: "fold".into(),
                evaluation: ValidationScenarioKind::Threshold {
                    main_scenario_id: "main".into(),
                    score_threshold: cutoff,
                },
            },
        ],
    }
    .normalized()
    .unwrap()
}
fn q(
    m: &ValidationManifest,
    kind: ValidationFailedChildKind,
    id: Uuid,
    reserved_bytes: usize,
) -> ValidationFailureQuery<'_> {
    ValidationFailureQuery {
        manifest: m,
        scenario_id: "main",
        kind,
        job_id: id,
        reserved_bytes,
    }
}
async fn reader(pool: &PgPool) -> (PgPool, PgStore) {
    let p = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    (p.clone(), PgStore::new(p))
}
async fn verify_read(
    pool: &PgPool,
    store: &PgStore,
    m: &ValidationManifest,
    kind: ValidationFailedChildKind,
    id: Uuid,
) -> ValidationPlanningFailure {
    let job = serde_json::to_vec(&store.m1_job(id).await.unwrap()).unwrap();
    let proof = store
        .validation_planning_failure(q(m, kind, id, 0), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(proof.job().id, id);
    assert_eq!(proof.kind(), kind);
    assert_eq!(proof.scenario_id(), "main");
    assert_eq!(
        proof.manifest_hash(),
        dx::domain::policy::content_hash(&m.normalized().unwrap()).unwrap()
    );
    let repeated = store
        .validation_planning_failure(q(m, kind, id, proof.retained_bytes()), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&proof).unwrap(),
        serde_json::to_vec(&repeated).unwrap()
    );
    assert_eq!(serde_json::to_vec(proof.job()).unwrap(), job);
    let statistics = super::validation_planning_inventory::assert_inventory(
        m,
        dx::application::validation_planning_inventory::ValidationPlanningOutcome::Failed(&proof),
    );
    assert!(
        store
            .validation_planning_failure(
                q(
                    m,
                    kind,
                    id,
                    ValidationRules::baseline().maximum_frozen_bytes
                ),
                &|| Ok(())
            )
            .await
            .is_err()
    );
    let calls = AtomicUsize::new(0);
    store
        .validation_planning_failure(q(m, kind, id, 0), &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .await
        .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    for stop in [0, last] {
        calls.store(0, Ordering::SeqCst);
        let e = store
            .validation_planning_failure(q(m, kind, id, 0), &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(
                        dx::domain::error::DomainError::new("cancelled", "synthetic", "cancelled")
                            .into(),
                    )
                } else {
                    Ok(())
                }
            })
            .await
            .unwrap_err();
        assert_eq!(e.code(), "cancelled");
    }
    assert_eq!(
        serde_json::to_vec(&store.m1_job(id).await.unwrap()).unwrap(),
        job
    );
    let (encoding, plan) = statistics.unwrap();
    super::validation_statistics_storage::verify(pool, encoding, Some(plan.into())).await;
    proof
}

#[sqlx::test(migrations = "./migrations")]
async fn validation_failed_research_keeps_terminal_fact_and_rejects_waiting_wrong_request_and_corruption(
    pool: PgPool,
) {
    let p = pool.clone();
    let (store, mut request, id) =
        tokio::spawn(async move { super::research_registration::registered(&p).await })
            .await
            .unwrap();
    let m = manifest(&request, None);
    assert!(
        store
            .validation_planning_failure(q(&m, ValidationFailedChildKind::Research, id, 0), &|| Ok(
                ()
            ))
            .await
            .is_err()
    );
    let lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    let waiting = store
        .end_m1(&lease, Some(("synthetic_retry", true)))
        .await
        .unwrap();
    assert_eq!(waiting.state, "retry_wait");
    assert!(
        store
            .validation_planning_failure(q(&m, ValidationFailedChildKind::Research, id, 0), &|| Ok(
                ()
            ))
            .await
            .is_err()
    );
    store.cancel_m1(id).await.unwrap();
    let (one, read) = reader(&pool).await;
    let cancelled = verify_read(&pool, &read, &m, ValidationFailedChildKind::Research, id).await;
    assert_eq!(cancelled.job().state, "cancelled");
    assert_eq!(
        cancelled.job().last_error.as_deref(),
        Some("synthetic_retry")
    );
    request.intent_key = "synthetic-failed-research-terminal".into();
    let id = store.create_research_job(&request).await.unwrap().id;
    let lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    store
        .end_m1(&lease, Some(("synthetic_terminal", false)))
        .await
        .unwrap();
    let m = manifest(&request, None);
    let old = super::research_registration::old_products(&pool).await;
    let registration = store.research_registration(id).await.unwrap();
    let before = serde_json::to_vec(&registration).unwrap();
    let proof = verify_read(&pool, &read, &m, ValidationFailedChildKind::Research, id).await;
    assert_eq!(proof.job().state, "failed");
    assert_eq!(proof.registered_at(), registration.registered_at);
    assert_eq!(
        proof.registration_root(),
        registration.prepared.content_hash
    );
    assert!(proof.original_context().is_none());
    let wrong = manifest(
        &{
            let mut r = request.clone();
            r.intent_key = "different-reservation".into();
            r
        },
        None,
    );
    assert!(
        read.validation_planning_failure(
            q(&wrong, ValidationFailedChildKind::Research, id, 0),
            &|| Ok(())
        )
        .await
        .is_err()
    );
    assert_eq!(
        serde_json::to_vec(&store.research_registration(id).await.unwrap()).unwrap(),
        before
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    // A real database lock/timeout remains an error, never a manufactured terminal result.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE research_intent IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await
        .unwrap();
    let error = read
        .validation_planning_failure(
            q(&m, ValidationFailedChildKind::Research, id, 0),
            &|| Ok(()),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        AppError::Storage { .. } | AppError::WorkTimeout
    ));
    tx.rollback().await.unwrap();
    sqlx::query("ALTER TABLE research_intent DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE research_intent SET frozen_input=jsonb_set(frozen_input,'{preparation,counts,registered}','999') WHERE job_id=$1").bind(id).execute(&pool).await.unwrap();
    assert!(
        read.validation_planning_failure(
            q(&m, ValidationFailedChildKind::Research, id, 0),
            &|| Ok(())
        )
        .await
        .is_err()
    );
    assert_eq!(store.m1_job(id).await.unwrap().state, "failed");
    one.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn validation_failed_comparison_binds_original_research_and_keeps_missing_predictions_distinct(
    pool: PgPool,
) {
    let (store, request) = super::comparison_registration::ready(&pool).await;
    let id = store.create_comparison_job(&request).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    let r = reg.header().original().configuration.clone();
    let m = manifest(&r, Some(&request));
    let lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    store
        .end_m1(&lease, Some(("synthetic_model_failure", false)))
        .await
        .unwrap();
    let old = super::research_registration::old_products(&pool).await;
    let before = serde_json::to_vec(&reg).unwrap();
    let (one, read) = reader(&pool).await;
    let proof = verify_read(&pool, &read, &m, ValidationFailedChildKind::Comparison, id).await;
    assert_eq!(proof.registration_root(), reg.header().content_hash());
    assert_eq!(proof.original_context(), Some(&request.original));
    assert_eq!(proof.job().checkpoint, 0);
    assert!(reg.header().plan().registered_samples() > 0);
    let mut wrong = r.clone();
    wrong.random_seed = "ffffffffffffffff".into();
    assert!(
        read.validation_planning_failure(
            q(
                &manifest(&wrong, Some(&request)),
                ValidationFailedChildKind::Comparison,
                id,
                0
            ),
            &|| Ok(())
        )
        .await
        .is_err()
    );
    let mut wrong = request.clone();
    wrong.score_threshold.threshold = "0.6".into();
    assert!(
        read.validation_planning_failure(
            q(
                &manifest(&r, Some(&wrong)),
                ValidationFailedChildKind::Comparison,
                id,
                0
            ),
            &|| Ok(())
        )
        .await
        .is_err()
    );
    assert!(
        read.validation_planning_failure(
            q(&m, ValidationFailedChildKind::Research, id, 0),
            &|| Ok(())
        )
        .await
        .is_err()
    );
    let mut cancelled = request.clone();
    cancelled.intent_key = "synthetic-cancelled-comparison".into();
    let cid = store.create_comparison_job(&cancelled).await.unwrap().id;
    store.cancel_m1(cid).await.unwrap();
    assert_eq!(
        verify_read(
            &pool,
            &read,
            &manifest(&r, Some(&cancelled)),
            ValidationFailedChildKind::Comparison,
            cid
        )
        .await
        .job()
        .state,
        "cancelled"
    );
    assert_eq!(
        serde_json::to_vec(&store.comparison_registration(id).await.unwrap()).unwrap(),
        before
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    sqlx::query("ALTER TABLE comparison_intent DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_intent SET header=jsonb_set(header,'{cohort_summary,original_counts,registered}','999') WHERE job_id=$1").bind(id).execute(&pool).await.unwrap();
    assert!(
        read.validation_planning_failure(
            q(&m, ValidationFailedChildKind::Comparison, id, 0),
            &|| Ok(())
        )
        .await
        .is_err()
    );
    one.close().await;
}
