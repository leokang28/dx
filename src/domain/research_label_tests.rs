//! Deterministic synthetic outcome chains; no assertion of real research eligibility.
use super::{
    outcome_access::OutcomeTarget,
    outcome_context::OutcomeContexts,
    outcome_input_tests::fixture,
    outcome_measure::OutcomeStatus,
    outcome_plan::session_close,
    outcome_result::{OutcomeResult, calculate_outcomes},
    outcome_rules::OutcomeRules,
    outcome_version::{OutcomeData, OutcomePrevious, OutcomeRevisionKind, OutcomeVersion},
    research_label_versions::{
        ResearchOutcomeVersion, ResearchVersionAbsence, select_label_version,
    },
    research_labels::{ResearchLabelValue, project_label},
    research_request::{
        FrozenPoolMetric, ResearchComparison, ResearchMetric, ResearchResponse, ResearchTarget,
    },
    research_rules::ResearchRules,
};
use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

fn data() -> OutcomeData {
    OutcomeData {
        input: fixture(),
        contexts: OutcomeContexts::default(),
    }
}
fn initial(data: &OutcomeData) -> OutcomeResult {
    calculate_outcomes(
        data,
        &OutcomeVersion {
            kind: OutcomeRevisionKind::Initial,
            previous: None,
            visible_from: data.input.evaluation_as_of,
            correction_known_at: None,
            reason: "synthetic initial".into(),
        },
        &OutcomeRules::baseline(),
        &mut || Ok(()),
    )
    .unwrap()
}
fn successor(
    id: Uuid,
    previous: &OutcomeResult,
    data: &OutcomeData,
    kind: OutcomeRevisionKind,
) -> OutcomeResult {
    calculate_outcomes(
        data,
        &OutcomeVersion {
            kind,
            previous: Some(OutcomePrevious {
                run_id: id,
                result_hash: previous.content_hash.clone(),
                plan_hash: previous.plan.content_hash.clone(),
                evaluation_as_of: previous.evaluation_as_of,
                visible_from: previous.version.visible_from,
                correction_floor: previous.version.knowledge_floor(),
            }),
            visible_from: data.input.evaluation_as_of,
            correction_known_at: (kind == OutcomeRevisionKind::Correction)
                .then_some(data.input.evaluation_as_of),
            reason: "synthetic successor".into(),
        },
        &OutcomeRules::baseline(),
        &mut || Ok(()),
    )
    .unwrap()
}
fn reference(id: u128, result: &OutcomeResult) -> ResearchOutcomeVersion {
    ResearchOutcomeVersion::from_result(Uuid::from_u128(id), result).unwrap()
}
fn target(metric: ResearchMetric) -> ResearchTarget {
    ResearchTarget {
        metric,
        horizon: 1,
        response: ResearchResponse::Continuous {},
    }
}
fn returns() -> ResearchTarget {
    target(ResearchMetric::Outcome {
        target: OutcomeTarget::AnalysisPriceReturn,
    })
}
fn selection(
    versions: &[ResearchOutcomeVersion],
    at: DateTime<Utc>,
) -> super::research_label_versions::ResearchLabelSelection {
    select_label_version(
        &versions[0].coordinate,
        versions,
        at,
        &ResearchRules::baseline(),
    )
    .unwrap()
}

#[test]
fn pending_and_late_completion_do_not_backfill_training_or_turn_unknown_into_negative() {
    let full = data();
    let mut early = full.clone();
    early.input.evaluation_as_of = early.input.plan.candidate.trigger_at;
    early.input.days.truncate(1);
    let pending = initial(&early);
    let completed = successor(
        Uuid::from_u128(1),
        &pending,
        &full,
        OutcomeRevisionKind::Completion,
    );
    let versions = vec![reference(1, &pending), reference(2, &completed)];
    let cutoff = completed.version.visible_from - Duration::microseconds(1);
    let before = selection(&versions, cutoff);
    assert_eq!(before.selected.as_ref().unwrap().run_id, Uuid::from_u128(1));
    let binary = ResearchTarget {
        response: ResearchResponse::Binary {
            comparison: ResearchComparison::Ge,
            threshold: "0".into(),
        },
        ..returns()
    };
    let label = project_label(&before, Some(&pending), &binary).unwrap();
    assert_eq!(label.status, Some(OutcomeStatus::Pending));
    assert!(label.value.is_none());
    assert!(!label.temporal_eligible);
    assert!(project_label(&before, Some(&completed), &binary).is_err());
    let at = selection(&versions, completed.version.visible_from);
    let label = project_label(&at, Some(&completed), &binary).unwrap();
    assert_eq!(
        label.value,
        Some(ResearchLabelValue::Binary {
            measurement: "0".into(),
            positive: true
        })
    );
    assert!(label.temporal_eligible);
    assert!(!label.research_eligible);
    // Fixed selection does not consult today's clock or newly available source values.
    assert_eq!(before, selection(&versions, cutoff));
}

