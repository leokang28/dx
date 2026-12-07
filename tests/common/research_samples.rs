//! Complete sample preparation over actual sealed synthetic M1-M3 products.
use super::{
    research_sources::{drive_to, request, setup, view},
    *,
};
use dx::{
    application::{
        research_inputs::ResearchSourceRepository,
        research_samples::{PreparedResearchSamples, prepare_samples},
    },
    domain::{research_isolation::ResearchIsolationReason, research_partitions::ResearchStage},
};
use std::collections::BTreeSet;

#[sqlx::test(migrations = "./migrations")]
async fn research_samples_keep_complete_population_and_materialize_stable_global_ledgers(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let req = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    let source = store.research_source_index(&req).await.unwrap();
    let expected = source
        .candidates
        .iter()
        .flat_map(|d| d.samples.iter().map(|s| s.sample_id.clone()))
        .collect::<BTreeSet<_>>();
    let prepared = prepare_samples(&req, source, dx::BUILD_FINGERPRINT).unwrap();
    prepared.validate(&req).unwrap();
    let frozen = serde_json::to_vec(&prepared).unwrap();
    let restored: PreparedResearchSamples = serde_json::from_slice(&frozen).unwrap();
    restored.validate(&req).unwrap();
    assert_eq!(prepared.content_hash, restored.content_hash);
    assert_eq!(prepared.preparation.counts.registered, expected.len());
    assert_eq!(prepared.preparation.counts.stages.len(), 4);
    assert_eq!(
        prepared.preparation.counts.stages[&ResearchStage::Train].registered,
        0
    );
    assert!(
        prepared
            .preparation
            .samples
            .windows(2)
            .all(|p| p[0].sample_id < p[1].sample_id)
    );
    let mut seen = BTreeSet::new();
    let mut unknown = 0;
    let mut lineage_groups = std::collections::BTreeMap::new();
    let mut parent_edges = Vec::new();
    for plan in &prepared.preparation.batches {
        let batch = prepared.batch(plan.ordinal, &req.rules).unwrap();
        batch.validate_against(&prepared, &req.rules).unwrap();
        let mut changed = batch.clone();
        changed.samples[0].dependency.combined_group_id = "f".repeat(64);
        changed.samples[0].content_hash = changed.samples[0].fingerprint(&req.rules).unwrap();
        changed.content_hash = changed.fingerprint(&req.rules).unwrap();
        assert!(changed.validate_against(&prepared, &req.rules).is_err());
        let mut missing = batch.clone();
        missing.samples.pop();
        missing.content_hash = missing.fingerprint(&req.rules).unwrap();
        assert!(missing.validate_against(&prepared, &req.rules).is_err());
        assert_eq!(
            serde_json::to_vec(&batch).unwrap(),
            serde_json::to_vec(&restored.batch(plan.ordinal, &req.rules).unwrap()).unwrap()
        );
        assert_eq!(batch.samples.len(), plan.samples);
        assert_eq!(batch.content_hash, plan.content_hash);
        for row in batch.samples {
            lineage_groups.insert(
                row.candidate.snapshot.snapshot_id.clone(),
                row.dependency.groups
                    [&dx::domain::research_dependencies::ResearchDependencyKind::Lineage]
                    .clone(),
            );
            for parent in &row.candidate.snapshot.parents {
                parent_edges.push((
                    row.candidate.snapshot.snapshot_id.clone(),
                    parent.snapshot_id.clone(),
                ));
            }
            assert!(seen.insert(row.candidate.sample_id.clone()));
            assert_eq!(row.content_hash, row.fingerprint(&req.rules).unwrap());
            assert_eq!(row.candidate.sample_id, row.partition.trigger.sample_id);
            assert_eq!(
                row.outcome.coordinate.snapshot_id,
                row.candidate.snapshot.snapshot_id
            );
            assert_eq!(
                row.dependency,
                prepared.preparation.dependencies.samples[row.ordinal]
            );
            assert_eq!(
                row.isolation.partition_eligible,
                row.dependency.partition_eligible
            );
            assert_eq!(
                row.isolation.interval.population_member,
                row.candidate.population_member
            );
            unknown += usize::from(
                row.outcome
                    .label
                    .as_ref()
                    .is_some_and(|l| l.value.is_none()),
            );
        }
    }
    assert_eq!(seen, expected);
    let selected_edges = parent_edges
        .iter()
        .filter(|(_, parent)| lineage_groups.contains_key(parent))
        .collect::<Vec<_>>();
    assert!(
        !selected_edges.is_empty(),
        "fixture must contain selected cross-day parentage"
    );
    for (child, parent) in selected_edges {
        assert_eq!(lineage_groups[child], lineage_groups[parent]);
    }
    assert!(
        unknown > 0,
        "unknown labels must actually occur and remain in the batches"
    );
    assert_eq!(
        unknown,
        prepared
            .preparation
            .counts
            .stages
            .values()
            .map(|s| s.unknown_labels)
            .sum::<usize>()
    );
    assert!(
        prepared
            .batch(prepared.preparation.batches.len(), &req.rules)
            .is_err()
    );
    assert!(prepared.source.lineage.snapshots.len() >= prepared.preparation.samples.len());
    assert!(!prepared.source.capabilities.matrix.research_eligible);
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    let again = prepare_samples(
        &req,
        store.research_source_index(&req).await.unwrap(),
        dx::BUILD_FINGERPRINT,
    )
    .unwrap();
    assert_eq!(frozen, serde_json::to_vec(&again).unwrap());
}

