//! Exact quantity rules. Numeric facts and rule results are never physical source or release proof.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    research_lineage::capacity,
    state_inputs::{conflict, encoded_size},
    state_numeric::number,
    validation_hypotheses::ratio_at_most_probability,
    validation_release::{ValidationEventDefinition, ValidationReleaseConditions},
    validation_reliability::{
        VALIDATION_RELIABILITY_VERSION, ValidationReliabilityCounts, ValidationReliabilityMetrics,
        ValidationReliabilityStatus,
    },
    validation_rules::ValidationRules,
};
use rust_decimal::Decimal;
use serde::Serialize;

const VERSION: &str = "m4-validation-release-quantities-v1";
const SCRATCH: usize = 32 * 1024;
const Q12: u128 = 1_000_000_000_000;
type Check<'a, E> = &'a (dyn Fn() -> std::result::Result<(), E> + Sync);

/// Complete numeric facts for one fixed population and one original metric-eligible cohort.
/// The application must bind these to original rows, fixed representatives and complete groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationEvaluationQuantityFacts {
    pub population: usize,
    pub unknown_labels: usize,
    pub missing_predictions: usize,
    /// Includes eligible rows whose numeric statistic failed; never the successful subset.
    pub eligible_samples: usize,
    pub combined_groups: usize,
    pub largest_group_samples: Option<usize>,
    /// Both None only when the original event is not applicable, not when evidence is missing.
    pub positive_samples: Option<usize>,
    pub negative_samples: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationQuantityGateStatus {
    Met,
    NotMet,
    Undefined,
    NotApplicable,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationQuantityDimension {
    EligibleSamples,
    CombinedGroups,
    PositiveSamples,
    NegativeSamples,
    UnknownLabelRatio,
    MissingPredictionRatio,
    LargestGroupShare,
}
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationQuantityCheck {
    Minimum {
        dimension: ValidationQuantityDimension,
        actual: Option<usize>,
        minimum: usize,
        status: ValidationQuantityGateStatus,
    },
    MaximumRatio {
        dimension: ValidationQuantityDimension,
        numerator: usize,
        denominator: usize,
        maximum: String,
        status: ValidationQuantityGateStatus,
    },
}
impl ValidationQuantityCheck {
    pub fn status(&self) -> ValidationQuantityGateStatus {
        match self {
            Self::Minimum { status, .. } | Self::MaximumRatio { status, .. } => *status,
        }
    }
}
#[derive(Debug, Serialize)]
pub struct ValidationEvaluationQuantityAssessment {
    version: &'static str,
    original: ValidationEvaluationQuantityFacts,
    event_defined: bool,
    checks: Vec<ValidationQuantityCheck>,
    conditions_met: bool,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl ValidationEvaluationQuantityAssessment {
    pub fn original(&self) -> &ValidationEvaluationQuantityFacts {
        &self.original
    }
    pub fn checks(&self) -> &[ValidationQuantityCheck] {
        &self.checks
    }
    /// Quantity conditions only; other release gates and actual provenance remain mandatory.
    pub fn conditions_met(&self) -> bool {
        self.conditions_met
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}

fn space(parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, part| {
        n.checked_add(*part)
            .filter(|n| *n <= ValidationRules::baseline().maximum_frozen_bytes)
            .ok_or_else(|| capacity("validation_quantity_bytes"))
    })
}
fn tick<E: From<DomainError>>(
    visits: &mut usize,
    check: Check<'_, E>,
) -> std::result::Result<(), E> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_quantity_visits"))?;
    Ok(())
}
fn preflight<E: From<DomainError>>(
    input: &impl Serialize,
    conditions: &ValidationReleaseConditions,
    rules: &ValidationRules,
    visits: &mut usize,
    reserved: usize,
    check: Check<'_, E>,
) -> std::result::Result<usize, E> {
    tick(visits, check)?;
    rules.validate()?;
    let n = encoded_size(&(input, conditions), rules.maximum_frozen_bytes)?;
    let held = space(&[reserved, n, n, n, n, n, n, n, n, 4 * SCRATCH])?;
    conditions.validate(rules)?;
    Ok(held)
}
fn event_defined(conditions: &ValidationReleaseConditions) -> bool {
    !matches!(
        conditions.event,
        ValidationEventDefinition::NotApplicable {}
    )
}
fn validate_facts(
    f: &ValidationEvaluationQuantityFacts,
    event: bool,
    rules: &ValidationRules,
) -> Result<()> {
    let n = f.eligible_samples;
    let g = f.combined_groups;
    if f.population > rules.maximum_total_samples
        || f.unknown_labels > f.population
        || f.missing_predictions > f.population
        || n > f.population - f.unknown_labels
        || n > f.population - f.missing_predictions
        || g > n
        || (g == 0) != (n == 0)
    {
        return Err(conflict("validation_quantity_counts"));
    }
    match (n, f.largest_group_samples) {
        (0, None) => {}
        (1.., Some(largest))
            if largest > 0
                && largest <= n - g + 1
                && largest.checked_mul(g).is_some_and(|cover| cover >= n) => {}
        _ => return Err(conflict("validation_quantity_group_counts")),
    }
    match (event, f.positive_samples, f.negative_samples) {
        (false, None, None) => {}
        (true, Some(p), Some(q)) if p.checked_add(q) == Some(n) => {}
        _ => return Err(conflict("validation_quantity_event_counts")),
    }
    Ok(())
}
fn maximum(value: &str) -> Result<Decimal> {
    let value = number(value)?;
    if value < Decimal::ZERO || value > Decimal::ONE {
        return Err(conflict("validation_quantity_maximum"));
    }
    Ok(value)
}
fn count_ratio(n: usize, d: usize, limit: Decimal) -> Result<ValidationQuantityGateStatus> {
    use ValidationQuantityGateStatus::*;
    if n > d || d > ValidationRules::baseline().maximum_total_samples {
        return Err(conflict("validation_quantity_ratio"));
    }
    if d == 0 {
        return Ok(Undefined);
    }
    let met = if limit == Decimal::ZERO {
        n == 0
    } else if limit == Decimal::ONE {
        true
    } else {
        ratio_at_most_probability(n, d, limit)?
    };
    Ok(if met { Met } else { NotMet })
}

/// No page selection or population reconstruction occurs here. `reserved` covers other live values.
pub fn assess_validation_evaluation_quantities<E: From<DomainError>>(
    facts: &ValidationEvaluationQuantityFacts,
    conditions: &ValidationReleaseConditions,
    rules: &ValidationRules,
    previous_visits: usize,
    reserved: usize,
    check: Check<'_, E>,
) -> std::result::Result<ValidationEvaluationQuantityAssessment, E> {
    let mut visits = previous_visits;
    let held = preflight(facts, conditions, rules, &mut visits, reserved, check)?;
    let event = event_defined(conditions);
    validate_facts(facts, event, rules)?;
    use ValidationQuantityDimension::*;
    use ValidationQuantityGateStatus::*;
    let thresholds = &conditions.evaluation;
    let mut checks = Vec::with_capacity(7);
    for (dimension, actual, minimum) in [
        (
            EligibleSamples,
            Some(facts.eligible_samples),
            thresholds.minimum_samples,
        ),
        (
            CombinedGroups,
            Some(facts.combined_groups),
            thresholds.minimum_groups,
        ),
        (
            PositiveSamples,
            facts.positive_samples,
            thresholds.minimum_positive_samples,
        ),
        (
            NegativeSamples,
            facts.negative_samples,
            thresholds.minimum_negative_samples,
        ),
    ] {
        tick(&mut visits, check)?;
        checks.push(ValidationQuantityCheck::Minimum {
            dimension,
            actual,
            minimum,
            status: actual.map_or(NotApplicable, |n| if n >= minimum { Met } else { NotMet }),
        });
    }
    for (dimension, numerator, denominator, threshold) in [
        (
            UnknownLabelRatio,
            facts.unknown_labels,
            facts.population,
            &conditions.maximum_unknown_label_ratio,
        ),
        (
            MissingPredictionRatio,
            facts.missing_predictions,
            facts.population,
            &conditions.maximum_missing_prediction_ratio,
        ),
        (
            LargestGroupShare,
            facts.largest_group_samples.unwrap_or(0),
            facts.eligible_samples,
            &conditions.maximum_single_group_share,
        ),
    ] {
        tick(&mut visits, check)?;
        checks.push(ValidationQuantityCheck::MaximumRatio {
            dimension,
            numerator,
            denominator,
            maximum: threshold.clone(),
            status: count_ratio(numerator, denominator, maximum(threshold)?)?,
        });
    }
    let mut result = ValidationEvaluationQuantityAssessment {
        version: VERSION,
        original: *facts,
        event_defined: event,
        conditions_met: checks
            .iter()
            .all(|c| matches!(c.status(), Met | NotApplicable)),
        checks,
        content_hash: String::new(),
        retained: 0,
        visits: 0,
    };
    let n = encoded_size(&result, rules.maximum_frozen_bytes)?;
    space(&[held, n, n, n, SCRATCH])?;
    tick(&mut visits, check)?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = space(&[n, SCRATCH])?;
    space(&[reserved, result.retained])?;
    result.visits = visits;
    check()?;
    Ok(result)
}

/// Preserves original reliability status/counts/bins; the display ECE never decides this gate.
#[derive(Debug, Serialize)]
pub struct ValidationEceGate<'a> {
    version: &'static str,
    original: &'a ValidationReliabilityMetrics,
    maximum: String,
    /// Original Q12 absolute-deviation units and N*10^12, encoded as exact integer strings.
    numerator: String,
    denominator: String,
    status: ValidationQuantityGateStatus,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl ValidationEceGate<'_> {
    pub fn maximum(&self) -> &str {
        &self.maximum
    }
    pub fn original(&self) -> &ValidationReliabilityMetrics {
        self.original
    }
    pub fn status(&self) -> ValidationQuantityGateStatus {
        self.status
    }
    pub fn exact_ratio(&self) -> (&str, &str) {
        (&self.numerator, &self.denominator)
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}
fn q12_units(raw: &str, samples: usize) -> Result<u128> {
    let sum = number(raw)?.normalize();
    if sum < Decimal::ZERO || sum > Decimal::from(samples) || sum.scale() > 12 {
        return Err(conflict("validation_quantity_ece_sum"));
    }
    (sum.mantissa() as u128)
        .checked_mul(10u128.pow(12 - sum.scale()))
        .ok_or_else(|| conflict("validation_quantity_ece_sum"))
}
fn ece_ratio(units: u128, samples: usize, limit: Decimal) -> Result<ValidationQuantityGateStatus> {
    use ValidationQuantityGateStatus::*;
    if samples > ValidationRules::baseline().maximum_total_samples || units > samples as u128 * Q12
    {
        return Err(conflict("validation_quantity_ece_ratio"));
    }
    if samples == 0 {
        return Ok(Undefined);
    }
    // Cancel the shared Q12 scale before multiplying. Both sides are <=262144*10^28.
    let coefficient = limit.mantissa() as u128;
    let scale = limit.scale();
    let (left, right) = if scale >= 12 {
        (
            units.checked_mul(10u128.pow(scale - 12)),
            coefficient.checked_mul(samples as u128),
        )
    } else {
        (
            Some(units),
            coefficient
                .checked_mul(samples as u128)
                .and_then(|n| n.checked_mul(10u128.pow(12 - scale))),
        )
    };
    let left = left.ok_or_else(|| conflict("validation_quantity_ece_arithmetic"))?;
    let right = right.ok_or_else(|| conflict("validation_quantity_ece_arithmetic"))?;
    Ok(if left <= right { Met } else { NotMet })
}

fn reliability_units<E: From<DomainError>>(
    original: &ValidationReliabilityMetrics,
    event: bool,
    rules: &ValidationRules,
    visits: &mut usize,
    check: Check<'_, E>,
) -> std::result::Result<u128, E> {
    use ValidationReliabilityStatus::*;
    let c = &original.counts;
    let n = c.eligible_samples;
    if original.version != VALIDATION_RELIABILITY_VERSION
        || original.event_defined != event
        || c.registered > rules.maximum_total_samples
        || [
            c.not_applicable,
            c.known_events,
            c.unknown_events,
            c.excluded_known_events,
            c.probabilities,
            c.missing_probabilities,
            c.eligible_events,
            n,
            c.eligible_missing_probabilities,
        ]
        .into_iter()
        .any(|v| v > c.registered)
    {
        return Err(conflict("validation_quantity_reliability").into());
    }
    if event {
        if c.not_applicable != 0
            || c.known_events + c.unknown_events != c.registered
            || c.excluded_known_events + c.eligible_events != c.known_events
            || c.probabilities + c.missing_probabilities != c.registered
            || n + c.eligible_missing_probabilities != c.eligible_events
        {
            return Err(conflict("validation_quantity_reliability_counts").into());
        }
    } else if *c
        != (ValidationReliabilityCounts {
            registered: c.registered,
            not_applicable: c.registered,
            ..Default::default()
        })
    {
        return Err(conflict("validation_quantity_reliability_counts").into());
    }
    let expected = if !event {
        NotApplicable
    } else if c.registered == 0 {
        NoSamples
    } else if n > 0 {
        Scored
    } else if c.probabilities == 0 {
        NoProbabilities
    } else if c.known_events == 0 {
        NoKnownEvents
    } else {
        NoJointEligibleSamples
    };
    if original.status != expected || original.ece.is_some() != (n > 0) {
        return Err(conflict("validation_quantity_reliability_status").into());
    }
    let (mut probabilities, mut eligible, mut unknown, mut excluded, mut deviation) =
        (0, 0, 0, 0, 0u128);
    for bin in &original.bins {
        tick(visits, check)?;
        if [
            bin.probabilities,
            bin.eligible_samples,
            bin.positive,
            bin.unknown_events,
            bin.excluded_known_events,
        ]
        .into_iter()
        .any(|v| v > c.registered)
            || bin.positive > bin.eligible_samples
            || bin.eligible_samples + bin.unknown_events + bin.excluded_known_events
                != bin.probabilities
        {
            return Err(conflict("validation_quantity_reliability_bins").into());
        }
        probabilities += bin.probabilities;
        eligible += bin.eligible_samples;
        unknown += bin.unknown_events;
        excluded += bin.excluded_known_events;
        let sum = q12_units(&bin.eligible_probability_sum, bin.eligible_samples)?;
        deviation += sum.abs_diff(bin.positive as u128 * Q12);
    }
    let units = q12_units(&original.absolute_deviation_sum, n)?;
    if probabilities != c.probabilities
        || eligible != n
        || unknown > c.unknown_events
        || excluded > c.excluded_known_events
        || units != deviation
    {
        return Err(conflict("validation_quantity_reliability_totals").into());
    }
    Ok(units)
}

/// Numeric assessment only; actual Test, mapping, source and population binding remain mandatory.
pub fn assess_validation_ece_gate<'a, E: From<DomainError>>(
    original: &'a ValidationReliabilityMetrics,
    conditions: &ValidationReleaseConditions,
    rules: &ValidationRules,
    previous_visits: usize,
    reserved: usize,
    check: Check<'_, E>,
) -> std::result::Result<ValidationEceGate<'a>, E> {
    let mut visits = previous_visits;
    let held = preflight(original, conditions, rules, &mut visits, reserved, check)?;
    let event = event_defined(conditions);
    let n = original.counts.eligible_samples;
    let units = reliability_units(original, event, rules, &mut visits, check)?;
    tick(&mut visits, check)?;
    let status = if event {
        ece_ratio(units, n, maximum(&conditions.maximum_calibration_error)?)?
    } else {
        ValidationQuantityGateStatus::NotApplicable
    };
    let mut result = ValidationEceGate {
        version: VERSION,
        original,
        maximum: conditions.maximum_calibration_error.clone(),
        numerator: units.to_string(),
        denominator: (n as u128 * Q12).to_string(),
        status,
        content_hash: String::new(),
        retained: 0,
        visits: 0,
    };
    let bytes = encoded_size(&result, rules.maximum_frozen_bytes)?;
    space(&[held, bytes, bytes, bytes, SCRATCH])?;
    tick(&mut visits, check)?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = space(&[
        encoded_size(original, rules.maximum_frozen_bytes)?,
        bytes,
        SCRATCH,
    ])?;
    space(&[reserved, result.retained])?;
    result.visits = visits;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_release_quantities_tests.rs"]
mod tests;
