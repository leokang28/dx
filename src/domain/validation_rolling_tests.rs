//! Independent rolling cases; these raw unit fixtures are not physical source proofs.
use super::*;
use crate::domain::{
    research_isolation::{
        ResearchInformationInterval, ResearchIsolatedSample, ResearchIsolationReason,
    },
    research_request::ResearchPartition,
};
use ValidationRollingFitReason as R;
use std::sync::atomic::{AtomicUsize, Ordering};

fn at(n: i64) -> DateTime<Utc> {
    "2026-11-01T08:00:00Z".parse::<DateTime<Utc>>().unwrap() + chrono::Duration::days(n)
}
fn hash(n: usize) -> String {
    format!("{n:064x}")
}
fn parts(fold: usize) -> ResearchPartitions {
    let base = fold as i64 * 5;
    let p = |start, end| ResearchPartition {
        start: at(base + start),
        end: at(base + end),
        label_read_as_of: at(base + end),
    };
    ResearchPartitions {
        train: p(0, 3),
        tune: p(3, 4),
        calibration: p(4, 5),
        test: p(5, 6),
    }
}
fn row(
    ordinal: usize,
    observation: usize,
    stage: Option<ResearchStage>,
) -> ValidationDependencyObservation {
    let sample = hash(10_000 + ordinal);
    ValidationDependencyObservation {
        ordinal,
        sample_id: sample.clone(),
        sample_hash: hash(20_000 + ordinal),
        snapshot_id: hash(30_000 + ordinal),
        observation_id: hash(observation),
        session_date: at(5).date_naive(),
        combined_group: 0,
        isolation: ResearchIsolatedSample {
            interval: ResearchInformationInterval {
                sample_id: sample,
                trigger_at: at(5),
                population_member: true,
                label_hash: stage.map(|_| hash(2)),
                label_read_as_of: stage.map(|_| at(8)),
                actual_label_end: stage.map(|_| at(6)),
                temporal_eligible: stage.is_some(),
            },
            stage,
            purged_at: None,
            embargo_date: None,
            partition_eligible: stage.is_some(),
            reasons: vec![],
        },
        dependency_eligible: stage.is_some(),
        cross_partition_overlaps: vec![],
    }
}
fn clock(s: &RollingSource<'_>, r: Row) -> RollingClock {
    let cutoff = s
        .partitions
        .partition(s.rows[r.ordinal].isolation.stage.unwrap())
        .label_read_as_of;
    RollingClock {
        read_as_of: cutoff,
        version_visible: Some(cutoff),
        knowledge_floor: None,
        label_end: Some(cutoff),
        evidence_available: Some(cutoff),
        outcome_available: Some(cutoff),
        value_known: true,
        observed: true,
        temporal_eligible: true,
        research_eligible: false,
    }
}
fn run(s: &[RollingSource<'_>], final_source: usize) -> ValidationRollingAuditFacts {
    audit_rolling_sources(
        s,
        final_source,
        &|r| Ok(Some(clock(&s[r.source_index], r))),
        0,
        0,
        &|| Ok::<(), DomainError>(()),
    )
    .unwrap()
}
fn encoded(v: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(v).unwrap()
}

#[test]
fn earlier_unknowns_and_every_physical_variant_remain_when_later_training_becomes_known() {
    let (p0, p1) = (parts(0), parts(1));
    let mut early = vec![
        row(0, 1, Some(ResearchStage::Test)),
        row(1, 1, Some(ResearchStage::Test)),
    ];
    early[0].isolation.partition_eligible = false;
    early[0].isolation.interval.temporal_eligible = false;
    let later = vec![
        row(0, 1, Some(ResearchStage::Train)),
        row(1, 1, Some(ResearchStage::Train)),
        row(2, 2, Some(ResearchStage::Train)),
    ];
    let before = encoded(&early);
    let s = [
        RollingSource {
            fold: 0,
            main: true,
            partitions: &p0,
            rows: &early,
        },
        RollingSource {
            fold: 1,
            main: true,
            partitions: &p1,
            rows: &later,
        },
    ];
    let r = audit_rolling_sources(
        &s,
        1,
        &|r| {
            let mut c = clock(&s[r.source_index], r);
            if r.ordinal == 1 {
                c.value_known = false;
                c.temporal_eligible = false;
            }
            Ok(Some(c))
        },
        0,
        0,
        &|| Ok::<(), DomainError>(()),
    )
    .unwrap();
    assert_eq!(r.sources[1].reused_train_rows, 2);
    assert_eq!(r.sources[1].eligible_reused_train_rows, 1);
    assert_eq!(r.sources[1].unknown_reused_train_rows, 1);
    assert_eq!(r.observations[0].members.len(), 4);
    assert_eq!(r.observations[1].members.len(), 1);
    assert!(
        r.observations[0]
            .fitting
            .iter()
            .all(|r| r.earlier_test_rows == 2
                && r.earlier_main_test_rows == 2
                && r.earlier_test_source_mask == 1)
    );
    assert!(!r.observations[0].fitting[0].original_research_eligible);
    assert_eq!(before, encoded(&early));
}

#[test]
fn sensitivity_and_duplicate_tests_keep_separate_counts_without_inflating_main_tests() {
    let (p0, p1, p2) = (parts(0), parts(1), parts(2));
    let main: Vec<_> = (0..2)
        .map(|i| row(i, 1, Some(ResearchStage::Test)))
        .collect();
    let sensitivity: Vec<_> = (0..3)
        .map(|i| row(i, 1, Some(ResearchStage::Test)))
        .collect();
    let train: Vec<_> = (0..4)
        .map(|i| row(i, 1, Some(ResearchStage::Train)))
        .collect();
    let last = vec![row(0, 99, Some(ResearchStage::Test))];
    let s = [
        RollingSource {
            fold: 0,
            main: true,
            partitions: &p0,
            rows: &main,
        },
        RollingSource {
            fold: 0,
            main: false,
            partitions: &p0,
            rows: &sensitivity,
        },
        RollingSource {
            fold: 1,
            main: true,
            partitions: &p1,
            rows: &train,
        },
        RollingSource {
            fold: 2,
            main: true,
            partitions: &p2,
            rows: &last,
        },
    ];
    let r = run(&s, 3);
    let group = &r.observations[0];
    assert_eq!(group.members.len(), 9);
    assert_eq!(
        group
            .test_sources
            .iter()
            .map(|t| (t.source_index, t.physical_rows))
            .collect::<Vec<_>>(),
        vec![(0, 2), (1, 3)]
    );
    assert!(group.fitting.iter().all(|f| f.earlier_test_rows == 5
        && f.earlier_main_test_rows == 2
        && f.earlier_test_source_mask == 3));
    assert_eq!(r.sources[2].eligible_reused_train_rows, 4);
    assert_eq!(r.observations[1].final_test_rows, 1);
}

#[test]
fn exact_cutoff_all_missing_clocks_and_one_microsecond_late_have_distinct_reasons() {
    let p = parts(1);
    let original = row(0, 1, Some(ResearchStage::Train));
    let source = RollingSource {
        fold: 1,
        main: true,
        partitions: &p,
        rows: std::slice::from_ref(&original),
    };
    let r = Row {
        source_index: 0,
        ordinal: 0,
    };
    let cutoff = p.train.label_read_as_of;
    assert!(
        assess_clock(&original, Some(clock(&source, r)), cutoff, false)
            .unwrap()
            .2
            .is_empty()
    );
    for (n, expected) in [
        R::VersionNotVisible,
        R::CorrectionNotKnown,
        R::LabelNotEnded,
        R::EvidenceNotAvailable,
        R::OutcomeNotAvailable,
    ]
    .into_iter()
    .enumerate()
    {
        let mut c = clock(&source, r);
        let late = Some(cutoff + chrono::Duration::microseconds(1));
        match n {
            0 => c.version_visible = late,
            1 => c.knowledge_floor = late,
            2 => c.label_end = late,
            3 => c.evidence_available = late,
            _ => c.outcome_available = late,
        }
        assert_eq!(
            assess_clock(&original, Some(c), cutoff, false).unwrap().2,
            vec![expected]
        );
    }
    let mut c = clock(&source, r);
    c.version_visible = None;
    c.label_end = None;
    c.evidence_available = None;
    c.outcome_available = None;
    c.value_known = false;
    c.observed = false;
    c.temporal_eligible = false;
    assert_eq!(
        assess_clock(&original, Some(c), cutoff, false).unwrap().2,
        vec![
            R::UnknownValue,
            R::NotObserved,
            R::MissingSelectedVersion,
            R::UnknownLabelEnd,
            R::UnknownEvidenceAvailability,
            R::UnknownOutcomeAvailability,
            R::OriginalLabelNotTemporal
        ]
    );
    assert_eq!(
        assess_clock(&original, None, cutoff, false).unwrap().2,
        vec![R::MissingLabel]
    );
    let mut c = clock(&source, r);
    c.read_as_of += chrono::Duration::microseconds(1);
    assert!(assess_clock(&original, Some(c), cutoff, false).is_err());
    let mut c = clock(&source, r);
    c.label_end = Some(cutoff + chrono::Duration::nanoseconds(1));
    assert_eq!(
        assess_clock(&original, Some(c), cutoff, false)
            .unwrap_err()
            .code,
        "invalid_timestamp"
    );
}

#[test]
fn original_purging_embargo_population_and_dependency_exclusions_survive_known_clocks() {
    let p = parts(1);
    for reason in [
        ResearchIsolationReason::PurgedNextPartition,
        ResearchIsolationReason::EmbargoSession,
        ResearchIsolationReason::OutsidePopulation,
    ] {
        let mut original = row(0, 1, Some(ResearchStage::Train));
        original.isolation.partition_eligible = false;
        original.isolation.reasons.push(reason);
        original.dependency_eligible = false;
        let before = encoded(&original);
        let source = RollingSource {
            fold: 1,
            main: true,
            partitions: &p,
            rows: std::slice::from_ref(&original),
        };
        let result = assess_clock(
            &original,
            Some(clock(
                &source,
                Row {
                    source_index: 0,
                    ordinal: 0,
                },
            )),
            p.train.label_read_as_of,
            false,
        )
        .unwrap();
        assert_eq!(
            result.2,
            vec![R::OriginalIsolationExcluded, R::OriginalDependencyExcluded]
        );
        assert_eq!(before, encoded(&original));
    }
}

#[test]
fn final_semantic_holdout_intersection_keeps_all_three_fitting_purposes_even_when_excluded() {
    let (p0, p1) = (parts(0), parts(1));
    let mut fit = vec![
        row(0, 1, Some(ResearchStage::Train)),
        row(1, 1, Some(ResearchStage::Tune)),
        row(2, 1, Some(ResearchStage::Calibration)),
        row(3, 1, None),
    ];
    fit[1].isolation.partition_eligible = false;
    fit[2].dependency_eligible = false;
    let final_test = vec![
        row(0, 1, Some(ResearchStage::Test)),
        row(1, 1, Some(ResearchStage::Test)),
    ];
    let s = [
        RollingSource {
            fold: 0,
            main: true,
            partitions: &p0,
            rows: &fit,
        },
        RollingSource {
            fold: 1,
            main: true,
            partitions: &p1,
            rows: &final_test,
        },
    ];
    let result = run(&s, 1);
    let g = &result.observations[0];
    assert_eq!(g.members.len(), 6);
    assert_eq!(g.final_test_rows, 2);
    assert_eq!(g.fitting.len(), 3);
    assert!(g.fitting.iter().all(|f| f.final_holdout_overlap
        && !f.time_and_isolation_eligible
        && f.reasons.contains(&R::FinalHoldoutObservation)));
    assert_eq!(result.sources[0].final_holdout_fitting_rows, 3);
    assert_eq!(result.sources[0].reused_train_rows, 0);
}

#[test]
fn same_fold_and_future_tests_do_not_flow_back_into_earlier_training() {
    let p = [parts(0), parts(1), parts(2), parts(3)];
    let early = vec![row(0, 1, Some(ResearchStage::Test))];
    let same = vec![row(0, 1, Some(ResearchStage::Test))];
    let train = vec![row(0, 1, Some(ResearchStage::Train))];
    let future = vec![row(0, 1, Some(ResearchStage::Test))];
    let s = [
        RollingSource {
            fold: 0,
            main: true,
            partitions: &p[0],
            rows: &early,
        },
        RollingSource {
            fold: 1,
            main: true,
            partitions: &p[1],
            rows: &same,
        },
        RollingSource {
            fold: 1,
            main: false,
            partitions: &p[1],
            rows: &train,
        },
        RollingSource {
            fold: 2,
            main: true,
            partitions: &p[2],
            rows: &future,
        },
        RollingSource {
            fold: 3,
            main: true,
            partitions: &p[3],
            rows: &[],
        },
    ];
    let r = run(&s, 4);
    let f = &r.observations[0].fitting[0];
    assert_eq!(f.earlier_test_rows, 1);
    assert_eq!(f.earlier_test_source_mask, 1);
    assert!(f.time_and_isolation_eligible);
    assert_eq!(r.observations[0].test_sources.len(), 3);
}

#[test]
fn large_duplicate_observation_keeps_linear_membership_instead_of_test_train_pairs() {
    let n = 16_384;
    let (p0, p1) = (parts(0), parts(1));
    let early: Vec<_> = (0..n)
        .map(|i| row(i, 1, Some(ResearchStage::Test)))
        .collect();
    let later: Vec<_> = (0..n)
        .map(|i| row(i, 1, Some(ResearchStage::Train)))
        .collect();
    let reserved = encoded_size(
        &(&early, &later),
        ValidationRules::baseline().maximum_frozen_bytes,
    )
    .unwrap();
    let s = [
        RollingSource {
            fold: 0,
            main: true,
            partitions: &p0,
            rows: &early,
        },
        RollingSource {
            fold: 1,
            main: true,
            partitions: &p1,
            rows: &later,
        },
    ];
    let r = audit_rolling_sources(
        &s,
        1,
        &|r| Ok(Some(clock(&s[r.source_index], r))),
        0,
        reserved,
        &|| Ok::<(), DomainError>(()),
    )
    .unwrap();
    assert_eq!(r.observations.len(), 1);
    assert_eq!(r.observations[0].members.len(), 2 * n);
    assert_eq!(r.observations[0].fitting.len(), n);
    assert_eq!(r.observations[0].test_sources.len(), 1);
    assert_eq!(r.sources[1].eligible_reused_train_rows, n);
    assert!(
        r.observations[0]
            .fitting
            .iter()
            .all(|f| f.earlier_test_rows == n)
    );
    assert!(r.reference_visits < 10 * (2 * n));
}

#[test]
fn zero_ranges_keep_all_sources_without_manufacturing_observations_or_label_reads() {
    let (p0, p1) = (parts(0), parts(1));
    let s = [
        RollingSource {
            fold: 0,
            main: true,
            partitions: &p0,
            rows: &[],
        },
        RollingSource {
            fold: 1,
            main: true,
            partitions: &p1,
            rows: &[],
        },
    ];
    let r = audit_rolling_sources(
        &s,
        1,
        &|_| panic!("zero source has no labels"),
        0,
        0,
        &|| Ok::<(), DomainError>(()),
    )
    .unwrap();
    assert!(r.observations.is_empty());
    assert_eq!(r.sources.len(), 2);
    assert!(
        r.sources
            .iter()
            .all(|s| s.registered_rows == 0 && s.reused_train_rows == 0)
    );
}

#[test]
fn joint_budget_cumulative_visits_and_every_small_cancellation_leave_sources_unchanged() {
    let (p0, p1) = (parts(0), parts(1));
    let early = vec![row(0, 1, Some(ResearchStage::Test))];
    let later = vec![row(0, 1, Some(ResearchStage::Train))];
    let before = encoded(&(&early, &later));
    let s = [
        RollingSource {
            fold: 0,
            main: true,
            partitions: &p0,
            rows: &early,
        },
        RollingSource {
            fold: 1,
            main: true,
            partitions: &p1,
            rows: &later,
        },
    ];
    let get = |r: Row| Ok(Some(clock(&s[r.source_index], r)));
    let check = || Ok::<(), DomainError>(());
    let make = |v, b| audit_rolling_sources(&s, 1, &get, v, b, &check);
    let visits = make(0, 0).unwrap().reference_visits;
    let max = ValidationRules::baseline().maximum_visits;
    assert_eq!(make(max - visits, 0).unwrap().reference_visits, max);
    assert!(make(max - visits + 1, 0).is_err());
    assert!(make(usize::MAX, 0).is_err());
    assert!(make(0, usize::MAX).is_err());
    let (mut lo, mut hi) = (0, ValidationRules::baseline().maximum_frozen_bytes);
    while lo + 1 < hi {
        let mid = (lo + hi) / 2;
        if make(0, mid).is_ok() {
            lo = mid
        } else {
            hi = mid
        }
    }
    assert!(make(0, lo).is_ok());
    assert!(make(0, lo + 1).is_err());
    let calls = AtomicUsize::new(0);
    audit_rolling_sources(&s, 1, &get, 0, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        check()
    })
    .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        let result = audit_rolling_sources(&s, 1, &get, 0, 0, &|| {
            if at.fetch_add(1, Ordering::SeqCst) == stop {
                Err(DomainError::new("cancelled", "synthetic", "original kept"))
            } else {
                check()
            }
        });
        assert_eq!(result.unwrap_err().code, "cancelled");
        assert_eq!(encoded(&(&early, &later)), before);
    }
}

