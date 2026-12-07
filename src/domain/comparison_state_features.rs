//! Fixed B6 columns. Values retain the original exact state arithmetic and independent qualification.
use super::{
    comparison_features::{
        ComparisonFeatureCell, ComparisonFeatureContext, ComparisonFeatureCoverage,
        ComparisonFeatureDefinition, ComparisonFeatureUnit, ComparisonFeatureValue,
        ComparisonSourceReference,
    },
    comparison_rules::ComparisonRules,
    error::Result,
    research_capabilities::ResearchFeatureFamily,
    research_state_qualification::ResearchStateRunEvidence,
    state_features::MetricStatus,
    state_inputs::conflict,
    state_rules::{StateMetric, ThemeState},
    state_tracking::StateSnapshot,
};
use std::collections::BTreeMap;

const METRICS: [(StateMetric, &str, ComparisonFeatureUnit); 4] = [
    (
        StateMetric::Breadth,
        "state_frozen_breadth",
        ComparisonFeatureUnit::Fraction,
    ),
    (
        StateMetric::AbnormalReturn,
        "state_frozen_residual_mean",
        ComparisonFeatureUnit::SignedScore,
    ),
    (
        StateMetric::Activity,
        "state_frozen_activity_mean",
        ComparisonFeatureUnit::Ratio,
    ),
    (
        StateMetric::PriceExtension,
        "state_window_price_extension",
        ComparisonFeatureUnit::CoordinateReturn,
    ),
];
const STATES: [(ThemeState, &str); 10] = [
    (ThemeState::Unobserved, "state_is_unobserved"),
    (ThemeState::Anomaly, "state_is_anomaly"),
    (ThemeState::Emerging, "state_is_emerging"),
    (ThemeState::Expanding, "state_is_expanding"),
    (ThemeState::Crowded, "state_is_crowded"),
    (ThemeState::Diverging, "state_is_diverging"),
    (ThemeState::Recovering, "state_is_recovering"),
    (ThemeState::Consolidating, "state_is_consolidating"),
    (ThemeState::Declining, "state_is_declining"),
    (ThemeState::Inactive, "state_is_inactive"),
];
pub fn state_feature_definitions() -> Vec<ComparisonFeatureDefinition> {
    METRICS
        .iter()
        .map(|(_, key, unit)| {
            (
                *key,
                *unit,
                "original_independently_qualified_state_measure_v1",
            )
        })
        .chain(STATES.iter().map(|(_, key)| {
            (
                *key,
                ComparisonFeatureUnit::Flag,
                "original_independently_qualified_state_label_v1",
            )
        }))
        .map(|(key, unit, formula)| ComparisonFeatureDefinition {
            key: key.into(),
            family: ResearchFeatureFamily::States,
            unit,
            formula: formula.into(),
            known_absence_encoding: None,
            not_applicable_encoding: None,
        })
        .collect()
}

pub(crate) struct StateCellInput<'a> {
    pub snapshot: &'a StateSnapshot,
    pub qualification: &'a ResearchStateRunEvidence,
    pub missing: Option<&'a str>,
    pub source: &'a str,
}
/// Crate-internal projection after the application has constructed an original-source proof.
pub(crate) fn project_state_cells(
    input: StateCellInput<'_>,
    context: &ComparisonFeatureContext,
    inventory: &BTreeMap<String, ComparisonSourceReference>,
    rules: &ComparisonRules,
) -> Result<Vec<ComparisonFeatureCell>> {
    let StateCellInput {
        snapshot,
        qualification,
        missing,
        source,
    } = input;
    let definitions = state_feature_definitions();
    let mut cells = Vec::with_capacity(definitions.len());
    for (i, definition) in definitions.iter().enumerate() {
        let (value, coverage) = if let Some((metric, _, _)) = METRICS.get(i) {
            let measure = snapshot
                .frame
                .metrics
                .get(metric)
                .ok_or_else(|| conflict("comparison_state_metric"))?;
            let reason = missing.or(match measure.status {
                MetricStatus::Observed if qualification.qualified_metrics.contains(metric) => None,
                MetricStatus::Observed => Some("state_metric_independence_unproven"),
                MetricStatus::Unknown => Some("original_state_metric_unknown"),
                MetricStatus::WaitingWindow => Some("original_state_metric_waiting_window"),
                MetricStatus::NotApplicable => Some("original_state_metric_not_applicable"),
            });
            let value = if let Some(reason) = reason {
                ComparisonFeatureValue::Missing {
                    reason: reason.into(),
                }
            } else {
                ComparisonFeatureValue::Observed {
                    value: measure
                        .value
                        .clone()
                        .ok_or_else(|| conflict("comparison_state_metric_value"))?,
                }
            };
            (
                value,
                ComparisonFeatureCoverage {
                    covered: measure.sample_count,
                    expected: Some(measure.denominator),
                },
            )
        } else {
            let reason = missing.or(if qualification.state_label_qualified {
                None
            } else {
                Some("original_state_label_independence_unproven")
            });
            let value = if let Some(reason) = reason {
                ComparisonFeatureValue::Missing {
                    reason: reason.into(),
                }
            } else {
                ComparisonFeatureValue::Observed {
                    value: if snapshot.state == STATES[i - METRICS.len()].0 {
                        "1"
                    } else {
                        "0"
                    }
                    .into(),
                }
            };
            (
                value,
                ComparisonFeatureCoverage {
                    covered: qualification.independent_members_at_freeze,
                    expected: Some(qualification.frozen_denominator),
                },
            )
        };
        let cell = ComparisonFeatureCell {
            key: definition.key.clone(),
            value,
            coverage,
            sources: vec![source.into()],
        };
        cell.validate(definition, inventory, context, rules)?;
        cells.push(cell);
    }
    Ok(cells)
}
