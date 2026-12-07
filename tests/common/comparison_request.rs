//! Actual sealed synthetic experiments qualify requests; metadata alone cannot do so.
use super::{
    research_registration::{old_products, registered},
    *,
};
use chrono::Duration;
use dx::{
    application::{
        comparison_request::ComparisonRequest,
        research_persistence::{ResearchPersistenceRepository, ResearchPreparationStatus},
        research_queries::{ResearchQueryRepository, ResearchReadContext, ResearchViewRequest},
        research_runs::ResearchRepository,
    },
    domain::research_request::{ResearchComparison, ResearchResponse, ResearchTrack},
};

fn request(context: &ResearchReadContext) -> ComparisonRequest {
    serde_json::from_value(serde_json::json!({
        "intent_key": "synthetic-comparison-request", "original": context,
        "score_threshold": {"comparison":"ge", "threshold":"0.0100000000000000000000000001"}
    }))
    .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_request_requires_complete_original_and_keeps_insufficient_population(
    pool: PgPool,
) {
    let (store, _, id) = Box::pin(registered(&pool)).await;
    let before = old_products(&pool).await;
    let registration = store.research_registration(id).await.unwrap();
    let read = ResearchViewRequest {
        job_id: id,
        read_as_of: registration.registered_at + Duration::days(1),
        through_batches: None,
        include_result: true,
    };
    let queued = store.research_view(&read).await.unwrap();
    assert_eq!(store.m1_job(id).await.unwrap().state, "queued");
    assert!(request(&queued.context).validate_original(&queued).is_err());
    let mut fabricated = request(&queued.context);
    fabricated.original.result_hash = Some("a".repeat(64));
    fabricated.validate().unwrap();
    assert!(fabricated.validate_original(&queued).is_err());
    assert!(
        store
            .research_fixed_view(&fabricated.original)
            .await
            .is_err()
    );

    let mut lease = store.claim_m1(Some(id)).await.unwrap().unwrap();
    for plan in &registration.prepared.preparation.batches {
        let batch = registration
            .prepared
            .batch(plan.ordinal, &registration.request.rules)
            .unwrap();
        lease.job = store.commit_research_batch(&lease, &batch).await.unwrap();
    }
    let partial = store.research_view(&read).await.unwrap();
    assert_eq!(partial.committed_samples, partial.counts.registered);
    assert!(
        request(&partial.context)
            .validate_original(&partial)
            .is_err()
    );
    store.seal_research(&lease).await.unwrap();
    let full = store.research_view(&read).await.unwrap();
    assert!(full.counts.registered > 0);
    assert_eq!(
        full.result.as_ref().unwrap().content.status,
        ResearchPreparationStatus::InsufficientData
    );
    let comparison = request(&full.context);
    let fixed = store
        .research_fixed_view(&comparison.original)
        .await
        .unwrap();
    comparison.validate_original(&fixed).unwrap();
    assert_eq!(fixed.counts, registration.prepared.preparation.counts);
    assert_eq!(fixed.configuration, registration.request);
    assert_eq!(
        fixed.context.build_fingerprint,
        registration.prepared.build_fingerprint
    );
    // The new comparison build may differ; the original build remains in the context.
    comparison.business_hash(&"f".repeat(64)).unwrap();
    for context in [&queued.context, &partial.context] {
        let historical = store.research_fixed_view(context).await.unwrap();
        assert!(request(context).validate_original(&historical).is_err());
    }
    let mut other_clock = comparison;
    other_clock.original.read_as_of += Duration::microseconds(1);
    assert!(other_clock.validate_original(&fixed).is_err());
    assert_eq!(old_products(&pool).await, before);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_request_rejects_cancelled_and_binary_event_override_without_changing_original(
    pool: PgPool,
) {
    let (store, mut original, id) = Box::pin(registered(&pool)).await;
    let registration = store.research_registration(id).await.unwrap();
    store.cancel_m1(id).await.unwrap();
    let mut read = ResearchViewRequest {
        job_id: id,
        read_as_of: registration.registered_at + Duration::days(1),
        through_batches: None,
        include_result: true,
    };
    let cancelled = store.research_view(&read).await.unwrap();
    assert!(
        request(&cancelled.context)
            .validate_original(&cancelled)
            .is_err()
    );
    original.intent_key = "synthetic-binary-detector".into();
    original.track = ResearchTrack::Detector;
    original.target.response = ResearchResponse::Binary {
        comparison: ResearchComparison::Ge,
        threshold: "0.0000000000000000000000000001".into(),
    };
    let job = store.create_research_job(&original).await.unwrap();
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(job.id))
        .await
        .unwrap();
    read.job_id = job.id;
    let full = store.research_view(&read).await.unwrap();
    let before = full.clone();
    let mut comparison = request(&full.context);
    comparison.validate_original(&full).unwrap();
    assert_eq!(full.configuration.track, ResearchTrack::Detector);
    assert_eq!(full.configuration.random_seed, original.random_seed);
    comparison.outcome_event = Some(comparison.score_threshold.clone());
    assert_eq!(
        comparison.validate_original(&full).unwrap_err().code(),
        "context_conflict"
    );
    let mut different_target = comparison;
    different_target.outcome_event = None;
    different_target.original.target_hash = "e".repeat(64);
    assert!(different_target.validate_original(&full).is_err());
    assert_eq!(
        store.research_fixed_view(&before.context).await.unwrap(),
        before
    );
}