#[test]
fn exact_availability_cutoff_retains_late_actual_receipt_and_decimal_thresholds() {
    let mut d = data();
    let date = d.input.plan.windows[0].end_date.unwrap();
    let end = session_close(date).unwrap();
    d.input.evaluation_as_of = end;
    d.input.days.retain(|day| day.session_date <= date);
    d.input
        .days
        .last_mut()
        .unwrap()
        .report
        .as_mut()
        .unwrap()
        .as_of = end;
    let result = initial(&d);
    let versions = vec![reference(10, &result)];
    let before = selection(&versions, end - Duration::microseconds(1));
    assert_eq!(
        before.absence,
        Some(ResearchVersionAbsence::NoVisibleVersion)
    );
    assert!(
        project_label(&before, None, &returns())
            .unwrap()
            .value
            .is_none()
    );
    let selected = selection(&versions, end);
    let label = project_label(&selected, Some(&result), &returns()).unwrap();
    assert!(label.temporal_eligible);
    assert_eq!(label.actual_label_end, Some(end));
    assert!(label.latest_received_at.unwrap() > end);
    assert!(!label.research_eligible);
    for (comparison, threshold, expected) in [
        (ResearchComparison::Gt, "0", false),
        (ResearchComparison::Ge, "0.000", true),
        (ResearchComparison::Lt, "0", false),
        (ResearchComparison::Le, "0", true),
        (ResearchComparison::Gt, "-0.000000000001", true),
        (ResearchComparison::Ge, "0.000000000001", false),
    ] {
        let target = ResearchTarget {
            response: ResearchResponse::Binary {
                comparison,
                threshold: threshold.into(),
            },
            ..returns()
        };
        let label = project_label(&selected, Some(&result), &target).unwrap();
        assert_eq!(
            label.value,
            Some(ResearchLabelValue::Binary {
                measurement: "0".into(),
                positive: expected
            })
        );
    }
}

#[test]
fn correction_floor_and_unknown_latest_version_are_preserved_without_favorable_selection() {
    let mut d = data();
    let original = initial(&d);
    d.input.evaluation_as_of += Duration::days(1);
    d.input.days[1].observations[0].quote = None;
    let corrected = successor(
        Uuid::from_u128(20),
        &original,
        &d,
        OutcomeRevisionKind::Correction,
    );
    let floor = d.input.evaluation_as_of;
    d.input.evaluation_as_of += Duration::days(1);
    let completed = successor(
        Uuid::from_u128(21),
        &corrected,
        &d,
        OutcomeRevisionKind::Completion,
    );
    let mut versions = vec![
        reference(20, &original),
        reference(21, &corrected),
        reference(22, &completed),
    ];
    let old = selection(&versions, floor - Duration::microseconds(1));
    assert_eq!(old.selected.as_ref().unwrap().run_id, Uuid::from_u128(20));
    let selected = selection(&versions, d.input.evaluation_as_of);
    assert_eq!(
        selected
            .selected
            .as_ref()
            .unwrap()
            .version
            .knowledge_floor(),
        Some(floor)
    );
    let label = project_label(&selected, Some(&completed), &returns()).unwrap();
    assert_eq!(label.status, Some(OutcomeStatus::Incomplete));
    assert!(label.value.is_none());
    assert_eq!(label.sample_count, Some(2));
    assert_eq!(label.denominator, Some(3));
    versions.reverse();
    assert_eq!(selected, selection(&versions, d.input.evaluation_as_of));
    let mut broken = versions.clone();
    broken[0]
        .version
        .previous
        .as_mut()
        .unwrap()
        .correction_floor = None;
    assert!(
        select_label_version(
            &selected.coordinate,
            &broken,
            d.input.evaluation_as_of,
            &ResearchRules::baseline()
        )
        .is_err()
    );
}

#[test]
fn empty_branch_duplicate_foreign_and_broken_version_chains_are_distinct() {
    let d = data();
    let result = initial(&d);
    let original = reference(30, &result);
    let coordinate = &original.coordinate;
    let empty = select_label_version(
        coordinate,
        &[],
        d.input.evaluation_as_of,
        &ResearchRules::baseline(),
    )
    .unwrap();
    assert_eq!(
        empty.absence,
        Some(ResearchVersionAbsence::NoFrozenVersions)
    );
    assert!(project_label(&empty, Some(&result), &returns()).is_err());
    let mut later = d.clone();
    later.input.evaluation_as_of += Duration::days(1);
    let completed = successor(
        original.run_id,
        &result,
        &later,
        OutcomeRevisionKind::Completion,
    );
    let next = reference(31, &completed);
    for versions in [
        vec![next.clone()],
        vec![original.clone(), original.clone()],
        vec![original.clone(), reference(32, &result)],
        {
            let mut next = next.clone();
            next.coordinate.plan_hash = "e".repeat(64);
            vec![original.clone(), next]
        },
        {
            let mut next = next.clone();
            next.version.previous.as_mut().unwrap().result_hash = "e".repeat(64);
            vec![original.clone(), next]
        },
    ] {
        assert!(
            select_label_version(
                coordinate,
                &versions,
                later.input.evaluation_as_of,
                &ResearchRules::baseline()
            )
            .is_err()
        );
    }
    let selected = selection(&[original, next], later.input.evaluation_as_of);
    let mut altered = completed.clone();
    altered.returns.windows[0]
        .analysis_price
        .endpoint_return
        .value = Some("1".into());
    assert!(project_label(&selected, Some(&altered), &returns()).is_err());
    altered.content_hash = altered.fingerprint().unwrap();
    assert!(project_label(&selected, Some(&altered), &returns()).is_err());
}

