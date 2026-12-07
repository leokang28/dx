//! Synthetic numeric cells isolate cohort rules; labels and isolation use original algorithms.
use super::*;
use crate::domain::{
    comparison_features::{ComparisonFeatureCoverage, ComparisonFeatureValue},
    comparison_models::comparison_model_schema,
    market_rules::CalendarSnapshot,
    outcome_access::OutcomeTarget,
    outcome_context::OutcomeContexts,
    outcome_input_tests::fixture,
    outcome_plan::session_close,
    outcome_result::{OutcomeResult, calculate_outcomes},
    outcome_rules::OutcomeRules,
    outcome_version::{OutcomeData, OutcomeRevisionKind, OutcomeVersion},
    research_capabilities::{
        ResearchCapabilityDay, ResearchCapabilityEvidence, ResearchFeatureFamily,
        derive_capabilities,
    },
    research_isolation::{ResearchInformationInterval, ResearchIsolationReason, isolate_samples},
    research_label_versions::{ResearchOutcomeVersion, select_label_version},
    research_labels::{ResearchLabelValue, project_label},
    research_request::{
        ResearchIsolation, ResearchMetric, ResearchPartition, ResearchPartitions, ResearchResponse,
        ResearchTarget,
    },
    research_rules::ResearchRules,
    time::{Mode, TimeEvidence},
};
use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

fn at(day: u32) -> DateTime<Utc> {
    format!("2026-11-{day:02}T08:00:00Z").parse().unwrap()
}
#[derive(Clone)]
pub(crate) struct Case {
    pub(crate) capabilities: crate::domain::research_capabilities::ResearchCapabilities,
    pub(crate) schema: ComparisonModelSchema,
    pub(crate) context: ComparisonFeatureContext,
    pub(crate) cells: Vec<ComparisonFeatureCell>,
    pub(crate) sources: BTreeMap<String, ComparisonSourceReference>,
    pub(crate) label: Option<ResearchLabel>,
    pub(crate) isolation: ResearchIsolatedSample,
    calendar: CalendarSnapshot,
    pub(crate) parts: ResearchPartitions,
    pub(crate) policy: ResearchIsolation,
    outcome: OutcomeResult,
}
impl Case {
    pub(crate) fn isolate(&mut self, population: bool) {
        let label = self.label.as_ref();
        self.isolation = isolate_samples(
            &self.parts,
            &self.policy,
            &self.calendar,
            &[ResearchInformationInterval {
                sample_id: content_hash(&"synthetic-cohort-sample").unwrap(),
                trigger_at: self.context.trigger_at,
                population_member: population,
                label_hash: label.map(|l| l.content_hash.clone()),
                label_read_as_of: label.map(|l| l.selection.label_read_as_of),
                actual_label_end: label.and_then(|l| l.actual_label_end),
                temporal_eligible: label.is_some_and(|l| l.temporal_eligible),
            }],
            &ResearchRules::baseline(),
        )
        .unwrap()
        .samples
        .remove(0);
    }
    fn select(&self, track: ResearchTrack) -> Result<ComparisonSampleCohort> {
        select_comparison_sample(
            &self.schema,
            track,
            ComparisonCohortInput {
                context: &self.context,
                cells: &self.cells,
                isolation: &self.isolation,
                label: self.label.as_ref(),
            },
            &self.sources,
            &ComparisonRules::baseline(),
        )
    }
    pub(crate) fn missing(&mut self, key: &str) {
        self.cells.iter_mut().find(|c| c.key == key).unwrap().value =
            ComparisonFeatureValue::Missing {
                reason: "synthetic_missing_input".into(),
            };
    }
    pub(crate) fn unknown(&mut self) {
        let old = self.label.as_ref().unwrap();
        let selection = select_label_version(
            &old.selection.coordinate,
            &[],
            old.selection.label_read_as_of,
            &ResearchRules::baseline(),
        )
        .unwrap();
        self.label = Some(project_label(&selection, None, &old.target).unwrap());
        self.isolate(true);
    }
}
pub(crate) fn parts(stage: ResearchStage) -> ResearchPartitions {
    let index = ResearchStage::ALL.iter().position(|s| *s == stage).unwrap();
    let mut boundaries = [1, 3, 5, 7, 9];
    for (offset, b) in boundaries.iter_mut().skip(index + 1).enumerate() {
        *b = [18, 20, 23, 30][offset];
    }
    let p = |i| ResearchPartition {
        start: at(boundaries[i]),
        end: at(boundaries[i + 1]),
        label_read_as_of: at(boundaries[i + 1]),
    };
    ResearchPartitions {
        train: p(0),
        tune: p(1),
        calibration: p(2),
        test: p(3),
    }
}
pub(crate) fn case(unsupported: &[ResearchFeatureFamily]) -> Case {
    case_with_input(unsupported, fixture(), parts(ResearchStage::Train))
}

