//! Synthetic M1-M3 products, actual PostgreSQL immutable version chains.
use super::{
    research_sources::{domain, drive_to, request, setup, view},
    *,
};
use chrono::Duration;
use dx::{
    application::{outcome_runs::OutcomeRepository, research_inputs::ResearchSourceRepository},
    domain::{
        outcome_measure::OutcomeStatus, outcome_request::OutcomePreviousRequest,
        outcome_version::OutcomeRevisionKind,
    },
};

#[sqlx::test(migrations = "./migrations")]
async fn research_outcomes_fixed_prefix_keeps_unknown_labels_after_later_commit_and_uses_one_readonly_connection(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let selected = view(&store, parent, 0, history.sources[0].as_of).await;
    let req = request(&[selected]);
    let options = (*pool.connect_options())
        .clone()
        .options([("default_transaction_read_only", "on")]);
    let single_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(options)
        .await
        .unwrap();
    let single = PgStore::new(single_pool.clone());
    let before = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        single.research_outcome_inventory(&req),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!before.sources.is_empty());
    assert_eq!(before.sources.len(), before.roots.len());
    assert!(
        before
            .sources
            .iter()
            .all(|s| s.reference.version.kind == OutcomeRevisionKind::Initial)
    );
    for entry in &before.labels {
        let label = entry.label.as_ref().unwrap();
        // The fixture also contains a delayed anchor and an empty pool. Preserve
        // each M3 status and denominator instead of collapsing all unknowns to pending.
        let selected = label.selection.selected.as_ref().unwrap();
        let original = store.outcome_result(selected.run_id).await.unwrap();
        let original = &original.returns.windows[0].analysis_price.endpoint_return;
        assert_eq!(label.status, Some(original.status));
        assert_eq!(label.denominator, Some(original.denominator));
        assert_eq!(label.sample_count, Some(original.sample_count));
        assert_ne!(original.status, OutcomeStatus::Observed);
        assert!(label.value.is_none() && !label.temporal_eligible && !label.research_eligible);
    }
    assert!(before.labels.iter().any(|entry| entry.label.as_ref().unwrap().status == Some(OutcomeStatus::AnchorPending)));
    let candidates = single.research_candidate_day(&req, 0).await.unwrap();
    assert_eq!(before.labels.len(), candidates.samples.len());
    for entry in &before.labels {
        let snapshot = &candidates
            .samples
            .iter()
            .find(|s| s.snapshot.snapshot_id == entry.coordinate.snapshot_id)
            .unwrap()
            .snapshot;
        assert_eq!(
            entry.coordinate.snapshot_hash,
            dx::domain::policy::content_hash(snapshot).unwrap()
        );
    }
    drive_to(&store, parent, 2).await;
    assert_eq!(
        before,
        single.research_outcome_inventory(&req).await.unwrap()
    );
    let complete = view(&store, parent, 1, history.sources[1].as_of).await;
    let full = single
        .research_outcome_inventory(&request(&[complete]))
        .await
        .unwrap();
    assert!(full.sources.len() > before.sources.len());
    assert!(full.labels.iter().any(|entry| {
        entry
            .label
            .as_ref()
            .is_some_and(|label| label.status == Some(OutcomeStatus::Observed))
    }));
    assert!(full.labels.iter().any(|entry| {
        entry
            .label
            .as_ref()
            .is_some_and(|label| label.status == Some(OutcomeStatus::Pending))
    }));
    let mut unrelated = req.clone();
    unrelated.outcome_version_ids = vec![
        full.sources
            .iter()
            .find(|source| source.reference.coordinate.trigger_at == history.sources[1].as_of)
            .unwrap()
            .reference
            .run_id,
    ];
    domain(
        single
            .research_outcome_inventory(&unrelated)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_outcome_unselected_plan",
    );
    unrelated.outcome_version_ids = vec![Uuid::from_u128(11223344)];
    domain(
        single
            .research_outcome_inventory(&unrelated)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_outcome_source_missing",
    );
    // Outside-partition samples retain their coordinate and source chain without a fabricated label clock.
    let mut outside = req.clone();
    for part in [
        &mut outside.partitions.train,
        &mut outside.partitions.tune,
        &mut outside.partitions.calibration,
        &mut outside.partitions.test,
    ] {
        part.start += Duration::days(100);
        part.end += Duration::days(100);
        part.label_read_as_of += Duration::days(100);
    }
    let excluded = single.research_outcome_inventory(&outside).await.unwrap();
    assert_eq!(excluded.sources, before.sources);
    assert!(
        excluded
            .labels
            .iter()
            .all(|label| label.stage.is_none() && label.label.is_none())
    );
    single_pool.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_outcomes_explicit_successor_freezes_complete_chain_and_correction_knowledge_floor(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let first = view(&store, parent, 0, history.sources[0].as_of).await;
    let original_request = request(&[first]);
    let original = store
        .research_outcome_inventory(&original_request)
        .await
        .unwrap();
    let full = view(&store, parent, 1, history.sources[1].as_of).await;
    let complete = store
        .research_outcome_inventory(&request(&[full]))
        .await
        .unwrap();
    let initial = &original.sources[0].reference;
    let successor = complete
        .sources
        .iter()
        .find(|source| {
            source
                .reference
                .version
                .previous
                .as_ref()
                .is_some_and(|p| p.run_id == initial.run_id)
        })
        .unwrap();
    let mut extended = original_request.clone();
    extended.outcome_version_ids = vec![successor.reference.run_id];
    let frozen = store.research_outcome_inventory(&extended).await.unwrap();
    assert_eq!(frozen.sources.len(), original.sources.len() + 1);
    let entry = frozen
        .labels
        .iter()
        .find(|entry| entry.coordinate == initial.coordinate)
        .unwrap();
    assert_eq!(
        entry
            .label
            .as_ref()
            .unwrap()
            .selection
            .selected
            .as_ref()
            .unwrap()
            .run_id,
        successor.reference.run_id
    );
    let mut revision = store
        .outcome_request(successor.reference.run_id)
        .await
        .unwrap();
    revision.intent_key = "synthetic-research-correction".into();
    revision.previous = Some(OutcomePreviousRequest {
        run_id: successor.reference.run_id,
        kind: OutcomeRevisionKind::Correction,
    });
    revision.evaluation_as_of += Duration::hours(1);
    revision.revision_reason = "synthetic explicit correction clock proof".into();
    let corrected = store.create_outcome_job(&revision).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, corrected.id).await;
    let known = store
        .outcome_input(corrected.id)
        .await
        .unwrap()
        .version
        .knowledge_floor()
        .unwrap();
    // Unselected new versions cannot alter either immutable source selection.
    assert_eq!(
        original,
        store
            .research_outcome_inventory(&original_request)
            .await
            .unwrap()
    );
    assert_eq!(
        frozen,
        store.research_outcome_inventory(&extended).await.unwrap()
    );
    extended.outcome_version_ids = vec![corrected.id];
    let corrected_inventory = store.research_outcome_inventory(&extended).await.unwrap();
    assert_eq!(
        corrected_inventory.sources.len(),
        original.sources.len() + 2
    );
    let entry = corrected_inventory
        .labels
        .iter()
        .find(|entry| entry.coordinate == initial.coordinate)
        .unwrap();
    assert_eq!(
        entry
            .label
            .as_ref()
            .unwrap()
            .selection
            .selected
            .as_ref()
            .unwrap()
            .run_id,
        successor.reference.run_id
    );
    // Move the original trigger into the final test interval, with an explicit later read cutoff.
    for part in [
        &mut extended.partitions.train,
        &mut extended.partitions.tune,
        &mut extended.partitions.calibration,
        &mut extended.partitions.test,
    ] {
        part.start -= Duration::days(15);
        part.end -= Duration::days(15);
        part.label_read_as_of -= Duration::days(15);
    }
    extended.partitions.test.label_read_as_of = known;
    let visible = store.research_outcome_inventory(&extended).await.unwrap();
    let label = visible
        .labels
        .iter()
        .find(|entry| entry.coordinate == initial.coordinate)
        .unwrap()
        .label
        .as_ref()
        .unwrap();
    assert_eq!(
        label.selection.selected.as_ref().unwrap().run_id,
        corrected.id
    );
    assert_eq!(
        label
            .selection
            .selected
            .as_ref()
            .unwrap()
            .version
            .knowledge_floor(),
        Some(known)
    );
    assert!(!label.research_eligible);
    // Rehashed in-memory omission still fails the complete physical predecessor contract.
    let mut missing = corrected_inventory.clone();
    missing
        .sources
        .retain(|source| source.reference.run_id != successor.reference.run_id);
    // Bind the changed request first so the failure tests closure, not request identity.
    missing.request_hash = extended.business_hash(dx::BUILD_FINGERPRINT).unwrap();
    missing.content_hash = missing.fingerprint(&extended).unwrap();
    assert_eq!(
        missing
            .validate(&extended, dx::BUILD_FINGERPRINT)
            .unwrap_err()
            .field,
        "research_outcome_predecessor"
    );
    // The intermediate completion is not a selected root in this request; its actual body is still mandatory.
    assert!(
        !corrected_inventory
            .roots
            .contains(&successor.reference.run_id)
    );
    sqlx::query("ALTER TABLE theme_outcome_run DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE theme_outcome_run SET sealed=false,result=NULL,content_hash=NULL WHERE id=$1",
    )
    .bind(successor.reference.run_id)
    .execute(&pool)
    .await
    .unwrap();
    domain(
        store
            .research_outcome_inventory(&extended)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_outcome_source_missing",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_outcomes_rejects_missing_predecessor_and_changed_input_result_plan_and_run_context(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let selected = view(&store, parent, 1, history.sources[1].as_of).await;
    let req = request(&[selected]);
    let expected = store.research_outcome_inventory(&req).await.unwrap();
    let id = expected
        .sources
        .iter()
        .find(|s| s.reference.version.kind == OutcomeRevisionKind::Initial)
        .unwrap()
        .reference
        .run_id;
    for statement in [
        "ALTER TABLE theme_outcome_run DISABLE TRIGGER USER",
        "ALTER TABLE theme_outcome_intent DISABLE TRIGGER USER",
        "ALTER TABLE theme_outcome_plan DISABLE TRIGGER USER",
        "ALTER TABLE theme_outcome_source DISABLE TRIGGER USER",
    ] {
        sqlx::query(statement).execute(&pool).await.unwrap();
    }
    let result: serde_json::Value =
        sqlx::query_scalar("SELECT result FROM theme_outcome_run WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let frozen: serde_json::Value =
        sqlx::query_scalar("SELECT frozen_input FROM theme_outcome_intent WHERE job_id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
    let plan: serde_json::Value =
        sqlx::query_scalar("SELECT content FROM theme_outcome_plan WHERE plan_hash=$1")
            .bind(
                &expected
                    .sources
                    .iter()
                    .find(|s| s.reference.run_id == id)
                    .unwrap()
                    .reference
                    .coordinate
                    .plan_hash,
            )
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query(
        "UPDATE theme_outcome_run SET sealed=false,result=NULL,content_hash=NULL WHERE id=$1",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    domain(
        store.research_outcome_inventory(&req).await.unwrap_err(),
        "context_conflict",
        "research_outcome_source_missing",
    );
    sqlx::query(
        "UPDATE theme_outcome_run SET sealed=true,result=$2,content_hash=prepared_hash WHERE id=$1",
    )
    .bind(id)
    .bind(&result)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("UPDATE theme_outcome_run SET result=jsonb_set(result,'{limitations}','[\"changed\"]') WHERE id=$1").bind(id).execute(&pool).await.unwrap();
    assert!(store.research_outcome_inventory(&req).await.is_err());
    sqlx::query("UPDATE theme_outcome_run SET result=$2 WHERE id=$1")
        .bind(id)
        .bind(&result)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_outcome_intent SET frozen_input=jsonb_set(frozen_input,'{build_fingerprint}',to_jsonb(repeat('f',64))) WHERE job_id=$1").bind(id).execute(&pool).await.unwrap();
    domain(
        store.research_outcome_inventory(&req).await.unwrap_err(),
        "context_conflict",
        "research_outcome_source_binding",
    );
    sqlx::query("UPDATE theme_outcome_intent SET frozen_input=$2 WHERE job_id=$1")
        .bind(id)
        .bind(&frozen)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_outcome_plan SET content=jsonb_set(content,'{content_hash}',to_jsonb(repeat('f',64))) WHERE plan_hash=$1").bind(plan["content_hash"].as_str().unwrap()).execute(&pool).await.unwrap();
    domain(
        store.research_outcome_inventory(&req).await.unwrap_err(),
        "context_conflict",
        "research_outcome_source_binding",
    );
    sqlx::query("UPDATE theme_outcome_plan SET content=$2 WHERE plan_hash=$1")
        .bind(plan["content_hash"].as_str().unwrap())
        .bind(&plan)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_outcome_run SET build_fingerprint=repeat('f',64) WHERE id=$1")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_outcome_inventory(&req).await.unwrap_err(),
        "context_conflict",
        "research_outcome_source_binding",
    );
    sqlx::query("UPDATE theme_outcome_run SET build_fingerprint=$2 WHERE id=$1")
        .bind(id)
        .bind(
            &expected
                .sources
                .iter()
                .find(|s| s.reference.run_id == id)
                .unwrap()
                .build_fingerprint,
        )
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        expected,
        store.research_outcome_inventory(&req).await.unwrap()
    );
    sqlx::query(
        "UPDATE theme_outcome_source SET report_hash=repeat('f',64) WHERE job_id=$1 AND ordinal=0",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    domain(
        store.research_outcome_inventory(&req).await.unwrap_err(),
        "context_conflict",
        "research_outcome_source_inventory",
    );
}
