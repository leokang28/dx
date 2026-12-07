//! Focused mapping over original contracts; existing PG consumers prove actual source authority.
use super::*;
use crate::domain::{
    outcome_access::OutcomeTarget,
    outcome_version::{OutcomePrevious, OutcomeRevisionKind},
    research_isolation::ResearchIsolationReason,
    research_label_versions::{ResearchLabelSelection, ResearchOutcomeVersion},
    research_labels::ResearchLabelValue,
    research_partitions::ResearchTrigger,
    research_request::{ResearchMetric, ResearchResponse},
    research_rules::ResearchRules,
};

fn at(us: i64) -> DateTime<Utc> {
    "2026-11-02T08:00:00Z".parse::<DateTime<Utc>>().unwrap() + chrono::Duration::microseconds(us)
}
fn hash(n: usize) -> String {
    format!("{n:064x}")
}
fn encoded(v: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(v).unwrap()
}

struct Fixture {
    position: ResearchSamplePosition,
    partition: ResearchPartitionAssignment,
    isolation: ResearchIsolatedSample,
    projected: ValidationDependencyObservation,
    outcome: ResearchOutcomeLabel,
    target: ResearchTarget,
}
impl Fixture {
    fn new() -> Self {
        let coordinate = ResearchLabelCoordinate {
            episode_run_id: Uuid::from_u128(1),
            episode_id: hash(2),
            snapshot_id: hash(3),
            snapshot_hash: hash(4),
            trigger_at: at(10),
            plan_hash: hash(5),
        };
        let target = ResearchTarget {
            horizon: 1,
            metric: ResearchMetric::Outcome {
                target: OutcomeTarget::AnalysisPriceReturn,
            },
            response: ResearchResponse::Continuous {},
        };
        let mut selection = ResearchLabelSelection {
            coordinate: coordinate.clone(),
            label_read_as_of: at(20),
            version_index_hash: hash(6),
            rule_hash: ResearchRules::baseline().content_hash().unwrap(),
            selected: Some(ResearchOutcomeVersion {
                run_id: Uuid::from_u128(7),
                result_hash: hash(8),
                coordinate: coordinate.clone(),
                version: OutcomeVersion {
                    kind: OutcomeRevisionKind::Initial,
                    previous: None,
                    visible_from: at(15),
                    correction_known_at: None,
                    reason: "synthetic initial".into(),
                },
            }),
            absence: None,
            content_hash: String::new(),
        };
        selection.content_hash = selection.fingerprint().unwrap();
        let mut label = ResearchLabel {
            selection,
            target: target.clone(),
            actual_label_end: Some(at(12)),
            status: Some(OutcomeStatus::Observed),
            value: Some(ResearchLabelValue::Continuous {
                value: "0.1234567890123456789012345678".into(),
            }),
            sample_count: Some(2),
            denominator: Some(2),
            required_evidence_available_at: Some(at(13)),
            outcome_available_at: Some(at(15)),
            latest_received_at: Some(at(21)),
            temporal_eligible: true,
            research_eligible: false,
            reasons: vec!["exploratory_not_research_eligible".into()],
            content_hash: String::new(),
        };
        label.content_hash = label.fingerprint().unwrap();
        let position = ResearchSamplePosition {
            sample_id: hash(9),
            day: 0,
            candidate: 0,
            outcome: 4,
            partition: 0,
            isolation: 0,
            sample_hash: hash(10),
        };
        let partition = ResearchPartitionAssignment {
            trigger: ResearchTrigger {
                sample_id: position.sample_id.clone(),
                trigger_at: at(10),
            },
            membership: ResearchPartitionMembership::Assigned {
                stage: ResearchStage::Train,
                label_read_as_of: at(20),
            },
        };
        let isolation = ResearchIsolatedSample {
            interval: ResearchInformationInterval::from_label(&partition, true, Some(&label))
                .unwrap(),
            stage: Some(ResearchStage::Train),
            purged_at: None,
            embargo_date: None,
            partition_eligible: true,
            reasons: vec![],
        };
        let projected = ValidationDependencyObservation {
            ordinal: 0,
            sample_id: position.sample_id.clone(),
            sample_hash: position.sample_hash.clone(),
            snapshot_id: coordinate.snapshot_id.clone(),
            observation_id: hash(11),
            session_date: at(10).date_naive(),
            combined_group: 0,
            isolation: isolation.clone(),
            dependency_eligible: true,
            cross_partition_overlaps: vec![],
        };
        Self {
            position,
            partition,
            isolation,
            projected,
            outcome: ResearchOutcomeLabel {
                coordinate,
                stage: Some(ResearchStage::Train),
                label: Some(label),
            },
            target,
        }
    }
    fn refresh(&mut self) {
        if let Some(label) = &mut self.outcome.label {
            label.selection.content_hash = label.selection.fingerprint().unwrap();
            label.content_hash = label.fingerprint().unwrap();
        }
        self.isolation.interval = ResearchInformationInterval::from_label(
            &self.partition,
            self.isolation.interval.population_member,
            self.outcome.label.as_ref(),
        )
        .unwrap();
        self.projected.isolation = self.isolation.clone();
    }
    fn project(&self) -> Result<ValidationRollingLabelObservation> {
        project_row(OriginalRow {
            ordinal: 0,
            position: &self.position,
            partition: &self.partition,
            isolation: &self.isolation,
            projected: &self.projected,
            outcome: &self.outcome,
            target: &self.target,
        })
    }
}