pub(crate) fn case_with_input(
    unsupported: &[ResearchFeatureFamily],
    input: crate::domain::outcome_inputs::OutcomeInputs,
    partitions: ResearchPartitions,
) -> Case {
    let mut data = OutcomeData {
        input,
        contexts: OutcomeContexts::default(),
    };
    data.input.evaluation_as_of =
        session_close(data.input.plan.windows[0].end_date.unwrap()).unwrap();
    data.input
        .days
        .retain(|d| session_close(d.session_date).unwrap() <= data.input.evaluation_as_of);
    data.input
        .days
        .last_mut()
        .unwrap()
        .report
        .as_mut()
        .unwrap()
        .as_of = data.input.evaluation_as_of;
    let outcome = calculate_outcomes(
        &data,
        &OutcomeVersion {
            kind: OutcomeRevisionKind::Initial,
            previous: None,
            visible_from: data.input.evaluation_as_of,
            correction_known_at: None,
            reason: "synthetic cohort source".into(),
        },
        &OutcomeRules::baseline(),
        &mut || Ok(()),
    )
    .unwrap();
    let version = ResearchOutcomeVersion::from_result(Uuid::from_u128(99), &outcome).unwrap();
    let selection = select_label_version(
        &version.coordinate,
        std::slice::from_ref(&version),
        partitions.train.label_read_as_of,
        &ResearchRules::baseline(),
    )
    .unwrap();
    let label = project_label(
        &selection,
        Some(&outcome),
        &ResearchTarget {
            metric: ResearchMetric::Outcome {
                target: OutcomeTarget::AnalysisPriceReturn,
            },
            horizon: 1,
            response: ResearchResponse::Continuous {},
        },
    )
    .unwrap();
    assert!(label.value.is_some() && label.temporal_eligible);
    let context = ComparisonFeatureContext {
        trigger_at: version.coordinate.trigger_at,
        mode: Mode::Exploratory,
        provenance: outcome.plan.candidate.provenance,
    };
    let day = ResearchCapabilityDay {
        source_day_hash: content_hash(&"synthetic-cohort-day").unwrap(),
        as_of: context.trigger_at,
        mode: context.mode,
        provenance: context.provenance,
        families: ResearchFeatureFamily::ALL
            .into_iter()
            .map(|family| {
                let missing = unsupported.contains(&family)
                    || matches!(
                        family,
                        ResearchFeatureFamily::HistoricalIndustry
                            | ResearchFeatureFamily::HistoricalStyle
                    );
                (
                    family,
                    if missing {
                        ResearchCapabilityEvidence::Missing {
                            reason: "synthetic_missing".into(),
                        }
                    } else {
                        ResearchCapabilityEvidence::Available {
                            source_ref_hash: content_hash(&("synthetic-reference", family))
                                .unwrap(),
                            rule_hash: content_hash(&("synthetic-rule", family)).unwrap(),
                            known_at: TimeEvidence::Trusted {
                                at: context.trigger_at,
                                evidence: "synthetic".into(),
                            },
                            received_at: context.trigger_at,
                            limitations: vec![],
                        }
                    },
                )
            })
            .collect(),
    };
    let original = derive_capabilities(
        vec![day],
        &ResearchResponse::Continuous {},
        "0123456789abcdef",
        &ResearchRules::baseline(),
    )
    .unwrap();
    let schema = comparison_model_schema(&original, &ComparisonRules::baseline()).unwrap();
    let mut sources = BTreeMap::new();
    let cells = schema
        .definitions()
        .iter()
        .map(|d| {
            let source = ComparisonSourceReference {
                family: d.family,
                source_key: format!("synthetic:{:?}", d.family),
                root_hash: "a".repeat(64),
                content_hash: "b".repeat(64),
                source_as_of: context.trigger_at,
                known_at: TimeEvidence::Trusted {
                    at: context.trigger_at,
                    evidence: "synthetic".into(),
                },
                received_at: context.trigger_at,
                provenance: context.provenance,
            };
            let reference = source.fingerprint().unwrap();
            sources.insert(reference.clone(), source);
            ComparisonFeatureCell {
                key: d.key.clone(),
                value: ComparisonFeatureValue::Observed { value: "0".into() },
                coverage: ComparisonFeatureCoverage {
                    covered: 1,
                    expected: Some(1),
                },
                sources: vec![reference],
            }
        })
        .collect();
    let mut result = Case {
        capabilities: original,
        schema,
        context,
        cells,
        sources,
        label: Some(label),
        isolation: ResearchIsolatedSample {
            interval: ResearchInformationInterval {
                sample_id: String::new(),
                trigger_at: outcome.plan.candidate.trigger_at,
                population_member: true,
                label_hash: None,
                label_read_as_of: None,
                actual_label_end: None,
                temporal_eligible: false,
            },
            stage: None,
            purged_at: None,
            embargo_date: None,
            partition_eligible: false,
            reasons: vec![],
        },
        calendar: data.input.plan.calendar,
        parts: partitions,
        policy: ResearchIsolation {
            embargo_sessions: 0,
            time_block_sessions: 5,
        },
        outcome,
    };
    result.isolate(true);
    assert!(result.isolation.partition_eligible);
    result
}

