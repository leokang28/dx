//! Counting only; complete identities and batch ownership are validated by the caller.
use super::{
    comparison_cohorts::ComparisonCohortExclusion,
    comparison_trigger::{
        ComparisonOutcomeEventExclusion, ComparisonOutcomeEventState, ComparisonTriggerComponent,
        ComparisonTriggerRow, ComparisonTriggerState, ComparisonTriggerUnknown,
    },
    error::Result,
    research_partitions::ResearchStage,
    state_numeric::{divide, store},
};
use rust_decimal::Decimal;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ComparisonDetectionCounts {
    pub registered: usize,
    pub population: usize,
    pub outside_population: usize,
    pub known_labels: usize,
    pub unknown_labels: usize,
    pub features_available: usize,
    pub prediction_input_eligible: usize,
    pub label_use_eligible: usize,
    pub in_sample: usize,
    pub predicted: usize,
    pub unknown_prediction: usize,
    pub triggered: usize,
    pub not_triggered: usize,
    pub positive: usize,
    pub negative: usize,
    pub unknown_event: usize,
    pub not_applicable_event: usize,
    pub eligible_positive: usize,
    pub eligible_negative: usize,
    pub predictable_eligible_positive: usize,
    pub eligible_positive_without_prediction: usize,
    pub eligible_not_triggered_positive: usize,
    pub eligible_triggered_positive: usize,
    pub eligible_triggered_negative: usize,
    pub triggered_positive: usize,
    pub triggered_negative: usize,
    pub triggered_unknown: usize,
    pub triggered_not_applicable: usize,
    pub evaluation_excluded_triggers: usize,
    pub input_exclusions: BTreeMap<ComparisonCohortExclusion, usize>,
    pub label_exclusions: BTreeMap<ComparisonCohortExclusion, usize>,
    pub event_exclusions: BTreeMap<ComparisonOutcomeEventExclusion, usize>,
    pub prediction_unknown_reasons: BTreeMap<ComparisonTriggerUnknown, usize>,
}
impl ComparisonDetectionCounts {
    pub(super) fn observe(
        &mut self,
        row: &ComparisonTriggerRow,
        component: &ComparisonTriggerComponent,
    ) {
        self.observe_state(row, component, component.state);
    }
    pub(super) fn observe_state(
        &mut self,
        row: &ComparisonTriggerRow,
        component: &ComparisonTriggerComponent,
        state: ComparisonTriggerState,
    ) {
        // Each count is bounded by the fully validated <=65536 original sample slots.
        let known = row.original_label().is_some_and(|l| l.value.is_some());
        let population = row.original_isolation().interval.population_member;
        let predicted = state != ComparisonTriggerState::Unknown;
        let triggered = state == ComparisonTriggerState::Triggered;
        let eligible = row.outcome().evaluation_eligible;
        self.registered += 1;
        self.population += usize::from(population);
        self.outside_population += usize::from(!population);
        self.known_labels += usize::from(known);
        self.unknown_labels += usize::from(!known);
        self.features_available += usize::from(row.cohort().features_available);
        self.prediction_input_eligible += usize::from(row.cohort().prediction_input_eligible);
        self.label_use_eligible += usize::from(row.cohort().label_use_eligible);
        self.in_sample += usize::from(row.cohort().in_sample);
        self.predicted += usize::from(predicted);
        self.unknown_prediction += usize::from(!predicted);
        self.triggered += usize::from(triggered);
        self.not_triggered += usize::from(state == ComparisonTriggerState::NotTriggered);
        self.evaluation_excluded_triggers += usize::from(triggered && !eligible);
        match row.outcome().state {
            ComparisonOutcomeEventState::Positive => {
                self.positive += 1;
                self.triggered_positive += usize::from(triggered);
                self.eligible_positive += usize::from(eligible);
                self.predictable_eligible_positive += usize::from(eligible && predicted);
                self.eligible_positive_without_prediction += usize::from(eligible && !predicted);
                self.eligible_not_triggered_positive +=
                    usize::from(eligible && predicted && !triggered);
                self.eligible_triggered_positive += usize::from(eligible && triggered);
            }
            ComparisonOutcomeEventState::Negative => {
                self.negative += 1;
                self.triggered_negative += usize::from(triggered);
                self.eligible_negative += usize::from(eligible);
                self.eligible_triggered_negative += usize::from(eligible && triggered);
            }
            ComparisonOutcomeEventState::Unknown => {
                self.unknown_event += 1;
                self.triggered_unknown += usize::from(triggered);
            }
            ComparisonOutcomeEventState::NotApplicable => {
                self.not_applicable_event += 1;
                self.triggered_not_applicable += usize::from(triggered);
            }
        }
        for reason in &row.cohort().prediction_exclusions {
            *self.input_exclusions.entry(*reason).or_default() += 1;
        }
        for reason in &row.cohort().label_exclusions {
            *self.label_exclusions.entry(*reason).or_default() += 1;
        }
        for reason in &row.outcome().exclusions {
            *self.event_exclusions.entry(*reason).or_default() += 1;
        }
        if let Some(reason) = component.unknown_reason {
            *self.prediction_unknown_reasons.entry(reason).or_default() += 1;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonCoverageStatus {
    Available,
    IncompletePredictions,
    NoPositiveDenominator,
    NotApplicable,
    ModelUnavailable,
    Unsupported,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonCoverage {
    pub status: ComparisonCoverageStatus,
    pub numerator: usize,
    pub denominator: usize,
    pub value: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonDetectionMetrics {
    pub counts: ComparisonDetectionCounts,
    pub conditional_coverage: ComparisonCoverage,
    pub predictable_coverage: ComparisonCoverage,
    /// Actual daily rows expose this count per source date; no cross-stage daily average.
    pub known_false_positive_triggers: Option<usize>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonDetectionScopes {
    /// Audit totals only: never a Train/Tune/Calibration/Test mixed performance ratio.
    pub all: ComparisonDetectionCounts,
    pub stages: BTreeMap<ResearchStage, ComparisonDetectionMetrics>,
    pub outside_partitions: ComparisonDetectionCounts,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct ScopeCounts {
    all: ComparisonDetectionCounts,
    stages: BTreeMap<ResearchStage, ComparisonDetectionCounts>,
    outside: ComparisonDetectionCounts,
}
impl Default for ScopeCounts {
    fn default() -> Self {
        Self {
            all: ComparisonDetectionCounts::default(),
            stages: ResearchStage::ALL
                .into_iter()
                .map(|s| (s, ComparisonDetectionCounts::default()))
                .collect(),
            outside: ComparisonDetectionCounts::default(),
        }
    }
}
impl ScopeCounts {
    pub(super) fn observe(
        &mut self,
        row: &ComparisonTriggerRow,
        component: &ComparisonTriggerComponent,
    ) {
        self.observe_state(row, component, component.state);
    }
    pub(super) fn observe_state(
        &mut self,
        row: &ComparisonTriggerRow,
        component: &ComparisonTriggerComponent,
        state: ComparisonTriggerState,
    ) {
        self.all.observe_state(row, component, state);
        match row.original_isolation().stage {
            Some(stage) => self
                .stages
                .get_mut(&stage)
                .expect("fixed four stages")
                .observe_state(row, component, state),
            None => self.outside.observe_state(row, component, state),
        }
    }
    pub(super) fn finish(
        self,
        event_defined: bool,
        supported: bool,
        predictor: bool,
    ) -> Result<ComparisonDetectionScopes> {
        let metrics = |counts: ComparisonDetectionCounts| -> Result<ComparisonDetectionMetrics> {
            let ratio = |denominator, incomplete| {
                use ComparisonCoverageStatus::*;
                let status = if !event_defined {
                    NotApplicable
                } else if !supported {
                    Unsupported
                } else if !predictor {
                    ModelUnavailable
                } else if denominator == 0 {
                    NoPositiveDenominator
                } else if incomplete {
                    IncompletePredictions
                } else {
                    Available
                };
                let value = if matches!(status, Available | IncompletePredictions) {
                    Some(store(divide(
                        Decimal::from(counts.eligible_triggered_positive),
                        Decimal::from(denominator),
                    )?))
                } else {
                    None
                };
                Ok::<_, super::error::DomainError>(ComparisonCoverage {
                    status,
                    numerator: counts.eligible_triggered_positive,
                    denominator,
                    value,
                })
            };
            Ok(ComparisonDetectionMetrics {
                conditional_coverage: ratio(
                    counts.eligible_positive,
                    counts.eligible_positive_without_prediction > 0,
                )?,
                predictable_coverage: ratio(counts.predictable_eligible_positive, false)?,
                known_false_positive_triggers: (event_defined && supported && predictor)
                    .then_some(counts.eligible_triggered_negative),
                counts,
            })
        };
        Ok(ComparisonDetectionScopes {
            all: self.all,
            stages: self
                .stages
                .into_iter()
                .map(|(s, c)| Ok((s, metrics(c)?)))
                .collect::<Result<_>>()?,
            outside_partitions: self.outside,
        })
    }
}