#[test]
fn all_three_frozen_pool_targets_preserve_denominator_and_incomplete_continuity() {
    let mut d = data();
    let result = initial(&d);
    let selected = selection(&[reference(40, &result)], d.input.evaluation_as_of);
    for (metric, value) in [
        (FrozenPoolMetric::ActivityRate, "1"),
        (FrozenPoolMetric::ContinuousActiveRate, "1"),
        (FrozenPoolMetric::MeanResidual, "0.01"),
    ] {
        let label = project_label(
            &selected,
            Some(&result),
            &target(ResearchMetric::FrozenPool { metric }),
        )
        .unwrap();
        assert_eq!(
            label.value,
            Some(ResearchLabelValue::Continuous {
                value: value.into()
            })
        );
        assert_eq!(label.sample_count, Some(3));
        assert_eq!(label.denominator, Some(3));
        assert!(label.temporal_eligible);
    }
    // A missing old member must not disappear from the continuity denominator.
    d.input.days[0].observations[0].derived.as_mut().unwrap().z = None;
    let incomplete = initial(&d);
    let selected = selection(&[reference(41, &incomplete)], d.input.evaluation_as_of);
    let label = project_label(
        &selected,
        Some(&incomplete),
        &target(ResearchMetric::FrozenPool {
            metric: FrozenPoolMetric::ContinuousActiveRate,
        }),
    )
    .unwrap();
    assert!(label.value.is_none());
    assert_eq!(label.status, Some(OutcomeStatus::Incomplete));
    assert_eq!(label.sample_count, None);
    assert_eq!(label.denominator, Some(3));
}

#[test]
fn binary_threshold_keeps_all_28_decimal_places_near_one() {
    let mut d = data();
    for row in &mut d.input.days[1].observations {
        row.quote.as_mut().unwrap().raw_close = "200".into();
    }
    let result = initial(&d);
    let selected = selection(&[reference(50, &result)], d.input.evaluation_as_of);
    for (threshold, positive) in [
        ("1", true),
        ("0.9999999999999999999999999999", true),
        ("1.0000000000000000000000000001", false),
    ] {
        let target = ResearchTarget {
            response: ResearchResponse::Binary {
                comparison: ResearchComparison::Ge,
                threshold: threshold.into(),
            },
            ..returns()
        };
        let label = project_label(&selected, Some(&result), &target).unwrap();
        assert_eq!(
            label.value,
            Some(ResearchLabelValue::Binary {
                measurement: "1".into(),
                positive
            })
        );
    }
}

#[test]
fn interval_projection_binds_label_hash_trigger_and_partition_read_clock() {
    use super::{
        research_isolation::ResearchInformationInterval,
        research_partitions::{
            ResearchPartitionAssignment, ResearchPartitionMembership, ResearchStage,
            ResearchTrigger,
        },
    };
    let d = data();
    let result = initial(&d);
    let selected = selection(&[reference(60, &result)], d.input.evaluation_as_of);
    let label = project_label(&selected, Some(&result), &returns()).unwrap();
    let assignment = ResearchPartitionAssignment {
        trigger: ResearchTrigger {
            sample_id: "a".repeat(64),
            trigger_at: result.plan.candidate.trigger_at,
        },
        membership: ResearchPartitionMembership::Assigned {
            stage: ResearchStage::Train,
            label_read_as_of: d.input.evaluation_as_of,
        },
    };
    let interval =
        ResearchInformationInterval::from_label(&assignment, true, Some(&label)).unwrap();
    assert_eq!(interval.actual_label_end, label.actual_label_end);
    assert_eq!(interval.label_hash, Some(label.content_hash.clone()));
    assert!(interval.temporal_eligible);
    let mut altered = label.clone();
    altered.actual_label_end = None;
    assert!(ResearchInformationInterval::from_label(&assignment, true, Some(&altered)).is_err());
    let mut wrong = assignment.clone();
    wrong.trigger.trigger_at += Duration::microseconds(1);
    assert!(ResearchInformationInterval::from_label(&wrong, true, Some(&label)).is_err());
    assert!(ResearchInformationInterval::from_label(&assignment, true, None).is_err());
    wrong = assignment;
    wrong.membership = ResearchPartitionMembership::OutsideRegisteredIntervals {};
    let outside = ResearchInformationInterval::from_label(&wrong, false, None).unwrap();
    assert!(outside.label_hash.is_none());
    assert!(!outside.temporal_eligible);
    assert!(!outside.population_member);
}
