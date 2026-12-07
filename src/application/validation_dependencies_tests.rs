//! Original synthetic row computations exercise binding; physical root authority uses existing PG.
use super::*;
use crate::{
    application::validation_cohorts::tests::common,
    domain::{
        research_dependencies::{ResearchDependencyKind, ResearchDependencyOverlap},
        research_isolation::ResearchIsolationReason,
        research_partitions::ResearchStage,
    },
};
use chrono::Duration;

fn position(row: &ComparisonSampleBinding) -> ResearchSamplePosition {
    ResearchSamplePosition {
        sample_id: row.sample_id.clone(),
        sample_hash: row.original_sample_hash.clone(),
        day: 0,
        candidate: row.ordinal,
        outcome: row.ordinal,
        partition: row.ordinal,
        isolation: row.ordinal,
    }
}

#[test]
fn every_original_stage_unknown_and_excluded_row_keeps_the_same_dependency_body() {
    let rows = common().bound_rows();
    assert!(rows.iter().any(|r| r.original().isolation.stage.is_none()));
    assert!(
        rows.iter()
            .any(|r| !r.original().dependency.partition_eligible)
    );
    assert!(
        rows.iter()
            .any(|r| r.original().isolation.interval.actual_label_end.is_none())
    );
    for stage in ResearchStage::ALL {
        assert!(
            rows.iter()
                .any(|r| r.original().isolation.stage == Some(stage))
        );
    }
    for row in rows {
        let original = row.original();
        let before = serde_json::to_vec(original).unwrap();
        verify_row(
            original.ordinal,
            original,
            &position(original),
            &original.partition,
            &original.isolation,
            &original.dependency,
        )
        .unwrap();
        assert_eq!(serde_json::to_vec(original).unwrap(), before);
    }
}

#[test]
fn original_position_hash_partition_and_complete_interval_are_not_interchangeable() {
    let bound = common().bound_row(51);
    let row = bound.original();
    let expected = position(row);
    for case in 0..9 {
        let mut changed = row.clone();
        match case {
            0 => changed.ordinal += 1,
            1 => changed.sample_id = "f".repeat(64),
            2 => changed.original_sample_hash = "f".repeat(64),
            3 => changed.snapshot_id = "f".repeat(64),
            4 => changed.partition.trigger.trigger_at += Duration::microseconds(1),
            5 => changed.isolation.interval.actual_label_end = None,
            6 => changed.isolation.interval.label_read_as_of = None,
            7 => changed.isolation.interval.population_member = !row.population_member,
            _ => changed
                .isolation
                .reasons
                .push(ResearchIsolationReason::UnknownLabelEnd),
        }
        assert_ne!(
            serde_json::to_vec(&changed).unwrap(),
            serde_json::to_vec(row).unwrap()
        );
        assert_eq!(
            verify_row(
                row.ordinal,
                &changed,
                &expected,
                &row.partition,
                &row.isolation,
                &row.dependency
            )
            .unwrap_err()
            .code(),
            "context_conflict"
        );
    }
    for case in 0..2 {
        let mut changed = expected.clone();
        if case == 0 {
            changed.sample_id = "e".repeat(64);
        } else {
            changed.sample_hash = "e".repeat(64);
        }
        assert!(
            verify_row(
                row.ordinal,
                row,
                &changed,
                &row.partition,
                &row.isolation,
                &row.dependency
            )
            .is_err()
        );
    }
}

#[test]
fn every_original_axis_combined_identity_eligibility_and_overlap_witness_must_match() {
    let bound = common().bound_row(51);
    let row = bound.original();
    for case in 0..8 {
        let mut changed = row.dependency.clone();
        match case {
            0 => changed.input.sample_id = "f".repeat(64),
            1 => changed.input.snapshot_id = "f".repeat(64),
            2..=4 => {
                let axis = [
                    ResearchDependencyKind::Lineage,
                    ResearchDependencyKind::Security,
                    ResearchDependencyKind::TimeBlock,
                ][case - 2];
                changed.groups.insert(axis, "f".repeat(64));
            }
            5 => changed.combined_group_id = "f".repeat(64),
            6 => changed.partition_eligible = !changed.partition_eligible,
            _ => changed
                .cross_partition_overlaps
                .push(ResearchDependencyOverlap {
                    kind: ResearchDependencyKind::Security,
                    group_id: "e".repeat(64),
                    later_stage: ResearchStage::Test,
                    later_sample_index: 99,
                    overlap_at: row.context.trigger_at,
                }),
        }
        assert_ne!(changed, row.dependency);
        assert_eq!(
            verify_row(
                row.ordinal,
                row,
                &position(row),
                &row.partition,
                &row.isolation,
                &changed
            )
            .unwrap_err()
            .code(),
            "context_conflict"
        );
    }
}
