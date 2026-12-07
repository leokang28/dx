use super::super::{
    error::{DomainError, Result},
    state_inputs::conflict,
    state_numeric::number,
    validation_ranking::ValidationRankingStatus as Ranking,
    validation_reliability::ValidationReliabilityStatus as Reliability,
    validation_resampling_batch::ValidationResamplingStatistic,
    validation_weighted_additive::{
        ValidationAdditiveDifferenceStatus as Difference, ValidationAdditiveStatus as Additive,
        ValidationWeightedAdditiveMetric,
    },
};
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationIntervalSelection {
    CandidateMean,
    BaselineMean,
    PairedImprovement,
    AveragePrecision,
    ExpectedCalibrationError,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationIntervalValueStatus {
    Finite,
    PositiveInfinity,
    NoEligibleSamples,
    NoPositiveSamples,
    NotApplicable,
    NumericalFailure,
    NonFiniteDifference,
}
#[derive(Clone, Debug, Serialize)]
pub struct ValidationIntervalPoint {
    pub status: ValidationIntervalValueStatus,
    pub value: Option<String>,
    pub statistic_hash: String,
    pub first_error: Option<DomainError>,
}
#[derive(Clone, Debug, Serialize)]
pub struct ValidationIntervalObservation {
    pub replicate: usize,
    pub status: ValidationIntervalValueStatus,
    pub value: Option<String>,
    pub entry_hash: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ValidationIntervalCounts {
    pub finite: usize,
    pub positive_infinity: usize,
    pub no_eligible_samples: usize,
    pub no_positive_samples: usize,
    pub not_applicable: usize,
    pub numerical_failure: usize,
    pub non_finite_difference: usize,
}
impl ValidationIntervalCounts {
    pub(super) fn observe(&mut self, status: ValidationIntervalValueStatus) {
        use ValidationIntervalValueStatus::*;
        match status {
            Finite => self.finite += 1,
            PositiveInfinity => self.positive_infinity += 1,
            NoEligibleSamples => self.no_eligible_samples += 1,
            NoPositiveSamples => self.no_positive_samples += 1,
            NotApplicable => self.not_applicable += 1,
            NumericalFailure => self.numerical_failure += 1,
            NonFiniteDifference => self.non_finite_difference += 1,
        }
    }
    pub(super) fn total(&self) -> usize {
        self.finite
            + self.positive_infinity
            + self.no_eligible_samples
            + self.no_positive_samples
            + self.not_applicable
            + self.numerical_failure
            + self.non_finite_difference
    }
}
pub(super) struct Projection<'a> {
    pub status: ValidationIntervalValueStatus,
    pub value: Option<String>,
    pub error: Option<&'a DomainError>,
}
fn additive(
    value: &ValidationWeightedAdditiveMetric,
) -> (
    ValidationIntervalValueStatus,
    Option<&str>,
    Option<&DomainError>,
) {
    use ValidationIntervalValueStatus as V;
    (
        match value.status {
            Additive::Scored => V::Finite,
            Additive::PositiveInfinity => V::PositiveInfinity,
            Additive::NoEligibleSamples => V::NoEligibleSamples,
            Additive::NotApplicable => V::NotApplicable,
            Additive::NumericalFailure => V::NumericalFailure,
        },
        value.mean.as_deref(),
        value
            .first_row_failure
            .as_ref()
            .map(|v| &v.error)
            .or_else(|| value.aggregate_failure.as_ref().map(|v| &v.error)),
    )
}
pub(super) fn project(
    statistic: &ValidationResamplingStatistic,
    selection: ValidationIntervalSelection,
) -> Result<Projection<'_>> {
    use ValidationIntervalSelection as S;
    use ValidationIntervalValueStatus as V;
    let (status, value, error) = match (statistic, selection) {
        (ValidationResamplingStatistic::Additive(v), S::CandidateMean) => additive(&v.candidate),
        (ValidationResamplingStatistic::Additive(v), S::BaselineMean) => additive(
            v.baseline
                .as_ref()
                .ok_or_else(|| conflict("validation_interval_baseline"))?,
        ),
        (ValidationResamplingStatistic::Additive(v), S::PairedImprovement) => {
            let difference = v
                .paired_improvement
                .as_ref()
                .ok_or_else(|| conflict("validation_interval_pair"))?;
            (
                match difference.status {
                    Difference::Scored => V::Finite,
                    Difference::NoEligibleSamples => V::NoEligibleSamples,
                    Difference::NotApplicable => V::NotApplicable,
                    Difference::NonFinite => V::NonFiniteDifference,
                    Difference::NumericalFailure => V::NumericalFailure,
                },
                difference.mean.as_deref(),
                difference
                    .error
                    .as_ref()
                    .or_else(|| v.candidate.first_row_failure.as_ref().map(|v| &v.error))
                    .or_else(|| v.candidate.aggregate_failure.as_ref().map(|v| &v.error))
                    .or_else(|| {
                        v.baseline.as_ref().and_then(|v| {
                            v.first_row_failure
                                .as_ref()
                                .map(|f| &f.error)
                                .or_else(|| v.aggregate_failure.as_ref().map(|f| &f.error))
                        })
                    }),
            )
        }
        (ValidationResamplingStatistic::Ranking(v), S::AveragePrecision) => (
            match v.status {
                Ranking::Scored => V::Finite,
                Ranking::NoEligibleSamples => V::NoEligibleSamples,
                Ranking::NoPositiveSamples => V::NoPositiveSamples,
                Ranking::NotApplicable => V::NotApplicable,
                Ranking::NumericalFailure => V::NumericalFailure,
            },
            v.average_precision
                .as_ref()
                .and_then(|v| v.value.as_deref()),
            v.numerical_error
                .as_ref()
                .or_else(|| v.average_precision.as_ref().and_then(|v| v.error.as_ref())),
        ),
        (ValidationResamplingStatistic::Reliability(v), S::ExpectedCalibrationError) => (
            match v.status {
                Reliability::Scored => V::Finite,
                Reliability::NotApplicable => V::NotApplicable,
                _ => V::NoEligibleSamples,
            },
            v.ece.as_deref(),
            None,
        ),
        _ => return Err(conflict("validation_interval_selection")),
    };
    let value = if status == V::Finite {
        let value =
            number(value.ok_or_else(|| conflict("validation_interval_finite_value"))?)?.normalize();
        if value.scale() > 12 {
            return Err(conflict("validation_interval_value_precision"));
        }
        Some(value.to_string())
    } else {
        if value.is_some() {
            return Err(conflict("validation_interval_nonfinite_value"));
        }
        None
    };
    Ok(Projection {
        status,
        value,
        error,
    })
}
