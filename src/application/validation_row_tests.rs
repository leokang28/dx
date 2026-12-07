//! Synthetic original computations shared across cases; no database fixture or source claim.
use super::*;
use crate::{
    application::research_outcomes::ResearchOutcomeLabel,
    domain::{
        comparison_cohorts::{select_comparison_sample, tests::Case},
        comparison_detection::tests::Data,
        comparison_linear::{
            ComparisonCandidateFailure, ComparisonCandidateFailureStage, tests::binary,
        },
        comparison_rules::ComparisonThreshold,
        comparison_scaling::tests::{identify, row, value},
        comparison_statistics::tests::{dependencies, label, stage},
        comparison_trigger::{
            ComparisonOutcomeEventState, ComparisonTriggerFailure, ComparisonTriggerModel,
            ComparisonTriggerPrediction, ComparisonTriggerState, ComparisonTriggerUnknown,
            evaluate_trigger,
        },
        comparison_tuning::tests::dataset,
        error::DomainError,
        research_labels::ResearchLabelValue,
        research_partitions::{ResearchPartitionAssignment, ResearchStage, ResearchTrigger},
        research_request::{ResearchComparison, ResearchResponse},
    },
};
use chrono::Duration;
use std::{cell::Cell, sync::OnceLock};

#[derive(Clone)]
struct RowData {
    original: ComparisonSampleBinding,
    cohort: ComparisonCohortRow,
    prediction: ComparisonBoundTriggerSample,
}
pub(crate) struct Fixture {
    pub(crate) cases: Vec<Case>,
    rows: Vec<RowData>,
    policy: ComparisonTriggerPolicy,
    track: ResearchTrack,
}
impl Fixture {
    pub(crate) fn from_cases(cases: Vec<Case>, track: ResearchTrack, event: bool) -> Self {
        let target = &cases[0].label.as_ref().unwrap().target;
        let threshold = |raw: &str| ComparisonThreshold {
            comparison: ResearchComparison::Ge,
            threshold: raw.into(),
        };
        let policy = ComparisonTriggerPolicy::new(
            target,
            &threshold("2.5"),
            event.then(|| threshold("2")).as_ref(),
            &ComparisonRules::baseline(),
        )
        .unwrap();
        let predictions = Data::with_policy(cases.clone(), track, policy.clone()).render();
        Self::from_predictions(cases, track, policy, predictions)
    }
    pub(crate) fn from_predictions(
        cases: Vec<Case>,
        track: ResearchTrack,
        policy: ComparisonTriggerPolicy,
        predictions: Vec<Vec<ComparisonTriggerRow>>,
    ) -> Self {
        assert_eq!(cases.len(), predictions.len());
        let mut deps = dependencies(&cases);
        let rows = cases
            .iter()
            .zip(predictions)
            .enumerate()
            .map(|(i, (c, triggers))| {
                let coordinate = c
                    .label
                    .as_ref()
                    .unwrap_or_else(|| cases[0].label.as_ref().unwrap())
                    .selection
                    .coordinate
                    .clone();
                deps[i].input.snapshot_id = coordinate.snapshot_id.clone();
                let original = ComparisonSampleBinding {
                    ordinal: i,
                    sample_id: c.isolation.interval.sample_id.clone(),
                    original_sample_hash: content_hash(&("synthetic-validation-original", i))
                        .unwrap(),
                    snapshot_id: coordinate.snapshot_id.clone(),
                    episode_id: coordinate.episode_id.clone(),
                    context: c.context.clone(),
                    member_count: 0,
                    members_hash: content_hash(&Vec::<String>::new()).unwrap(),
                    population_member: c.isolation.interval.population_member,
                    partition: ResearchPartitionAssignment {
                        trigger: ResearchTrigger {
                            sample_id: c.isolation.interval.sample_id.clone(),
                            trigger_at: c.context.trigger_at,
                        },
                        membership: c.isolation.stage.map_or(
                            ResearchPartitionMembership::OutsideRegisteredIntervals {},
                            |stage| ResearchPartitionMembership::Assigned {
                                stage,
                                label_read_as_of: c.isolation.interval.label_read_as_of.unwrap(),
                            },
                        ),
                    },
                    outcome: ResearchOutcomeLabel {
                        coordinate,
                        stage: c.isolation.stage,
                        label: c.label.clone(),
                    },
                    isolation: c.isolation.clone(),
                    dependency: deps[i].clone(),
                };
                let feature_row_hash = content_hash(&("synthetic-validation-feature", i)).unwrap();
                let cohort = ComparisonCohortRow {
                    ordinal: i,
                    original_sample_hash: original.original_sample_hash.clone(),
                    feature_row_hash: feature_row_hash.clone(),
                    original_dependency: original.dependency.clone(),
                    selection: select_comparison_sample(
                        &c.schema,
                        track,
                        row(c),
                        &c.sources,
                        &ComparisonRules::baseline(),
                    )
                    .unwrap(),
                };
                let prediction = ComparisonBoundTriggerSample {
                    ordinal: i,
                    original_sample_hash: original.original_sample_hash.clone(),
                    feature_row_hash,
                    snapshot_id: original.snapshot_id.clone(),
                    episode_id: original.episode_id.clone(),
                    triggers,
                };
                RowData {
                    original,
                    cohort,
                    prediction,
                }
            })
            .collect();
        Self {
            cases,
            rows,
            policy,
            track,
        }
    }
    fn bind(&self, row: &RowData) -> Result<ValidationEvaluationRow> {
        ValidationEvaluationRow::bind(
            ValidationRowInput {
                original: &row.original,
                cohort: &row.cohort,
                prediction: &row.prediction,
            },
            &self.policy,
            self.track,
            &ValidationRules::baseline(),
            0,
            &|| Ok(()),
        )
    }
    pub(crate) fn bound_row(&self, index: usize) -> ValidationEvaluationRow {
        self.bind(&self.rows[index]).unwrap()
    }
    pub(crate) fn bound_rows(&self) -> Vec<ValidationEvaluationRow> {
        self.rows
            .iter()
            .map(|row| self.bind(row).unwrap())
            .collect()
    }
}

