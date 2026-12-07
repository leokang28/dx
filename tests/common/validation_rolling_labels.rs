//! Reuse actual original full/empty and nonempty-Test sources; no new SQLx fixture.
use dx::{
    application::{
        error::AppError,
        research_runs::ResearchRegistration,
        validation_dependencies::ValidationDependencySource,
        validation_dependency_projection::ValidationDependencyProjection,
        validation_rolling_labels::{
            ValidationRollingLabelSource, project_validation_rolling_labels,
        },
    },
    domain::{policy::content_hash, validation_rules::ValidationRules},
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn assert_original_labels(
    source: &ValidationDependencySource<'_>,
    projection: &ValidationDependencyProjection,
    original: &ResearchRegistration,
    reserved: usize,
) -> ValidationRollingLabelSource {
    let before = content_hash(&(original, source, projection)).unwrap();
    let make = |visits, held, check: &(dyn Fn() -> dx::application::error::Result<()> + Sync)| {
        project_validation_rolling_labels(source, projection, visits, held, check)
    };
    let calls = AtomicUsize::new(0);
    let result = make(7, reserved, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let cancellation_checks = calls.load(Ordering::SeqCst);
    let prepared = &original.prepared;
    assert_eq!(result.source_hash(), source.source_hash());
    assert_eq!(result.dependency_source_hash(), source.content_hash());
    assert_eq!(result.projection_hash(), projection.content_hash());
    assert_eq!(result.preparation_hash(), prepared.content_hash);
    assert_eq!(
        result.partition_hash(),
        prepared.preparation.partitions.content_hash
    );
    assert_eq!(
        result.isolation_hash(),
        prepared.preparation.isolation.content_hash
    );
    assert_eq!(
        result.dependency_hash(),
        prepared.preparation.dependencies.content_hash
    );
    assert_eq!(result.original_source_hash(), prepared.source.content_hash);
    assert_eq!(
        result.outcomes_hash(),
        prepared.source.outcomes.content_hash
    );
    assert_eq!(result.target(), &original.request.target);
    assert_eq!(result.partitions(), &original.request.partitions);
    assert_eq!(result.isolation(), &original.request.isolation);
    assert_eq!(result.original_counts(), &prepared.preparation.counts);
    assert_eq!(result.rows().len(), prepared.preparation.samples.len());
    for (ordinal, row) in result.rows().iter().enumerate() {
        let p = &prepared.preparation.samples[ordinal];
        let label = &prepared.source.outcomes.labels[p.outcome];
        assert_eq!(row.ordinal, ordinal);
        assert_eq!(row.sample_id, p.sample_id);
        assert_eq!(row.sample_hash, p.sample_hash);
        assert_eq!(
            row.observation_id,
            projection.facts().rows[ordinal].observation_id
        );
        assert_eq!(row.coordinate, label.coordinate);
        assert_eq!(row.stage, label.stage);
        assert_eq!(row.outcome_index, p.outcome);
        match (&row.label, &label.label) {
            (None, None) => assert!(row.stage.is_none()),
            (Some(clock), Some(label)) => {
                assert_eq!(clock.label_hash, label.content_hash);
                assert_eq!(clock.selection_hash, label.selection.content_hash);
                assert_eq!(clock.label_read_as_of, label.selection.label_read_as_of);
                assert_eq!(clock.absence, label.selection.absence);
                assert_eq!(clock.actual_label_end, label.actual_label_end);
                assert_eq!(clock.status, label.status);
                assert_eq!(clock.value_known, label.value.is_some());
                assert_eq!(clock.temporal_eligible, label.temporal_eligible);
                assert_eq!(clock.research_eligible, label.research_eligible);
                assert_eq!(clock.reasons, label.reasons);
                assert_eq!(
                    clock.required_evidence_available_at,
                    label.required_evidence_available_at
                );
                assert_eq!(clock.outcome_available_at, label.outcome_available_at);
                assert_eq!(clock.latest_received_at, label.latest_received_at);
                match (&clock.selected, &label.selection.selected) {
                    (None, None) => assert!(clock.absence.is_some()),
                    (Some(selected), Some(original)) => {
                        assert_eq!(selected.run_id, original.run_id);
                        assert_eq!(selected.result_hash, original.result_hash);
                        assert_eq!(selected.version, original.version);
                        assert_eq!(selected.knowledge_floor, original.version.knowledge_floor());
                    }
                    _ => panic!("original version presence changed"),
                }
            }
            _ => panic!("original label presence changed"),
        }
    }
    let again = make(
        result.reference_visits(),
        reserved + result.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&again).unwrap()
    );
    assert!(again.reference_visits() > result.reference_visits());
    let both = result.retained_bytes() + again.retained_bytes();
    for stop in [0, cancellation_checks / 2, cancellation_checks - 1] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            make(7, reserved + both, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
    assert_eq!(
        make(0, usize::MAX, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(
        make(
            ValidationRules::baseline().maximum_visits,
            reserved + both,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        before,
        content_hash(&(original, source, projection)).unwrap()
    );
    result
}