#[test]
fn all_original_clocks_exact_roots_and_late_receipt_remain_distinct() {
    let f = Fixture::new();
    let before = encoded(&f.outcome);
    let r = f.project().unwrap();
    assert_eq!(r.sample_id, f.position.sample_id);
    assert_eq!(r.sample_hash, f.position.sample_hash);
    assert_eq!(r.observation_id, f.projected.observation_id);
    assert_eq!(r.outcome_index, 4);
    assert_eq!(r.coordinate, f.outcome.coordinate);
    let original = f.outcome.label.as_ref().unwrap();
    let c = r.label.unwrap();
    assert_eq!(c.label_hash, original.content_hash);
    assert_eq!(c.selection_hash, original.selection.content_hash);
    assert_eq!(c.version_index_hash, hash(6));
    assert_eq!(c.selection_rule_hash, original.selection.rule_hash);
    assert_eq!(c.label_read_as_of, at(20));
    assert_eq!(c.actual_label_end, Some(at(12)));
    assert_eq!(c.required_evidence_available_at, Some(at(13)));
    assert_eq!(c.outcome_available_at, Some(at(15)));
    assert_eq!(c.latest_received_at, Some(at(21)));
    assert!(c.temporal_eligible);
    assert!(!c.research_eligible);
    assert!(c.value_known);
    assert_eq!(c.status, Some(OutcomeStatus::Observed));
    assert_eq!(c.reasons, original.reasons);
    let selected = c.selected.unwrap();
    assert_eq!(selected.run_id, Uuid::from_u128(7));
    assert_eq!(selected.result_hash, hash(8));
    assert_eq!(
        selected.version,
        original.selection.selected.as_ref().unwrap().version
    );
    assert_eq!(selected.knowledge_floor, None);
    assert_eq!(before, encoded(&f.outcome));
}

#[test]
fn five_original_purposes_keep_rows_and_outside_has_no_invented_label_clock() {
    for stage in ResearchStage::ALL {
        let mut f = Fixture::new();
        f.partition.membership = ResearchPartitionMembership::Assigned {
            stage,
            label_read_as_of: at(20),
        };
        f.isolation.stage = Some(stage);
        f.outcome.stage = Some(stage);
        f.refresh();
        let r = f.project().unwrap();
        assert_eq!(r.stage, Some(stage));
        assert!(r.label.unwrap().value_known);
    }
    let mut f = Fixture::new();
    f.partition.membership = ResearchPartitionMembership::OutsideRegisteredIntervals {};
    f.isolation.stage = None;
    f.outcome.stage = None;
    f.outcome.label = None;
    f.isolation.partition_eligible = false;
    f.isolation.reasons = vec![ResearchIsolationReason::OutsidePartitions];
    f.refresh();
    let r = f.project().unwrap();
    assert_eq!(r.stage, None);
    assert_eq!(r.label, None);
    assert_eq!(r.coordinate, f.outcome.coordinate);
}

#[test]
fn missing_versions_and_unknown_selected_results_are_not_dropped_or_filled() {
    for absence in [
        ResearchVersionAbsence::NoFrozenVersions,
        ResearchVersionAbsence::NoVisibleVersion,
    ] {
        let mut f = Fixture::new();
        let l = f.outcome.label.as_mut().unwrap();
        l.selection.selected = None;
        l.selection.absence = Some(absence);
        l.actual_label_end = None;
        l.value = None;
        l.status = None;
        l.required_evidence_available_at = None;
        l.outcome_available_at = None;
        l.latest_received_at = None;
        l.temporal_eligible = false;
        l.reasons.push("original unknown version".into());
        f.isolation.partition_eligible = false;
        f.refresh();
        let c = f.project().unwrap().label.unwrap();
        assert_eq!(c.absence, Some(absence));
        assert_eq!(c.selected, None);
        assert!(!c.value_known);
        assert_eq!(c.actual_label_end, None);
        assert_eq!(c.reasons.len(), 2);
    }
    let mut f = Fixture::new();
    let l = f.outcome.label.as_mut().unwrap();
    l.status = Some(OutcomeStatus::Incomplete);
    l.value = None;
    l.temporal_eligible = false;
    l.reasons.extend([
        "member_missing".into(),
        "original_denominator_preserved".into(),
    ]);
    f.isolation.partition_eligible = false;
    f.refresh();
    let c = f.project().unwrap().label.unwrap();
    assert!(c.selected.is_some());
    assert_eq!(c.absence, None);
    assert_eq!(c.status, Some(OutcomeStatus::Incomplete));
    assert!(!c.value_known);
    assert!(!c.temporal_eligible);
    assert_eq!(c.reasons.len(), 3);
}