pub(crate) fn fixture() -> &'static Fixture {
    static INPUT: OnceLock<Fixture> = OnceLock::new();
    INPUT.get_or_init(|| {
        let mut cases = dataset(9);
        let template = cases.last().unwrap().clone();
        for variant in 0..6 {
            let mut c = template.clone();
            stage(
                &mut c,
                if variant == 0 {
                    ResearchStage::Calibration
                } else {
                    ResearchStage::Test
                },
            );
            match variant {
                0 => label(&mut c, "0"),
                1 => value(&mut c, 0, "79228162514264337593543950335"),
                2 => c.unknown(),
                3 => c.missing("price_momentum_5"),
                4 => c.isolate(false),
                5 => {
                    c.label = None;
                    for part in [
                        &mut c.parts.train,
                        &mut c.parts.tune,
                        &mut c.parts.calibration,
                        &mut c.parts.test,
                    ] {
                        part.start += Duration::days(100);
                        part.end += Duration::days(100);
                        part.label_read_as_of += Duration::days(100);
                    }
                    c.isolate(true);
                }
                _ => unreachable!(),
            }
            identify(&mut c, cases.len());
            cases.push(c);
        }
        Fixture::from_cases(cases, ResearchTrack::Common, true)
    })
}

#[test]
fn complete_rows_keep_every_original_value_clock_dependency_and_failure_without_filtering() {
    let f = fixture();
    for data in &f.rows {
        let before =
            serde_json::to_value((&data.original, &data.cohort, &data.prediction)).unwrap();
        let result = f.bind(data).unwrap();
        assert_eq!(result.original(), &data.original);
        assert_eq!(result.selection(), &data.cohort.selection);
        assert_eq!(result.feature_row_hash(), data.cohort.feature_row_hash);
        assert_eq!(result.model_rows(), data.prediction.triggers);
        assert_eq!(result.policy(), &f.policy);
        assert_eq!(
            serde_json::to_vec(&result).unwrap(),
            serde_json::to_vec(&f.bind(data).unwrap()).unwrap()
        );
        assert_eq!(
            serde_json::to_value((&data.original, &data.cohort, &data.prediction)).unwrap(),
            before
        );
    }
    assert_eq!(f.rows.len(), 47);
    let stages: std::collections::BTreeSet<_> =
        f.rows.iter().map(|r| r.original.isolation.stage).collect();
    assert_eq!(stages.len(), 5);
}