#[test]
fn comparison_cohort_common_keeps_fixed_intersection_even_when_it_is_empty() {
    let mut c = case(&[]);
    let before = c.select(ResearchTrack::Common).unwrap();
    assert!(
        before
            .models
            .values()
            .all(|m| m.prediction_input_eligible && m.label_use_eligible && m.in_sample)
    );
    c.missing("concept_distinct_count");
    let after = c.select(ResearchTrack::Common).unwrap();
    assert_eq!(after.common_blockers, vec![ResearchBaseline::B3]);
    assert!(
        after
            .models
            .values()
            .all(|m| !m.prediction_input_eligible && !m.label_use_eligible)
    );
    assert!(after.models[&ResearchBaseline::B6].features_available);
    assert_eq!(after.models.len(), 7);
}

#[test]
fn comparison_cohort_detector_uses_own_columns_and_does_not_rename_the_intersection() {
    let mut c = case(&[]);
    c.missing("concept_distinct_count");
    let actual = c.select(ResearchTrack::Detector).unwrap();
    assert!(!actual.common_features_available);
    for (baseline, row) in &actual.models {
        assert_eq!(
            row.prediction_input_eligible,
            *baseline != ResearchBaseline::B3
        );
    }
    assert!(actual.models[&ResearchBaseline::B0].prediction_input_eligible);
    assert!(actual.models[&ResearchBaseline::B6].prediction_input_eligible);
}

#[test]
fn comparison_cohort_unsupported_models_remain_but_do_not_destroy_common_scope() {
    let mut c = case(&[
        ResearchFeatureFamily::HistoricalConcept,
        ResearchFeatureFamily::States,
    ]);
    let numerical = c.select(ResearchTrack::Common).unwrap();
    assert!(numerical.models[&ResearchBaseline::B6].features_available);
    assert!(!numerical.models[&ResearchBaseline::B6].prediction_input_eligible);
    for (cell, definition) in c.cells.iter_mut().zip(c.schema.definitions()) {
        if matches!(
            definition.family,
            ResearchFeatureFamily::HistoricalConcept | ResearchFeatureFamily::States
        ) {
            cell.value = ComparisonFeatureValue::Missing {
                reason: "synthetic_missing_capability".into(),
            };
        }
    }
    let actual = c.select(ResearchTrack::Common).unwrap();
    assert!(actual.common_features_available && actual.common_blockers.is_empty());
    for (baseline, row) in &actual.models {
        assert_eq!(
            row.prediction_input_eligible,
            !matches!(baseline, ResearchBaseline::B3 | ResearchBaseline::B6)
        );
    }
    assert!(
        actual.models[&ResearchBaseline::B6]
            .prediction_exclusions
            .contains(&ComparisonCohortExclusion::ModelUnsupported)
    );
}

