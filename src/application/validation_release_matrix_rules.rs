//! Classification of existing immutable facts, not fitting, statistical support or publication.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationSensitivityKind {
    Threshold,
    TrainingWindow,
    ModelVersion,
}
impl ValidationSensitivityKind {
    pub const ALL: [Self; 3] = [Self::Threshold, Self::TrainingWindow, Self::ModelVersion];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationSensitivityCoverageGap {
    NoDeclaredScenario,
    NoVerifiedParameterChange,
}
#[derive(Debug, Serialize)]
pub struct ValidationSensitivityCoverage {
    pub kind: ValidationSensitivityKind,
    pub scenario_indices: Vec<usize>,
    /// Actual original parameter differences only, never fitted/stable/statistically qualified.
    pub verified_parameter_change_indices: Vec<usize>,
    pub gap: Option<ValidationSensitivityCoverageGap>,
}
pub(super) fn coverage(kind: ValidationSensitivityKind) -> ValidationSensitivityCoverage {
    ValidationSensitivityCoverage {
        kind,
        scenario_indices: vec![],
        verified_parameter_change_indices: vec![],
        gap: None,
    }
}
pub(super) fn finish_coverage(value: &mut ValidationSensitivityCoverage) {
    value.gap = if value.scenario_indices.is_empty() {
        Some(ValidationSensitivityCoverageGap::NoDeclaredScenario)
    } else if value.verified_parameter_change_indices.is_empty() {
        Some(ValidationSensitivityCoverageGap::NoVerifiedParameterChange)
    } else {
        None
    };
}
pub(super) fn kind(scenario: &ValidationScenarioKind) -> Option<ValidationSensitivityKind> {
    match scenario {
        ValidationScenarioKind::Main { .. } => None,
        ValidationScenarioKind::Threshold { .. } => Some(ValidationSensitivityKind::Threshold),
        ValidationScenarioKind::TrainingWindow { .. } => {
            Some(ValidationSensitivityKind::TrainingWindow)
        }
        ValidationScenarioKind::ModelVersion { .. } => {
            Some(ValidationSensitivityKind::ModelVersion)
        }
    }
}
pub(super) fn verified_change(kind: ValidationSensitivityKind, assessment: Assessment) -> bool {
    matches!(
        (kind, assessment),
        (
            ValidationSensitivityKind::Threshold,
            Assessment::ThresholdReusesOriginal
        ) | (
            ValidationSensitivityKind::TrainingWindow,
            Assessment::TrainingWindowChanged
        ) | (
            ValidationSensitivityKind::ModelVersion,
            Assessment::RegisteredModelRulesChanged
        )
    )
}
pub(super) fn retrospective(kind: &ValidationScenarioKind) -> bool {
    let source = match kind {
        ValidationScenarioKind::Main { source }
        | ValidationScenarioKind::TrainingWindow { source, .. } => Some(source),
        ValidationScenarioKind::ModelVersion {
            alternative: ValidationModelAlternative::Selected { source },
            ..
        } => Some(source),
        _ => None,
    };
    source.is_some_and(|s| {
        matches!(
            s.as_ref(),
            ValidationSourceSelection::RetrospectiveReview { .. }
        )
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationReleaseStratumGap {
    UnsupportedOriginalHistory,
    IncompleteOriginalSources,
    CompleteDependencyCountsUnavailable,
    NoRepresentedRows,
}
#[derive(Debug, Serialize)]
pub struct ValidationReleaseStratum<'a> {
    pub required: Option<Required>,
    pub original: &'a ValidationStrataBucket,
    pub gaps: Vec<ValidationReleaseStratumGap>,
}
pub(super) fn requirement(dimension: Dimension, band: Band) -> Option<Required> {
    match (dimension, band) {
        (Dimension::Market, Band::Low) => Some(Required::MarketLow),
        (Dimension::Market, Band::Middle) => Some(Required::MarketMiddle),
        (Dimension::Market, Band::High) => Some(Required::MarketHigh),
        (Dimension::Liquidity, Band::Low) => Some(Required::LiquidityLow),
        (Dimension::Liquidity, Band::Middle) => Some(Required::LiquidityMiddle),
        (Dimension::Liquidity, Band::High) => Some(Required::LiquidityHigh),
        (Dimension::HistoricalRegime, _) => Some(Required::HistoricalRegime),
        (Dimension::HistoricalIndustry, _) => Some(Required::HistoricalIndustry),
        _ => None,
    }
}
pub(super) fn stratum<'a>(
    bucket: &'a ValidationStrataBucket,
    required: &[Required],
) -> ValidationReleaseStratum<'a> {
    let marked = requirement(bucket.dimension, bucket.band).filter(|r| required.contains(r));
    let mut gaps = match bucket.availability {
        Availability::UnsupportedOriginalHistory => {
            vec![ValidationReleaseStratumGap::UnsupportedOriginalHistory]
        }
        Availability::IncompleteOriginalSources => {
            vec![ValidationReleaseStratumGap::IncompleteOriginalSources]
        }
        Availability::ClassifiedOriginalRows => vec![],
    };
    // Local classification can be complete while another protocol source failed.
    // Without the full graph, represented/group counts remain unknown, never zero.
    match bucket.counts.represented.as_ref() {
        None => gaps.push(ValidationReleaseStratumGap::CompleteDependencyCountsUnavailable),
        Some(represented)
            if bucket.availability == Availability::ClassifiedOriginalRows
                && represented.rows.registered == 0 =>
        {
            gaps.push(ValidationReleaseStratumGap::NoRepresentedRows);
        }
        Some(_) => {}
    }
    ValidationReleaseStratum {
        required: marked,
        original: bucket,
        gaps,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationReleaseRollingGap {
    CompleteAuditUnavailable,
    FinalHoldoutInFitting,
}
#[derive(Debug, Serialize)]
pub struct ValidationReleaseRolling<'a> {
    pub source_index: usize,
    pub original: Option<&'a ValidationRollingSourceCounts>,
    pub gaps: Vec<ValidationReleaseRollingGap>,
}
pub(super) fn rolling(
    source_index: usize,
    original: Option<&ValidationRollingSourceCounts>,
) -> ValidationReleaseRolling<'_> {
    let gaps = match original {
        None => vec![ValidationReleaseRollingGap::CompleteAuditUnavailable],
        Some(value) if value.final_holdout_fitting_rows != 0 => {
            vec![ValidationReleaseRollingGap::FinalHoldoutInFitting]
        }
        _ => vec![],
    };
    // Unknown/excluded declarations retain original diagnostics. They are not proof of actual use.
    ValidationReleaseRolling {
        source_index,
        original,
        gaps,
    }
}