#[test]
fn eight_components_preserve_b0_controls_selected_scores_and_original_raw_scale() {
    let f = fixture();
    let result = f.bind(&f.rows[32]).unwrap();
    for component in ValidationComponent::ALL {
        let view = result.component(component);
        assert_eq!(view.component(), component);
        assert_eq!(view.model().baseline(), component.baseline());
        assert_eq!(
            view.score().kind,
            component.original_kind(&f.policy.target().response)
        );
        assert!(view.model().components().contains(view.score()));
    }
    assert!(
        result
            .component(ValidationComponent::B1)
            .score()
            .score
            .as_ref()
            .unwrap()
            .parse::<rust_decimal::Decimal>()
            .unwrap()
            > rust_decimal::Decimal::ONE
    );
    let mut cases = dataset(8);
    binary(&mut cases, None, "0.5");
    let binary = Fixture::from_cases(cases, ResearchTrack::Detector, false);
    let result = binary.bind(&binary.rows[32]).unwrap();
    for component in [
        ValidationComponent::B0Historical,
        ValidationComponent::B0Random,
    ] {
        assert_eq!(
            result.component(component).score().kind,
            component.original_kind(&binary.policy.target().response)
        );
    }
    assert!(matches!(
        result.policy().target().response,
        ResearchResponse::Binary { .. }
    ));
    assert_eq!(result.model_rows().len(), 7);
}

#[test]
fn zero_unknown_missing_prediction_outside_population_and_outside_partitions_stay_distinct() {
    let f = fixture();
    let zero = f.bind(&f.rows[41]).unwrap();
    assert_eq!(
        zero.original().outcome.label.as_ref().unwrap().value,
        Some(ResearchLabelValue::Continuous { value: "0".into() })
    );
    let unknown = f.bind(&f.rows[43]).unwrap();
    assert!(
        unknown
            .original()
            .outcome
            .label
            .as_ref()
            .unwrap()
            .value
            .is_none()
    );
    assert!(
        unknown
            .component(ValidationComponent::B0Historical)
            .score()
            .score
            .is_some()
    );
    assert_eq!(
        unknown
            .component(ValidationComponent::B1)
            .model()
            .outcome()
            .state,
        ComparisonOutcomeEventState::Unknown
    );
    let missing = f.bind(&f.rows[44]).unwrap();
    assert!(
        missing
            .original()
            .outcome
            .label
            .as_ref()
            .unwrap()
            .value
            .is_some()
    );
    assert!(
        missing
            .component(ValidationComponent::B1)
            .score()
            .score
            .is_none()
    );
    let outside = f.bind(&f.rows[45]).unwrap();
    assert!(!outside.original().population_member);
    let no_partition = f.bind(&f.rows[46]).unwrap();
    assert!(no_partition.original().outcome.label.is_none());
    assert!(
        no_partition
            .original()
            .isolation
            .interval
            .label_read_as_of
            .is_none()
    );
    assert_eq!(no_partition.model_rows().len(), 7);
    assert_eq!(no_partition.selection(), &f.rows[46].cohort.selection);
}