#[test]
fn comparison_cohort_unknown_labels_do_not_filter_predictions_or_become_negative_examples() {
    let mut c = case(&[]);
    for track in [ResearchTrack::Common, ResearchTrack::Detector] {
        let known = c.select(track).unwrap();
        c.unknown();
        let unknown = c.select(track).unwrap();
        assert!(!unknown.label_known);
        assert_eq!(known.feature_selection_hash, unknown.feature_selection_hash);
        assert_eq!(known.common_blockers, unknown.common_blockers);
        assert!(
            unknown
                .models
                .values()
                .all(|m| m.prediction_input_eligible && !m.label_use_eligible)
        );
        assert!(unknown.models.values().all(|m| {
            m.label_exclusions
                .contains(&ComparisonCohortExclusion::UnknownLabel)
        }));
        assert_eq!(unknown.original_isolation, c.isolation);
        c = case(&[]);
    }
}

#[test]
fn comparison_cohort_changed_label_values_do_not_change_input_selection() {
    let mut c = case(&[]);
    let before = c.select(ResearchTrack::Common).unwrap();
    let label = c.label.as_mut().unwrap();
    label.value = Some(ResearchLabelValue::Continuous {
        value: "-999.123456789123456789".into(),
    });
    label.content_hash = label.fingerprint().unwrap();
    c.isolate(true);
    let after = c.select(ResearchTrack::Common).unwrap();
    assert_eq!(before.models, after.models);
    assert_eq!(before.feature_selection_hash, after.feature_selection_hash);
    assert_ne!(before.content_hash, after.content_hash);
}

#[test]
fn comparison_cohort_purge_and_embargo_keep_prediction_inputs_but_never_label_use() {
    for embargo in [false, true] {
        let mut c = case(&[]);
        if embargo {
            c.policy.embargo_sessions = 1;
            c.parts.train.start = c.context.trigger_at;
        } else {
            let end = c.label.as_ref().unwrap().actual_label_end.unwrap();
            c.parts.train.end = end;
            c.parts.train.label_read_as_of = end;
            c.parts.tune.start = end;
            let old = c.label.as_ref().unwrap();
            let reference = old.selection.selected.as_ref().unwrap();
            let selection = select_label_version(
                &reference.coordinate,
                std::slice::from_ref(reference),
                end,
                &ResearchRules::baseline(),
            )
            .unwrap();
            c.label = Some(project_label(&selection, Some(&c.outcome), &old.target).unwrap());
        }
        c.isolate(true);
        let reason = if embargo {
            ResearchIsolationReason::EmbargoSession
        } else {
            ResearchIsolationReason::PurgedNextPartition
        };
        assert!(c.isolation.reasons.contains(&reason));
        let actual = c.select(ResearchTrack::Common).unwrap();
        assert!(actual.label_known);
        assert_eq!(actual.original_isolation, c.isolation);
        assert!(
            actual
                .models
                .values()
                .all(|m| m.prediction_input_eligible && !m.label_use_eligible)
        );
    }
}

#[test]
fn comparison_cohort_scope_exclusions_retain_all_models_and_original_row() {
    for outside_parts in [false, true] {
        let mut c = case(&[]);
        if outside_parts {
            c.parts.train.start = at(14);
            c.label = None;
            c.isolate(true);
        } else {
            c.isolate(false);
        }
        let actual = c.select(ResearchTrack::Detector).unwrap();
        assert_eq!(actual.models.len(), 7);
        assert!(actual.common_features_available);
        assert_eq!(actual.original_isolation, c.isolation);
        let reason = if outside_parts {
            ComparisonCohortExclusion::OutsidePartitions
        } else {
            ComparisonCohortExclusion::OutsidePopulation
        };
        assert!(actual.models.values().all(|m| !m.prediction_input_eligible
            && !m.label_use_eligible
            && m.prediction_exclusions.contains(&reason)));
    }
}

#[test]
fn comparison_cohort_train_is_explicitly_in_sample_and_stages_are_not_reassigned() {
    let mut c = case(&[]);
    for stage in ResearchStage::ALL {
        c.parts = parts(stage);
        c.isolate(true);
        let actual = c.select(ResearchTrack::Detector).unwrap();
        assert_eq!(actual.original_isolation.stage, Some(stage));
        assert!(
            actual
                .models
                .values()
                .all(|m| m.label_use_eligible && m.in_sample == (stage == ResearchStage::Train))
        );
    }
}

