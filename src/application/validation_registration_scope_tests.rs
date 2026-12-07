use super::*;
use crate::domain::{
    episode_contract::{
        EpisodeRules, EpisodeTransition,
        tests::{context, observation},
    },
    outcome_access::OutcomeTarget,
    research_request::{ResearchMetric, ResearchPartition},
};
use std::sync::atomic::{AtomicUsize, Ordering};
fn partitions() -> ResearchPartitions {
    let part = |n: u32| ResearchPartition {
        start: context(n, 0).as_of,
        end: context(n + 1, 0).as_of,
        label_read_as_of: context(n + 1, 0).as_of,
    };
    ResearchPartitions {
        train: part(1),
        tune: part(2),
        calibration: part(3),
        test: part(4),
    }
}
fn target() -> ValidationObservationTarget {
    ValidationObservationTarget {
        horizon: 3,
        metric: ResearchMetric::Outcome {
            target: OutcomeTarget::AnalysisPriceReturn,
        },
    }
}
fn snapshot(day: u32, name: &str) -> EpisodeSnapshot {
    EpisodeSnapshot::new(
        context(day, 0),
        observation(name, &["000001.SZ"]),
        EpisodeTransition::Started,
        vec![],
        &EpisodeRules::baseline(),
    )
    .unwrap()
}
fn project(s: &[EpisodeSnapshot]) -> ([usize; 5], ValidationTestObservationScope) {
    project_rows(
        target(),
        &partitions(),
        &s.iter().collect::<Vec<_>>(),
        0,
        &mut 0,
        &|| Ok(()),
    )
    .unwrap()
}

#[test]
fn all_five_purposes_and_half_open_endpoints_preserve_physical_rows() {
    let mut rows: Vec<_> = (1..=5).map(|d| snapshot(d, "original")).collect();
    rows.push(rows[3].clone());
    let (counts, scope) = project(&rows);
    assert_eq!(counts, [1, 1, 1, 2, 1]);
    assert_eq!(scope.physical_rows(), 2);
    assert_eq!(scope.observations().len(), 1);
    let s = &rows[3];
    let key = content_hash(&(
        "validation-daily-observation-v1",
        s.context.session_date,
        &s.observation.origin,
        &s.observation.members,
    ))
    .unwrap();
    assert_eq!(scope.observations()[0].observation_id, key);
    assert_eq!(
        scope.observation_scope_hash(),
        content_hash(&(
            "m4-validation-test-observations-v1",
            target(),
            scope.observations()
        ))
        .unwrap()
    );
}
#[test]
fn original_observation_set_does_not_change_with_order_or_duplicate_rows() {
    let a = snapshot(4, "A");
    let b = snapshot(4, "B");
    let (_, left) = project(&[a.clone(), b.clone(), a.clone()]);
    let (_, right) = project(&[b, a]);
    assert_eq!((left.physical_rows(), right.physical_rows()), (3, 2));
    assert_eq!(left.observations(), right.observations());
    assert_eq!(
        left.observation_scope_hash(),
        right.observation_scope_hash()
    );
}
#[test]
fn an_empty_test_keeps_other_purposes_and_a_real_zero_scope() {
    let (counts, scope) = project(&[snapshot(1, "train"), snapshot(5, "outside")]);
    assert_eq!(counts, [1, 0, 0, 0, 1]);
    assert_eq!(scope.physical_rows(), 0);
    assert!(scope.observations().is_empty());
    let (empty, zero) = project(&[]);
    assert_eq!(empty, [0; 5]);
    assert_eq!(
        scope.observation_scope_hash(),
        zero.observation_scope_hash()
    );
}
#[test]
fn processing_identity_is_not_a_new_observation_but_trigger_still_controls_membership() {
    let original = snapshot(4, "same");
    let mut ctx = context(4, 1);
    ctx.build_fingerprint = "e".repeat(64);
    ctx.as_of += chrono::Duration::minutes(1);
    let changed = EpisodeSnapshot::new(
        ctx,
        original.observation.clone(),
        EpisodeTransition::Started,
        vec![],
        &EpisodeRules::baseline(),
    )
    .unwrap();
    let (_, a) = project(&[original]);
    let (_, b) = project(&[changed]);
    assert_eq!(a.observation_scope_hash(), b.observation_scope_hash());
    let moved = snapshot(5, "same");
    let (_, c) = project(&[moved]);
    assert_eq!(c.physical_rows(), 0);
}
#[test]
fn exact_source_row_limit_keeps_all_duplicates_and_refuses_the_next_row() {
    let row = snapshot(4, "capacity");
    let maximum = ValidationRules::baseline().maximum_samples;
    let mut rows = vec![&row; maximum];
    let (counts, scope) =
        project_rows(target(), &partitions(), &rows, 0, &mut 0, &|| Ok(())).unwrap();
    assert_eq!(counts[3], maximum);
    assert_eq!(scope.physical_rows(), maximum);
    assert_eq!(scope.observations().len(), 1);
    rows.push(&row);
    assert_eq!(
        project_rows(target(), &partitions(), &rows, 0, &mut 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}
#[test]
fn every_small_projection_cancel_point_and_cumulative_limit_refuse_partial_output() {
    let original = snapshot(4, "cancel");
    let rows = [&original];
    let calls = AtomicUsize::new(0);
    project_rows(target(), &partitions(), &rows, 0, &mut 7, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let count = AtomicUsize::new(0);
        let error = project_rows(target(), &partitions(), &rows, 0, &mut 7, &|| {
            if count.fetch_add(1, Ordering::SeqCst) == stop {
                Err(crate::application::error::AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error.code(), "work_timeout");
    }
    let mut rules = ValidationRules::baseline();
    assert_eq!(
        project_rows(
            target(),
            &partitions(),
            &rows,
            rules.maximum_frozen_bytes,
            &mut 0,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        project_rows(
            target(),
            &partitions(),
            &rows,
            0,
            &mut rules.maximum_visits,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
}