#[test]
fn numerical_and_preparation_failures_retain_original_errors_and_are_not_missing_labels() {
    let f = fixture();
    let result = f.bind(&f.rows[42]).unwrap();
    let failed = result.component(ValidationComponent::B1);
    assert_eq!(failed.score().state, ComparisonTriggerState::Unknown);
    assert!(failed.score().error.is_some());
    assert!(
        result
            .original()
            .outcome
            .label
            .as_ref()
            .unwrap()
            .value
            .is_some()
    );
    let mut data = f.rows[32].clone();
    let c = &f.cases[32];
    let failure = ComparisonCandidateFailure {
        stage: ComparisonCandidateFailureStage::Scaling,
        batch: None,
        error: DomainError::new(
            "numerical_failure",
            "synthetic-statistic",
            "synthetic exact overflow",
        ),
    };
    data.prediction.triggers[1] = evaluate_trigger(
        &f.policy,
        ComparisonTriggerModel::PreparationFailure(ComparisonTriggerFailure {
            target: f.policy.target(),
            baseline: ResearchBaseline::B1,
            track: f.track,
            registered_samples: f.rows.len(),
            schema_hash: c.schema.content_hash(),
            model_hash: &"a".repeat(64),
            tuning_hash: &"b".repeat(64),
            failure: &failure,
        }),
        &c.schema,
        row(c),
        &c.sources,
        &ComparisonRules::baseline(),
    )
    .unwrap();
    let result = f.bind(&data).unwrap();
    let failed = result.component(ValidationComponent::B1);
    assert_eq!(
        failed.score().unknown_reason,
        Some(ComparisonTriggerUnknown::PreparationNumericalFailure)
    );
    assert_eq!(failed.score().error.as_ref(), Some(&failure.error));
    assert!(matches!(
        failed.model().prediction(),
        ComparisonTriggerPrediction::PreparationFailure { .. }
    ));
}

#[test]
fn mismatched_original_coordinates_clocks_or_dependency_axes_are_rejected() {
    let f = fixture();
    for variant in 0..17 {
        let mut data = f.rows[32].clone();
        match variant {
            0 => data.original.sample_id = "9".repeat(64),
            1 => data.original.original_sample_hash = "9".repeat(64),
            2 => data.original.snapshot_id = "9".repeat(64),
            3 => data.original.episode_id = "9".repeat(64),
            4 => data.original.context.trigger_at += Duration::microseconds(1),
            5 => data.original.outcome.coordinate.trigger_at += Duration::microseconds(1),
            6 => data.original.outcome.stage = Some(ResearchStage::Test),
            7 => data.original.isolation.stage = Some(ResearchStage::Test),
            8 => {
                data.original.isolation.interval.label_read_as_of =
                    Some(data.original.context.trigger_at)
            }
            9 => data.original.dependency.input.sample_id = "9".repeat(64),
            10 => data.original.dependency.input.snapshot_id = "9".repeat(64),
            11 => {
                data.original
                    .dependency
                    .groups
                    .remove(&ResearchDependencyKind::Security);
            }
            12 => data.original.dependency.combined_group_id = "invalid".into(),
            13 => {
                data.original.dependency.partition_eligible =
                    !data.original.dependency.partition_eligible
            }
            14 => data.original.members_hash = "invalid".into(),
            15 => data.original.ordinal = 65536,
            16 => {
                data.original
                    .outcome
                    .label
                    .as_mut()
                    .unwrap()
                    .research_eligible = !data
                    .original
                    .outcome
                    .label
                    .as_ref()
                    .unwrap()
                    .research_eligible
            }
            _ => unreachable!(),
        }
        assert!(f.bind(&data).is_err(), "variant {variant}");
    }
}

