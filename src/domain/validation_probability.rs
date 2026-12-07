//! Numeric scoring only. Actual calibrated probability and original source authority are separate.
use super::{
    error::{DomainError, Result},
    state_numeric::{difference, number, product, store},
    validation_logarithm::{ProbabilityLogContext, ValidationProbabilityLog},
    validation_rules::ValidationRules,
};
use rust_decimal::Decimal;
use serde::Serialize;

#[path = "validation_probability_totals.rs"]
mod totals;
use totals::MetricAccumulator;
pub use totals::{
    ValidationProbabilityFailure, ValidationProbabilityMetric, ValidationProbabilityStatus,
    ValidationProbabilityUnit,
};

pub const VALIDATION_PROBABILITY_VERSION: &str = "m4-validation-probability-scoring-v1";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ValidationProbabilityCounts {
    pub registered_samples: usize,
    pub not_applicable_samples: usize,
    pub known_events: usize,
    pub unknown_events: usize,
    pub probabilities: usize,
    pub missing_probabilities: usize,
    pub eligible_samples: usize,
    pub eligible_positive: usize,
    pub eligible_negative: usize,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ValidationProbabilityLoss {
    Finite { value: String },
    PositiveInfinity,
    NumericalFailure { error: DomainError },
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationProbabilityRowStatus {
    Evaluated,
    NotApplicable,
    MissingProbability,
    UnknownEvent,
    MissingProbabilityAndUnknownEvent,
}

/// No calibrated-source or release claim. The logarithm is ln(p) or ln(1-p), not its negated loss.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationProbabilityRow {
    pub ordinal: usize,
    pub probability: Option<String>,
    pub positive: Option<bool>,
    pub status: ValidationProbabilityRowStatus,
    pub brier: Option<ValidationProbabilityLoss>,
    pub log_loss: Option<ValidationProbabilityLoss>,
    pub logarithm: Option<ValidationProbabilityLog>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationProbabilityMetrics {
    pub version: &'static str,
    pub event_defined: bool,
    pub counts: ValidationProbabilityCounts,
    pub brier: ValidationProbabilityMetric,
    pub log_loss: ValidationProbabilityMetric,
}

fn numeric<T>(result: Result<T>) -> Result<T> {
    result.map_err(|e| {
        DomainError::new(
            "numerical_failure",
            "validation_probability_arithmetic",
            &e.reason,
        )
    })
}

enum CalculatedLoss {
    Finite(Decimal),
    Infinite,
    Failed(DomainError),
}
impl CalculatedLoss {
    fn from_result(result: Result<Decimal>) -> Self {
        match result {
            Ok(value) => Self::Finite(value),
            Err(error) => Self::Failed(error),
        }
    }
    fn view(&self) -> ValidationProbabilityLoss {
        match self {
            Self::Finite(value) => ValidationProbabilityLoss::Finite {
                value: value.normalize().to_string(),
            },
            Self::Infinite => ValidationProbabilityLoss::PositiveInfinity,
            Self::Failed(error) => ValidationProbabilityLoss::NumericalFailure {
                error: error.clone(),
            },
        }
    }
}

// Never mistake a caller's cancellation/error for an arithmetic failure to retain in the metric.
enum LogError<E> {
    Numeric(DomainError),
    Caller(E),
}
impl<E> From<DomainError> for LogError<E> {
    fn from(value: DomainError) -> Self {
        Self::Numeric(value)
    }
}

/// Constant-space scalar state, bounded by the registered total number and original ordinal.
#[derive(Clone)]
pub struct ValidationProbabilityAccumulator {
    event_defined: bool,
    maximum_samples: usize,
    last_ordinal: Option<usize>,
    counts: ValidationProbabilityCounts,
    brier: MetricAccumulator,
    log_loss: MetricAccumulator,
    logarithm: ProbabilityLogContext,
}
impl ValidationProbabilityAccumulator {
    pub fn new<E: From<DomainError>>(
        event_defined: bool,
        rules: &ValidationRules,
        check: &dyn Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<Self, E> {
        let logarithm = ProbabilityLogContext::new(rules, check)?;
        Ok(Self {
            event_defined,
            maximum_samples: rules.maximum_total_samples,
            last_ordinal: None,
            counts: ValidationProbabilityCounts::default(),
            brier: MetricAccumulator::default(),
            log_loss: MetricAccumulator::default(),
            logarithm,
        })
    }

    fn logarithmic_loss<E>(
        &self,
        probability: Decimal,
        positive: bool,
        check: &dyn Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<(CalculatedLoss, Option<ValidationProbabilityLog>), E> {
        let event_probability = if positive {
            Ok(probability)
        } else {
            numeric(difference(Decimal::ONE, probability))
        };
        let event_probability = match event_probability {
            Ok(value) => value,
            Err(error) => return Ok((CalculatedLoss::Failed(error), None)),
        };
        if event_probability == Decimal::ZERO {
            return Ok((CalculatedLoss::Infinite, None));
        }
        match self
            .logarithm
            .ln(event_probability, &|| check().map_err(LogError::Caller))
        {
            Ok(logarithm) => {
                let loss = match (&logarithm.value, &logarithm.error) {
                    (Some(value), None) => {
                        CalculatedLoss::from_result(numeric(number(value)).map(|v| -v))
                    }
                    (None, Some(error)) => CalculatedLoss::Failed(error.clone()),
                    _ => unreachable!(
                        "certified logarithm always returns exactly one value or error"
                    ),
                };
                Ok((loss, Some(logarithm)))
            }
            Err(LogError::Numeric(error)) => Ok((CalculatedLoss::Failed(error), None)),
            Err(LogError::Caller(error)) => Err(error),
        }
    }

    /// Missing numeric inputs are recorded; invalid inputs and cancellation do not advance state.
    /// The caller must bind these values to an actual frozen calibrator before using them as research.
    pub fn observe<E: From<DomainError>>(
        &mut self,
        ordinal: usize,
        probability: Option<&str>,
        positive: Option<bool>,
        check: &dyn Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<ValidationProbabilityRow, E> {
        check()?;
        if self.counts.registered_samples >= self.maximum_samples || ordinal >= self.maximum_samples
        {
            return Err(DomainError::new(
                "capacity_exceeded",
                "validation_probability_samples",
                "registered numeric sample capacity exceeded",
            )
            .into());
        }
        if self.last_ordinal.is_some_and(|last| ordinal <= last) {
            return Err(DomainError::new(
                "context_conflict",
                "validation_probability_order",
                "original ordinals must increase without duplicates",
            )
            .into());
        }
        let probability = probability.map(number).transpose()?;
        if probability.is_some_and(|p| p < Decimal::ZERO || p > Decimal::ONE) {
            return Err(DomainError::invalid(
                "validation_probability",
                "exact probability in[0,1] required",
            )
            .into());
        }
        if !self.event_defined && (probability.is_some() || positive.is_some()) {
            return Err(DomainError::new(
                "context_conflict",
                "validation_probability_event",
                "undefined event cannot have a probability or binary outcome",
            )
            .into());
        }
        let mut counts = self.counts.clone();
        let mut brier = self.brier.clone();
        let mut log_loss = self.log_loss.clone();
        counts.registered_samples += 1;
        let mut row = ValidationProbabilityRow {
            ordinal,
            probability: probability.map(|v| v.normalize().to_string()),
            positive,
            status: ValidationProbabilityRowStatus::NotApplicable,
            brier: None,
            log_loss: None,
            logarithm: None,
        };
        if !self.event_defined {
            counts.not_applicable_samples += 1;
        } else {
            counts.known_events += usize::from(positive.is_some());
            counts.unknown_events += usize::from(positive.is_none());
            counts.probabilities += usize::from(probability.is_some());
            counts.missing_probabilities += usize::from(probability.is_none());
            use ValidationProbabilityRowStatus::*;
            row.status = match (probability, positive) {
                (None, None) => MissingProbabilityAndUnknownEvent,
                (None, Some(_)) => MissingProbability,
                (Some(_), None) => UnknownEvent,
                (Some(p), Some(y)) => {
                    counts.eligible_samples += 1;
                    counts.eligible_positive += usize::from(y);
                    counts.eligible_negative += usize::from(!y);
                    let squared = numeric(difference(p, Decimal::from(u32::from(y))))
                        .and_then(|d| numeric(product(d, d)))
                        .and_then(|v| numeric(number(&store(v))));
                    let squared = CalculatedLoss::from_result(squared);
                    let (logged, logarithm) = self.logarithmic_loss(p, y, check)?;
                    brier.observe(&squared, ordinal);
                    log_loss.observe(&logged, ordinal);
                    row.brier = Some(squared.view());
                    row.log_loss = Some(logged.view());
                    row.logarithm = logarithm;
                    Evaluated
                }
            };
        }
        check()?;
        self.counts = counts;
        self.brier = brier;
        self.log_loss = log_loss;
        self.last_ordinal = Some(ordinal);
        Ok(row)
    }

    pub fn finish(&self) -> ValidationProbabilityMetrics {
        ValidationProbabilityMetrics {
            version: VALIDATION_PROBABILITY_VERSION,
            event_defined: self.event_defined,
            counts: self.counts.clone(),
            brier: self.brier.finish(
                &self.counts,
                self.event_defined,
                ValidationProbabilityUnit::Dimensionless,
            ),
            log_loss: self.log_loss.finish(
                &self.counts,
                self.event_defined,
                ValidationProbabilityUnit::Nats,
            ),
        }
    }
}

#[cfg(test)]
#[path = "validation_probability_tests.rs"]
mod tests;