#[sqlx::test(migrations = "./migrations")]
async fn research_samples_keep_business_and_outside_partitions_even_with_zero_eligible_samples(
    pool: PgPool,
) {
    let (store, req, _) =
        tokio::spawn(async move { super::research_lineage::business_fixture(&pool).await })
            .await
            .unwrap();
    let prepared = prepare_samples(
        &req,
        store.research_source_index(&req).await.unwrap(),
        dx::BUILD_FINGERPRINT,
    )
    .unwrap();
    assert_eq!(prepared.preparation.counts.outside_population, 1);
    let rows = prepared.batch(0, &req.rules).unwrap().samples;
    let original_candidates = rows
        .iter()
        .map(|r| {
            (
                r.candidate.sample_id.clone(),
                dx::domain::policy::content_hash(&r.candidate).unwrap(),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let business = rows
        .iter()
        .find(|r| !r.candidate.population_member)
        .unwrap();
    assert!(
        business
            .isolation
            .reasons
            .contains(&ResearchIsolationReason::OutsidePopulation)
    );
    assert!(!business.isolation.partition_eligible);
    let mut outside = req.clone();
    for p in [
        &mut outside.partitions.train,
        &mut outside.partitions.tune,
        &mut outside.partitions.calibration,
        &mut outside.partitions.test,
    ] {
        p.start += chrono::Duration::days(300);
        p.end += chrono::Duration::days(300);
        p.label_read_as_of += chrono::Duration::days(300);
    }
    let prepared = prepare_samples(
        &outside,
        store.research_source_index(&outside).await.unwrap(),
        dx::BUILD_FINGERPRINT,
    )
    .unwrap();
    let counts = &prepared.preparation.counts;
    assert!(counts.registered > 0);
    assert_eq!(counts.outside_partitions, counts.registered);
    assert!(
        counts
            .stages
            .values()
            .all(|s| s.registered == 0 && s.partition_eligible == 0)
    );
    let batch = prepared.batch(0, &outside.rules).unwrap();
    assert_eq!(batch.samples.len(), rows.len());
    for row in batch.samples {
        assert_eq!(
            dx::domain::policy::content_hash(&row.candidate).unwrap(),
            original_candidates[&row.candidate.sample_id]
        );
        assert!(row.outcome.label.is_none());
        assert!(
            row.isolation
                .reasons
                .contains(&ResearchIsolationReason::OutsidePartitions)
        );
        assert!(!row.isolation.partition_eligible);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn research_samples_reject_rehashed_missing_positions_changed_groups_and_batch_roots(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let req = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    let original = prepare_samples(
        &req,
        store.research_source_index(&req).await.unwrap(),
        dx::BUILD_FINGERPRINT,
    )
    .unwrap();
    let reject = |mut changed: PreparedResearchSamples| {
        changed.content_hash = changed.fingerprint(&req).unwrap();
        assert!(changed.validate(&req).is_err());
    };
    let mut changed = original.clone();
    changed.preparation.samples.pop();
    reject(changed);
    let mut changed = original.clone();
    changed.preparation.samples[0].outcome = usize::MAX;
    reject(changed);
    let mut changed = original.clone();
    changed
        .preparation
        .counts
        .stages
        .get_mut(&ResearchStage::Train)
        .unwrap()
        .partition_eligible = 1;
    reject(changed);
    let mut changed = original.clone();
    changed.preparation.dependencies.samples[0].combined_group_id = "f".repeat(64);
    reject(changed);
    let mut changed = original.clone();
    changed.preparation.batches[0].samples -= 1;
    assert!(changed.batch(0, &req.rules).is_err());
    reject(changed);
    let mut changed = original.clone();
    changed.preparation.samples[0].sample_hash = "f".repeat(64);
    changed.content_hash = changed.fingerprint(&req).unwrap();
    assert!(changed.batch(0, &req.rules).is_err());
    reject(changed);
}
