//! Fixed event-risk reliability, using the same frozen Q12 probability as the scoring metrics.
use super::{
    error::{DomainError, Result},
    state_numeric::{divide, number},
    validation_rules::ValidationRules,
};
use rust_decimal::Decimal;
use serde::Serialize;

const UNIT: u64 = 1_000_000_000_000;
pub const VALIDATION_RELIABILITY_VERSION: &str = "m4-validation-reliability-ten-bins-v1";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ValidationReliabilityCounts {
    pub registered: usize,
    pub not_applicable: usize,
    pub known_events: usize,
    pub unknown_events: usize,
    pub excluded_known_events: usize,
    pub probabilities: usize,
    pub missing_probabilities: usize,
    pub eligible_events: usize,
    pub eligible_samples: usize,
    pub eligible_missing_probabilities: usize,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationReliabilityBin {
    pub lower: String,
    pub upper: String,
    pub upper_inclusive: bool,
    pub probabilities: usize,
    pub unknown_events: usize,
    pub excluded_known_events: usize,
    pub eligible_samples: usize,
    pub positive: usize,
    /// Exact sum over eligible events with probability; never a sum of rounded bin means.
    pub eligible_probability_sum: String,
    pub mean_probability: Option<String>,
    pub event_rate: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationReliabilityStatus {
    Scored,
    NotApplicable,
    NoSamples,
    NoProbabilities,
    NoKnownEvents,
    NoJointEligibleSamples,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationReliabilityMetrics {
    pub version: &'static str,
    pub event_defined: bool,
    pub status: ValidationReliabilityStatus,
    pub counts: ValidationReliabilityCounts,
    pub bins: [ValidationReliabilityBin; 10],
    /// Exact sum of absolute bin deviations in probability units, before division by N.
    pub absolute_deviation_sum: String,
    pub ece: Option<String>,
}

#[derive(Clone, Copy, Default)]
struct Bin {
    probabilities: usize,
    unknown: usize,
    excluded: usize,
    eligible: usize,
    positive: usize,
    sum_units: u64,
}

/// Numeric state only. Declared eligibility is not authority to claim actual Test provenance.
#[derive(Clone)]
pub struct ValidationReliabilityAccumulator {
    event_defined: bool,
    maximum_samples: usize,
    last_ordinal: Option<usize>,
    counts: ValidationReliabilityCounts,
    bins: [Bin; 10],
}
impl ValidationReliabilityAccumulator {
    pub fn new(event_defined: bool, rules: &ValidationRules) -> Result<Self> {
        rules.validate()?;
        Ok(Self {
            event_defined,
            maximum_samples: rules.maximum_total_samples,
            last_ordinal: None,
            counts: ValidationReliabilityCounts::default(),
            bins: [Bin::default(); 10],
        })
    }

    pub fn observe<E: From<DomainError>>(
        &mut self,
        ordinal: usize,
        probability: Option<&str>,
        positive: Option<bool>,
        event_eligible: bool,
        check: &dyn Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        check()?;
        if ordinal >= self.maximum_samples || self.counts.registered >= self.maximum_samples {
            return Err(DomainError::new(
                "capacity_exceeded",
                "validation_reliability_samples",
                "numeric sample limit exceeded",
            )
            .into());
        }
        if self.last_ordinal.is_some_and(|last| ordinal <= last) {
            return Err(DomainError::new(
                "context_conflict",
                "validation_reliability_order",
                "original ordinals must increase",
            )
            .into());
        }
        let units = probability.map(probability_units).transpose()?;
        if (!self.event_defined && (units.is_some() || positive.is_some() || event_eligible))
            || (event_eligible && positive.is_none())
        {
            return Err(DomainError::new(
                "context_conflict",
                "validation_reliability_event",
                "defined known event required for eligibility",
            )
            .into());
        }
        let mut staged = self.clone();
        let counts = &mut staged.counts;
        counts.registered += 1;
        if !self.event_defined {
            counts.not_applicable += 1;
        } else {
            counts.known_events += usize::from(positive.is_some());
            counts.unknown_events += usize::from(positive.is_none());
            counts.excluded_known_events += usize::from(positive.is_some() && !event_eligible);
            counts.eligible_events += usize::from(event_eligible);
            if let Some(units) = units {
                counts.probabilities += 1;
                let bin = &mut staged.bins[(units / (UNIT / 10)).min(9) as usize];
                bin.probabilities += 1;
                bin.unknown += usize::from(positive.is_none());
                bin.excluded += usize::from(positive.is_some() && !event_eligible);
                if event_eligible {
                    counts.eligible_samples += 1;
                    bin.eligible += 1;
                    bin.positive += usize::from(positive == Some(true));
                    // At most 262144 * 10^12 units, safely within u64; rules are immutable.
                    bin.sum_units += units;
                }
            } else {
                counts.missing_probabilities += 1;
                counts.eligible_missing_probabilities += usize::from(event_eligible);
            }
        }
        staged.last_ordinal = Some(ordinal);
        check()?;
        *self = staged;
        Ok(())
    }

    pub fn finish(&self) -> Result<ValidationReliabilityMetrics> {
        use ValidationReliabilityStatus::*;
        let counts = &self.counts;
        let status = if !self.event_defined {
            NotApplicable
        } else if counts.registered == 0 {
            NoSamples
        } else if counts.eligible_samples > 0 {
            Scored
        } else if counts.probabilities == 0 {
            NoProbabilities
        } else if counts.known_events == 0 {
            NoKnownEvents
        } else {
            NoJointEligibleSamples
        };
        let mut deviation_units = 0;
        let mut bins = Vec::with_capacity(10);
        for (index, bin) in self.bins.iter().enumerate() {
            deviation_units += bin.sum_units.abs_diff(bin.positive as u64 * UNIT);
            bins.push(ValidationReliabilityBin {
                lower: exact(index as u64 * (UNIT / 10)),
                upper: exact((index + 1) as u64 * (UNIT / 10)),
                upper_inclusive: index == 9,
                probabilities: bin.probabilities,
                unknown_events: bin.unknown,
                excluded_known_events: bin.excluded,
                eligible_samples: bin.eligible,
                positive: bin.positive,
                eligible_probability_sum: exact(bin.sum_units),
                mean_probability: ratio(bin.sum_units, bin.eligible as u64 * UNIT)?,
                event_rate: ratio(bin.positive as u64, bin.eligible as u64)?,
            });
        }
        Ok(ValidationReliabilityMetrics {
            version: VALIDATION_RELIABILITY_VERSION,
            event_defined: self.event_defined,
            status,
            counts: counts.clone(),
            bins: bins.try_into().expect("fixed ten bins"),
            absolute_deviation_sum: exact(deviation_units),
            ece: ratio(deviation_units, counts.eligible_samples as u64 * UNIT)?,
        })
    }
}

pub(super) fn probability_units(text: &str) -> Result<u64> {
    let value = number(text)?.normalize();
    if value < Decimal::ZERO || value > Decimal::ONE || value.scale() > 12 {
        return Err(DomainError::invalid(
            "validation_reliability_probability",
            "frozen Q12 probability in[0,1] required",
        ));
    }
    Ok(value.mantissa() as u64 * 10u64.pow(12 - value.scale()))
}
fn exact(units: u64) -> String {
    Decimal::from_i128_with_scale(i128::from(units), 12)
        .normalize()
        .to_string()
}
fn ratio(numerator: u64, denominator: u64) -> Result<Option<String>> {
    if denominator == 0 {
        return Ok(None);
    }
    Ok(Some(
        divide(Decimal::from(numerator), Decimal::from(denominator))?
            .normalize()
            .to_string(),
    ))
}

#[cfg(test)]
#[path = "validation_reliability_tests.rs"]
mod tests;