#[test]
fn count_and_identity_errors_reject_instead_of_truncating() {
    let p = parts(0);
    let mut rows = vec![row(1, 1, Some(ResearchStage::Test))];
    let check = || Ok::<(), DomainError>(());
    let get = |_| Ok(None);
    assert!(
        audit_rolling_sources(
            &[RollingSource {
                fold: 0,
                main: true,
                partitions: &p,
                rows: &rows
            }],
            0,
            &get,
            0,
            0,
            &check
        )
        .is_err()
    );
    rows[0].ordinal = 0;
    rows[0].observation_id = "invalid".into();
    assert!(
        audit_rolling_sources(
            &[RollingSource {
                fold: 0,
                main: true,
                partitions: &p,
                rows: &rows
            }],
            0,
            &get,
            0,
            0,
            &check
        )
        .is_err()
    );
    assert!(audit_rolling_sources(&[], 0, &get, 0, 0, &check).is_err());
    let n = ValidationRules::baseline().maximum_samples;
    let rows: Vec<_> = (0..n)
        .map(|i| row(i, 1, Some(ResearchStage::Test)))
        .collect();
    let reserved = encoded_size(&rows, ValidationRules::baseline().maximum_frozen_bytes).unwrap();
    let r = audit_rolling_sources(
        &[RollingSource {
            fold: 0,
            main: true,
            partitions: &p,
            rows: &rows,
        }],
        0,
        &get,
        0,
        reserved,
        &check,
    )
    .unwrap();
    assert_eq!(r.observations[0].members.len(), n);
    assert_eq!(r.observations[0].final_test_rows, n);
    let too_many: Vec<_> = (0..5)
        .map(|_| RollingSource {
            fold: 0,
            main: true,
            partitions: &p,
            rows: &rows,
        })
        .collect();
    assert_eq!(
        audit_rolling_sources(&too_many, 0, &get, 0, reserved, &check)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
}
