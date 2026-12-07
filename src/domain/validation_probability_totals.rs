use super::{CalculatedLoss, ValidationProbabilityCounts, numeric};
use crate::domain::{
    error::DomainError,
    state_numeric::{divide, store, sum},
};
use rust_decimal::Decimal;
use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationProbabilityStatus {
    Scored,
    PositiveInfinity,
    NumericalFailure,
    NotApplicable,
    NoSamples,
    NoProbabilities,
    NoKnownEvents,
    NoJointEligibleSamples,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationProbabilityUnit {
    Dimensionless,
    Nats,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationProbabilityFailure {
    pub ordinal: Option<usize>,
    pub error: DomainError,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationProbabilityMetric {
    pub status: ValidationProbabilityStatus,
    pub unit: ValidationProbabilityUnit,
    pub eligible_samples: usize,
    pub finite_samples: usize,
    pub infinite_samples: usize,
    pub failed_samples: usize,
    pub sum: Option<String>,
    pub mean: Option<String>,
    pub first_infinite_ordinal: Option<usize>,
    pub first_row_failure: Option<ValidationProbabilityFailure>,
    pub aggregate_failure: Option<ValidationProbabilityFailure>,
}

#[derive(Clone, Default)]
pub(super) struct MetricAccumulator {
    finite: usize,
    infinite: usize,
    failed: usize,
    sum: Decimal,
    first_infinite: Option<usize>,
    first_failure: Option<ValidationProbabilityFailure>,
    aggregate_failure: Option<ValidationProbabilityFailure>,
}
impl MetricAccumulator {
    pub fn observe(&mut self, value: &CalculatedLoss, ordinal: usize) {
        match value {
            CalculatedLoss::Finite(value) => {
                self.finite += 1;
                if self.aggregate_failure.is_none() {
                    match numeric(sum([self.sum, *value])) {
                        Ok(total) => self.sum = total,
                        Err(error) => {
                            self.aggregate_failure = Some(ValidationProbabilityFailure {
                                ordinal: Some(ordinal),
                                error,
                            })
                        }
                    }
                }
            }
            CalculatedLoss::Infinite => {
                self.infinite += 1;
                self.first_infinite.get_or_insert(ordinal);
            }
            CalculatedLoss::Failed(error) => {
                self.failed += 1;
                self.first_failure
                    .get_or_insert_with(|| ValidationProbabilityFailure {
                        ordinal: Some(ordinal),
                        error: error.clone(),
                    });
            }
        }
    }

    pub fn finish(
        &self,
        counts: &ValidationProbabilityCounts,
        applicable: bool,
        unit: ValidationProbabilityUnit,
    ) -> ValidationProbabilityMetric {
        use ValidationProbabilityStatus::*;
        let eligible = counts.eligible_samples;
        let mut output = ValidationProbabilityMetric {
            status: if !applicable {
                NotApplicable
            } else if counts.registered_samples == 0 {
                NoSamples
            } else if eligible == 0 {
                if counts.probabilities == 0 {
                    NoProbabilities
                } else if counts.known_events == 0 {
                    NoKnownEvents
                } else {
                    NoJointEligibleSamples
                }
            } else if self.failed > 0 || self.aggregate_failure.is_some() {
                NumericalFailure
            } else if self.infinite > 0 {
                PositiveInfinity
            } else {
                Scored
            },
            unit,
            eligible_samples: eligible,
            finite_samples: self.finite,
            infinite_samples: self.infinite,
            failed_samples: self.failed,
            sum: None,
            mean: None,
            first_infinite_ordinal: self.first_infinite,
            first_row_failure: self.first_failure.clone(),
            aggregate_failure: self.aggregate_failure.clone(),
        };
        if output.status == Scored {
            match numeric(divide(self.sum, Decimal::from(eligible))) {
                Ok(mean) => {
                    output.sum = Some(self.sum.normalize().to_string());
                    output.mean = Some(store(mean));
                }
                Err(error) => {
                    output.status = NumericalFailure;
                    output.aggregate_failure = Some(ValidationProbabilityFailure {
                        ordinal: None,
                        error,
                    });
                }
            }
        }
        output
    }
}