#[test]
fn full_model_inventory_and_separate_cohort_label_and_prediction_axes_cannot_be_replaced() {
    let f = fixture();
    for variant in 0..13 {
        let mut data = f.rows[32].clone();
        match variant {
            0 => {
                data.prediction.triggers.pop();
            }
            1 => data.prediction.triggers.swap(0, 1),
            2 => data.prediction.triggers[1] = data.prediction.triggers[0].clone(),
            3 => data.prediction.triggers[1] = f.rows[33].prediction.triggers[1].clone(),
            4 => data.prediction.feature_row_hash = "9".repeat(64),
            5 => data.prediction.ordinal += 1,
            6 => data.cohort.original_dependency.combined_group_id = "9".repeat(64),
            7 => data.cohort.selection.track = ResearchTrack::Detector,
            8 => {
                data.cohort.selection.models.remove(&ResearchBaseline::B3);
            }
            9 => {
                data.cohort
                    .selection
                    .models
                    .get_mut(&ResearchBaseline::B1)
                    .unwrap()
                    .in_sample = true
            }
            10 => data.cohort.selection.label_known = false,
            11 => {
                data.cohort.selection.common_features_available =
                    !data.cohort.selection.common_features_available
            }
            12 => data.cohort.selection.content_hash = "9".repeat(64),
            _ => unreachable!(),
        }
        assert!(f.bind(&data).is_err(), "variant {variant}");
    }
}

#[test]
fn policy_or_track_mixing_is_rejected_without_reinterpreting_the_original_event() {
    let f = fixture();
    let data = &f.rows[32];
    let policy = ComparisonTriggerPolicy::new(
        f.policy.target(),
        &ComparisonThreshold {
            comparison: ResearchComparison::Le,
            threshold: "2.5".into(),
        },
        None,
        &ComparisonRules::baseline(),
    )
    .unwrap();
    let input = || ValidationRowInput {
        original: &data.original,
        cohort: &data.cohort,
        prediction: &data.prediction,
    };
    assert!(
        ValidationEvaluationRow::bind(
            input(),
            &policy,
            f.track,
            &ValidationRules::baseline(),
            0,
            &|| Ok(())
        )
        .is_err()
    );
    assert!(
        ValidationEvaluationRow::bind(
            input(),
            &f.policy,
            ResearchTrack::Detector,
            &ValidationRules::baseline(),
            0,
            &|| Ok(())
        )
        .is_err()
    );
    let none = Fixture::from_cases(dataset(0), ResearchTrack::Common, false);
    let result = none.bind(&none.rows[0]).unwrap();
    assert_eq!(
        result
            .component(ValidationComponent::B0Historical)
            .model()
            .outcome()
            .state,
        ComparisonOutcomeEventState::NotApplicable
    );
    assert!(
        result
            .original()
            .outcome
            .label
            .as_ref()
            .unwrap()
            .value
            .is_some()
    );
}

#[test]
fn shared_workspace_and_cancellation_are_checked_before_copying_complete_rows() {
    let f = fixture();
    let data = &f.rows[0];
    let input = || ValidationRowInput {
        original: &data.original,
        cohort: &data.cohort,
        prediction: &data.prediction,
    };
    let rules = ValidationRules::baseline();
    for reserved in [rules.maximum_frozen_bytes, usize::MAX] {
        assert_eq!(
            ValidationEvaluationRow::bind(
                input(),
                &f.policy,
                f.track,
                &rules,
                reserved,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "capacity_exceeded"
        );
    }
    let calls = Cell::new(0);
    let check = || {
        calls.set(calls.get() + 1);
        if calls.get() == 4 {
            Err(DomainError::new("cancelled", "synthetic-validation", "cancelled").into())
        } else {
            Ok(())
        }
    };
    assert_eq!(
        ValidationEvaluationRow::bind(input(), &f.policy, f.track, &rules, 0, &check)
            .unwrap_err()
            .code(),
        "cancelled"
    );
    assert_eq!(calls.get(), 4);
    let mut oversized = data.clone();
    oversized.original.members_hash = "x".repeat(ComparisonRules::baseline().maximum_sample_bytes);
    assert_eq!(f.bind(&oversized).unwrap_err().code(), "capacity_exceeded");
    let mut changed = rules;
    changed.maximum_samples += 1;
    assert!(
        ValidationEvaluationRow::bind(input(), &f.policy, f.track, &changed, 0, &|| Ok(()))
            .is_err()
    );
}
