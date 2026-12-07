//! Exact continuous response errors. Input membership and source authority belong to the caller.
use super::{
    error::{DomainError, Result},
    research_labels::ResearchLabelValue,
    research_request::{ResearchResponse, ResearchTarget},
    state_numeric::{difference, divide, number, product, store, sum},
    validation_rules::ValidationRules,
};
use rust_decimal::Decimal;
use serde::Serialize;

pub const VALIDATION_CONTINUOUS_VERSION: &str = "m4-validation-continuous-errors-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationContinuousStatus {
    Scored,
    NoEligibleSamples,
    NotApplicable,
    NumericalFailure,
}

/// Relative to the complete original target, without percentage or executable-return conversion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationContinuousUnit {
    OriginalResponse,
    SquaredOriginalResponse,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationContinuousFailure {
    /// None only for the final mean; row and cumulative failures retain the original ordinal.
    pub ordinal: Option<usize>,
    pub error: DomainError,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationContinuousMetric {
    pub status: ValidationContinuousStatus,
    pub unit: ValidationContinuousUnit,
    pub eligible_samples: usize,
    pub computed_samples: usize,
    pub failed_samples: usize,
    /// Complete sum and mean only. A successful subset is never returned as the metric.
    pub sum: Option<String>,
    pub mean: Option<String>,
    pub first_row_failure: Option<ValidationContinuousFailure>,
    pub aggregate_failure: Option<ValidationContinuousFailure>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationContinuousMetrics {
    version: String,
    target: ResearchTarget,
    eligible_samples: usize,
    mean_absolute_prediction_error: ValidationContinuousMetric,
    mean_squared_prediction_error: ValidationContinuousMetric,
    mean_prediction_bias: ValidationContinuousMetric,
}
impl ValidationContinuousMetrics {
    pub fn target(&self) -> &ResearchTarget {
        &self.target
    }
    pub fn eligible_samples(&self) -> usize {
        self.eligible_samples
    }
    pub fn absolute_error(&self) -> &ValidationContinuousMetric {
        &self.mean_absolute_prediction_error
    }
    pub fn squared_error(&self) -> &ValidationContinuousMetric {
        &self.mean_squared_prediction_error
    }
    pub fn bias(&self) -> &ValidationContinuousMetric {
        &self.mean_prediction_bias
    }
}

fn numeric<T>(result: Result<T>) -> Result<T> {
    result.map_err(|e| {
        DomainError::new(
            "numerical_failure",
            "validation_continuous_arithmetic",
            &e.reason,
        )
    })
}
fn quantize(value: Result<Decimal>) -> Result<Decimal> {
    numeric(value).and_then(|v| number(&store(v)))
}
fn failure(ordinal: Option<usize>, error: DomainError) -> ValidationContinuousFailure {
    ValidationContinuousFailure { ordinal, error }
}

#[derive(Default)]
struct Accumulator {
    computed: usize,
    failed: usize,
    sum: Decimal,
    first_row_failure: Option<ValidationContinuousFailure>,
    aggregate_failure: Option<ValidationContinuousFailure>,
}
impl Accumulator {
    fn observe(&mut self, value: Result<Decimal>, ordinal: usize) {
        match value {
            Ok(value) => {
                self.computed += 1;
                if self.aggregate_failure.is_none() {
                    match numeric(sum([self.sum, value])) {
                        Ok(total) => self.sum = total,
                        Err(e) => self.aggregate_failure = Some(failure(Some(ordinal), e)),
                    }
                }
            }
            Err(e) => {
                self.failed += 1;
                if self.first_row_failure.is_none() {
                    self.first_row_failure = Some(failure(Some(ordinal), e));
                }
            }
        }
    }

    fn finish(
        &self,
        eligible: usize,
        applicable: bool,
        unit: ValidationContinuousUnit,
    ) -> ValidationContinuousMetric {
        use ValidationContinuousStatus::*;
        let mut result = ValidationContinuousMetric {
            status: if !applicable {
                NotApplicable
            } else if eligible == 0 {
                NoEligibleSamples
            } else if self.failed > 0 || self.aggregate_failure.is_some() {
                NumericalFailure
            } else {
                Scored
            },
            unit,
            eligible_samples: eligible,
            computed_samples: self.computed,
            failed_samples: self.failed,
            sum: None,
            mean: None,
            first_row_failure: self.first_row_failure.clone(),
            aggregate_failure: self.aggregate_failure.clone(),
        };
        if result.status == Scored {
            match numeric(divide(self.sum, Decimal::from(eligible))) {
                Ok(mean) => {
                    result.sum = Some(self.sum.normalize().to_string());
                    result.mean = Some(store(mean));
                }
                Err(e) => {
                    result.status = NumericalFailure;
                    result.aggregate_failure = Some(failure(None, e));
                }
            }
        }
        result
    }
}

/// O(1) numeric state. Callers supply original eligible rows in increasing ordinal order.
/// This accumulator does not authorize a sample, an independent test, or a complete source.
pub struct ValidationContinuousAccumulator {
    target: ResearchTarget,
    maximum_samples: usize,
    eligible: usize,
    last_ordinal: Option<usize>,
    absolute: Accumulator,
    squared: Accumulator,
    bias: Accumulator,
}
impl ValidationContinuousAccumulator {
    pub fn new(target: &ResearchTarget, rules: &ValidationRules) -> Result<Self> {
        rules.validate()?;
        Ok(Self {
            target: target.normalized()?,
            maximum_samples: rules.maximum_total_samples,
            eligible: 0,
            last_ordinal: None,
            absolute: Accumulator::default(),
            squared: Accumulator::default(),
            bias: Accumulator::default(),
        })
    }

    /// Malformed/mixed input does not advance state; numerical failures remain in the denominator.
    pub fn observe(
        &mut self,
        ordinal: usize,
        prediction: &str,
        response: &ResearchLabelValue,
    ) -> Result<()> {
        if self.eligible >= self.maximum_samples || ordinal >= self.maximum_samples {
            return Err(DomainError::new(
                "capacity_exceeded",
                "validation_continuous_samples",
                "original numeric observations exceed the registered total bound",
            ));
        }
        if self
            .last_ordinal
            .is_some_and(|previous| previous >= ordinal)
        {
            return Err(DomainError::new(
                "context_conflict",
                "validation_continuous_order",
                "original eligible ordinals must increase without duplicates",
            ));
        }
        let predicted = number(prediction)?;
        let actual = match (&self.target.response, response) {
            (ResearchResponse::Continuous {}, ResearchLabelValue::Continuous { value }) => {
                Some(number(value)?)
            }
            (ResearchResponse::Binary { .. }, ResearchLabelValue::Binary { measurement, .. }) => {
                number(measurement)?;
                None
            }
            _ => {
                return Err(DomainError::new(
                    "context_conflict",
                    "validation_continuous_response",
                    "response kind differs from the complete registered target",
                ));
            }
        };
        if let Some(actual) = actual {
            let error = numeric(difference(predicted, actual));
            let absolute = quantize(error.clone().map(|v| v.abs()));
            // Square the original exact difference, not its already quantized bias.
            let squared = quantize(error.clone().and_then(|v| product(v, v)));
            let bias = quantize(error);
            self.absolute.observe(absolute, ordinal);
            self.squared.observe(squared, ordinal);
            self.bias.observe(bias, ordinal);
        }
        self.eligible += 1;
        self.last_ordinal = Some(ordinal);
        Ok(())
    }

    pub fn finish(&self) -> ValidationContinuousMetrics {
        let applicable = matches!(self.target.response, ResearchResponse::Continuous {});
        use ValidationContinuousUnit::*;
        ValidationContinuousMetrics {
            version: VALIDATION_CONTINUOUS_VERSION.into(),
            target: self.target.clone(),
            eligible_samples: self.eligible,
            mean_absolute_prediction_error: self.absolute.finish(
                self.eligible,
                applicable,
                OriginalResponse,
            ),
            mean_squared_prediction_error: self.squared.finish(
                self.eligible,
                applicable,
                SquaredOriginalResponse,
            ),
            mean_prediction_bias: self
                .bias
                .finish(self.eligible, applicable, OriginalResponse),
        }
    }
}

#[cfg(test)]
#[path = "validation_continuous_tests.rs"]
mod tests;