#[test]
fn original_exclusions_and_dependency_failure_cannot_be_promoted_by_known_label_clocks() {
    for reason in [
        ResearchIsolationReason::OutsidePopulation,
        ResearchIsolationReason::PurgedNextPartition,
        ResearchIsolationReason::EmbargoSession,
    ] {
        let mut f = Fixture::new();
        f.isolation.partition_eligible = false;
        f.isolation.reasons.push(reason);
        f.isolation.purged_at = Some(at(19));
        f.isolation.embargo_date = Some(at(10).date_naive());
        f.projected.dependency_eligible = false;
        f.refresh();
        let before = encoded(&f.projected);
        let r = f.project().unwrap();
        assert!(r.label.unwrap().temporal_eligible);
        assert_eq!(before, encoded(&f.projected));
        assert!(!f.projected.isolation.partition_eligible);
        assert!(!f.projected.dependency_eligible);
        assert_eq!(f.projected.isolation.reasons, vec![reason]);
    }
}

#[test]
fn completion_and_correction_keep_full_original_version_and_inherited_knowledge_floor() {
    for kind in [
        OutcomeRevisionKind::Completion,
        OutcomeRevisionKind::Correction,
    ] {
        let mut f = Fixture::new();
        let selected = f
            .outcome
            .label
            .as_mut()
            .unwrap()
            .selection
            .selected
            .as_mut()
            .unwrap();
        selected.version.kind = kind;
        selected.version.visible_from = at(18);
        selected.version.previous = Some(OutcomePrevious {
            run_id: Uuid::from_u128(6),
            result_hash: hash(80),
            plan_hash: hash(5),
            evaluation_as_of: at(15),
            visible_from: at(15),
            correction_floor: Some(at(14)),
        });
        selected.version.correction_known_at =
            (kind == OutcomeRevisionKind::Correction).then_some(at(17));
        f.refresh();
        let before = encoded(&f.outcome);
        let s = f.project().unwrap().label.unwrap().selected.unwrap();
        assert_eq!(
            s.version,
            f.outcome
                .label
                .as_ref()
                .unwrap()
                .selection
                .selected
                .as_ref()
                .unwrap()
                .version
        );
        assert_eq!(
            s.knowledge_floor,
            Some(if kind == OutcomeRevisionKind::Completion {
                at(14)
            } else {
                at(17)
            })
        );
        assert_eq!(s.version.previous.unwrap().result_hash, hash(80));
        assert_eq!(before, encoded(&f.outcome));
    }
}

#[test]
fn mixed_original_rows_targets_and_unchanged_outer_hashes_are_rejected() {
    for change in 0..8 {
        let mut f = Fixture::new();
        match change {
            0 => f.position.sample_id = hash(90),
            1 => f.position.sample_hash = hash(90),
            2 => f.projected.ordinal = 1,
            3 => f.outcome.coordinate.snapshot_id = hash(90),
            4 => f.target.horizon = 3,
            5 => f.outcome.stage = Some(ResearchStage::Test),
            6 => f
                .projected
                .isolation
                .reasons
                .push(ResearchIsolationReason::EmbargoSession),
            _ => f.outcome.label.as_mut().unwrap().outcome_available_at = Some(at(16)),
        }
        assert!(f.project().is_err(), "mutation {change}");
    }
}

#[test]
fn valid_new_digests_do_not_make_future_versions_or_different_read_cutoffs_original() {
    let mut f = Fixture::new();
    let l = f.outcome.label.as_mut().unwrap();
    l.selection.selected.as_mut().unwrap().version.visible_from = at(21);
    l.selection.content_hash = l.selection.fingerprint().unwrap();
    l.content_hash = l.fingerprint().unwrap();
    assert!(f.project().is_err());
    let mut f = Fixture::new();
    let l = f.outcome.label.as_mut().unwrap();
    l.selection.label_read_as_of = at(19);
    l.selection.content_hash = l.selection.fingerprint().unwrap();
    l.content_hash = l.fingerprint().unwrap();
    assert!(f.project().is_err());
    let mut f = Fixture::new();
    f.outcome
        .label
        .as_mut()
        .unwrap()
        .selection
        .selected
        .as_mut()
        .unwrap()
        .coordinate
        .plan_hash = hash(99);
    let l = f.outcome.label.as_mut().unwrap();
    l.selection.content_hash = l.selection.fingerprint().unwrap();
    l.content_hash = l.fingerprint().unwrap();
    assert!(f.project().is_err());
}