#[test]
fn comparison_cohort_absence_and_inapplicable_require_registered_encodings() {
    let mut c = case(&[]);
    let encoded = c
        .schema
        .definitions()
        .iter()
        .position(|d| d.known_absence_encoding.is_some())
        .unwrap();
    let no_encoding = 0;
    c.cells[encoded].value = ComparisonFeatureValue::KnownAbsence {
        reason: "synthetic_complete_empty".into(),
    };
    assert!(
        c.select(ResearchTrack::Common)
            .unwrap()
            .common_features_available
    );
    let encoded_na = c
        .schema
        .definitions()
        .iter()
        .position(|d| d.not_applicable_encoding.is_some())
        .unwrap();
    c.cells[encoded_na].value = ComparisonFeatureValue::NotApplicable {
        reason: "synthetic_no_event".into(),
    };
    assert!(
        c.select(ResearchTrack::Common)
            .unwrap()
            .common_features_available
    );
    c.cells[no_encoding].value = ComparisonFeatureValue::NotApplicable {
        reason: "synthetic_no_encoding".into(),
    };
    let actual = c.select(ResearchTrack::Detector).unwrap();
    assert!(!actual.models[&ResearchBaseline::B1].features_available);
    assert!(actual.models[&ResearchBaseline::B0].prediction_input_eligible);
}

#[test]
fn comparison_cohort_missing_is_never_encoded_as_a_successful_zero() {
    let mut c = case(&[]);
    let before = c.select(ResearchTrack::Common).unwrap();
    let encoded = c
        .schema
        .definitions()
        .iter()
        .position(|d| d.known_absence_encoding.is_some())
        .unwrap();
    c.cells[encoded].value = ComparisonFeatureValue::Missing {
        reason: "synthetic_unknown_scan".into(),
    };
    let after = c.select(ResearchTrack::Common).unwrap();
    assert!(before.common_features_available);
    assert!(!after.common_features_available);
    assert_ne!(before.feature_selection_hash, after.feature_selection_hash);
    assert!(after.models.values().all(|m| !m.prediction_input_eligible));
}

#[test]
fn comparison_cohort_rejects_missing_reordered_invalid_or_future_cells() {
    for variant in 0..4 {
        let mut c = case(&[]);
        match variant {
            0 => {
                c.cells.pop();
            }
            1 => c.cells.swap(0, 1),
            2 => {
                c.cells[0].value = ComparisonFeatureValue::Observed {
                    value: "NaN".into(),
                }
            }
            _ => {
                let reference = c.cells[0].sources[0].clone();
                let source = c.sources.get_mut(&reference).unwrap();
                source.source_as_of += Duration::days(1);
                let new = source.fingerprint().unwrap();
                let source = c.sources.remove(&reference).unwrap();
                c.sources.insert(new.clone(), source);
                for cell in &mut c.cells {
                    for r in &mut cell.sources {
                        if *r == reference {
                            *r = new.clone();
                        }
                    }
                }
            }
        }
        assert!(c.select(ResearchTrack::Detector).is_err());
    }
}

#[test]
fn comparison_cohort_rejects_mixed_label_context_or_inconsistent_isolation() {
    for variant in 0..4 {
        let mut c = case(&[]);
        match variant {
            0 => c.context.trigger_at += Duration::days(1),
            1 => c.label.as_mut().unwrap().content_hash = "a".repeat(64),
            2 => c.isolation.partition_eligible = false,
            _ => c.label = None,
        }
        assert!(c.select(ResearchTrack::Common).is_err());
    }
}

#[test]
fn comparison_cohort_repeat_is_identical_and_track_is_part_of_identity() {
    let c = case(&[]);
    let common = c.select(ResearchTrack::Common).unwrap();
    assert_eq!(common, c.select(ResearchTrack::Common).unwrap());
    let detector = c.select(ResearchTrack::Detector).unwrap();
    assert_eq!(common.models, detector.models);
    assert_ne!(common.content_hash, detector.content_hash);
}

#[test]
fn comparison_cohort_sample_budget_applies_before_label_rehash_or_selection() {
    let mut c = case(&[]);
    c.label.as_mut().unwrap().reasons =
        vec!["x".repeat(ComparisonRules::baseline().maximum_sample_bytes)];
    assert_eq!(
        c.select(ResearchTrack::Common).unwrap_err().code,
        "capacity_exceeded"
    );
}
