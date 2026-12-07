//! Complete declared families; compact original paired evidence and exact Holm step-down.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    state_inputs::{conflict, encoded_size},
    state_numeric::{divide, number, store},
    validation_hypotheses::{
        ValidationFamilyResolution, ValidationHypothesis, ValidationHypothesisPlan,
        ValidationResolutionStatus, ratio_at_most_probability,
    },
    validation_interval::{
        ValidationIntervalCounts, ValidationIntervalStatus, ValidationIntervalSupport,
        ValidationPairedTestResult,
    },
    validation_rules::ValidationRules,
};
use rust_decimal::Decimal;
use serde::Serialize;
use std::collections::BTreeMap;

const VERSION: &str = "m4-validation-complete-holm-v1";
const SCRATCH: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationHolmRatio {
    numerator: usize,
    denominator: usize,
    display: String,
}
impl ValidationHolmRatio {
    fn new(numerator: usize) -> Result<Self> {
        let denominator = ValidationRules::baseline().bootstrap_replicates + 1;
        if numerator == 0 || numerator > denominator {
            return Err(conflict("validation_holm_ratio"));
        }
        Ok(Self {
            numerator,
            denominator,
            display: store(divide(
                Decimal::from(numerator),
                Decimal::from(denominator),
            )?),
        })
    }
    pub fn numerator(&self) -> usize {
        self.numerator
    }
    pub fn denominator(&self) -> usize {
        self.denominator
    }
    pub fn display(&self) -> &str {
        &self.display
    }
}
/// An unavailable input can only preserve failure, never grant an observed p value.
pub enum ValidationHolmEvidence<'a> {
    Paired(&'a ValidationPairedTestResult),
    Unavailable(&'a DomainError),
}
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationHolmEvidenceSummary {
    Paired {
        paired_test_hash: String,
        status: ValidationIntervalStatus,
        support: ValidationIntervalSupport,
        counts: ValidationIntervalCounts,
        first_error: Option<DomainError>,
    },
    Unavailable {
        error: DomainError,
    },
}
/// Compact immutable mathematical input; actual protocol registration/source binding is separate.
#[derive(Debug, Serialize)]
pub struct ValidationHolmObservation {
    version: &'static str,
    plan_hash: String,
    hypothesis_id: String,
    evidence: ValidationHolmEvidenceSummary,
    raw_p: Option<ValidationHolmRatio>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationHolmObservation {
    pub(crate) fn matches_plan(&self, normalized: &ValidationHypothesisPlan) -> Result<bool> {
        Ok(self.plan_hash == declared_hash(normalized)?)
    }
    pub(crate) fn evidence(&self) -> &ValidationHolmEvidenceSummary {
        &self.evidence
    }
    pub(crate) fn raw_p(&self) -> Option<&ValidationHolmRatio> {
        self.raw_p.as_ref()
    }
    pub fn hypothesis_id(&self) -> &str {
        &self.hypothesis_id
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.reference_visits
    }
}
fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "complete fixed family exceeds the shared registered budget",
    )
}
fn bytes(parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, p| {
        n.checked_add(*p)
            .filter(|n| *n <= ValidationRules::baseline().maximum_frozen_bytes)
            .ok_or_else(|| capacity("validation_holm_bytes"))
    })
}
struct Visits<'a, E> {
    used: usize,
    check: &'a (dyn Fn() -> std::result::Result<(), E> + Sync),
}
impl<E: From<DomainError>> Visits<'_, E> {
    fn tick(&mut self) -> std::result::Result<(), E> {
        (self.check)()?;
        self.used = self
            .used
            .checked_add(1)
            .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
            .ok_or_else(|| capacity("validation_holm_visits"))?;
        Ok(())
    }
}
fn visit_prefix(previous: usize, minimum: usize) -> Result<()> {
    if previous < minimum {
        return Err(conflict("validation_holm_visit_prefix"));
    }
    if previous > ValidationRules::baseline().maximum_visits {
        return Err(capacity("validation_holm_visits"));
    }
    Ok(())
}
fn declared_hash(normalized: &ValidationHypothesisPlan) -> Result<String> {
    content_hash(&(VERSION, "declared_plan", normalized))
}
fn plan<E: From<DomainError>>(
    input: &ValidationHypothesisPlan,
    reserved: usize,
    visits: &mut Visits<'_, E>,
) -> std::result::Result<(ValidationHypothesisPlan, String, usize), E> {
    visits.tick()?;
    let rules = ValidationRules::baseline();
    let encoded = encoded_size(input, rules.maximum_request_bytes)?;
    // Caller plan, normalized copy, hash tree and growing encoding plus bounded native entries.
    let held = bytes(&[reserved, encoded, encoded, encoded, encoded, SCRATCH])?;
    let normalized = input.normalized(&rules)?;
    for family in &normalized.families {
        visits.tick()?;
        for _ in &family.hypotheses {
            visits.tick()?;
        }
    }
    let hash = declared_hash(&normalized)?;
    visits.tick()?;
    Ok((normalized, hash, held))
}
pub fn prepare_validation_holm_observation<E: From<DomainError>>(
    declared: &ValidationHypothesisPlan,
    hypothesis_id: &str,
    evidence: ValidationHolmEvidence<'_>,
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationHolmObservation, E> {
    check()?;
    let (minimum, input_bytes) = match &evidence {
        ValidationHolmEvidence::Paired(p) => (p.reference_visits(), p.retained_bytes()),
        ValidationHolmEvidence::Unavailable(e) => (
            0,
            encoded_size(e, ValidationRules::baseline().maximum_frozen_bytes)?,
        ),
    };
    visit_prefix(previous_visits, minimum)?;
    let mut visits = Visits {
        used: previous_visits,
        check,
    };
    let (plan, plan_hash, held) = plan(
        declared,
        bytes(&[reserved, input_bytes, input_bytes, SCRATCH])?,
        &mut visits,
    )?;
    let hypothesis = plan
        .families
        .iter()
        .flat_map(|f| &f.hypotheses)
        .find(|h| h.hypothesis_id == hypothesis_id)
        .ok_or_else(|| conflict("validation_holm_hypothesis"))?;
    let (summary, raw_p) = match evidence {
        ValidationHolmEvidence::Paired(p) => {
            if p.loss() != hypothesis.loss
                || p.minimum_improvement() != hypothesis.minimum_improvement
                || p.interval().plan.confidence_level != plan.confidence_level
            {
                return Err(conflict("validation_holm_paired_contract").into());
            }
            if (p.status() == ValidationIntervalStatus::Computed) != p.raw_p().is_some() {
                return Err(conflict("validation_holm_paired_status").into());
            }
            let raw = p
                .raw_p()
                .map(|p| {
                    if p.denominator() != ValidationRules::baseline().bootstrap_replicates + 1 {
                        return Err(conflict("validation_holm_denominator"));
                    }
                    ValidationHolmRatio::new(p.numerator())
                })
                .transpose()?;
            (
                ValidationHolmEvidenceSummary::Paired {
                    paired_test_hash: p.content_hash().into(),
                    status: p.status(),
                    support: p.interval().support.clone(),
                    counts: p.interval().counts.clone(),
                    first_error: p.interval().point.first_error.clone(),
                },
                raw,
            )
        }
        ValidationHolmEvidence::Unavailable(error) => {
            if error.code.trim().is_empty()
                || error.field.trim().is_empty()
                || error.reason.trim().is_empty()
            {
                return Err(DomainError::invalid(
                    "validation_holm_unavailable",
                    "explicit original unavailability reason required",
                )
                .into());
            }
            (
                ValidationHolmEvidenceSummary::Unavailable {
                    error: error.clone(),
                },
                None,
            )
        }
    };
    let mut out = ValidationHolmObservation {
        version: VERSION,
        plan_hash,
        hypothesis_id: hypothesis_id.into(),
        evidence: summary,
        raw_p,
        content_hash: String::new(),
        retained: 0,
        reference_visits: 0,
    };
    let size = encoded_size(&out, ValidationRules::baseline().maximum_frozen_bytes)?;
    bytes(&[held, size, size, size])?;
    visits.tick()?;
    out.content_hash = content_hash(&(VERSION, "observation", &out))?;
    out.retained = bytes(&[size, SCRATCH])?;
    out.reference_visits = visits.used;
    check()?;
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationHolmConclusion {
    Rejected,
    NotRejected,
    NotComputable,
    InsufficientMonteCarloResolution,
}
#[derive(Debug, Serialize)]
pub struct ValidationHolmHypothesisResult {
    pub hypothesis: ValidationHypothesis,
    pub observation_hash: String,
    pub evidence: ValidationHolmEvidenceSummary,
    pub raw_p: Option<ValidationHolmRatio>,
    pub work_p: ValidationHolmRatio,
    pub adjusted_p: ValidationHolmRatio,
    pub rank: usize,
    pub multiplier: usize,
    pub reject_null: bool,
    pub conclusion: ValidationHolmConclusion,
}
#[derive(Debug, Serialize)]
pub struct ValidationHolmFamilyResult {
    pub family_id: String,
    pub alpha: String,
    pub family_size: usize,
    pub computed: usize,
    pub not_computable: usize,
    pub rejected: usize,
    pub resolution: ValidationFamilyResolution,
    pub hypotheses: Vec<ValidationHolmHypothesisResult>,
}
#[derive(Debug, Serialize)]
pub struct ValidationHolmResult {
    version: &'static str,
    p_value_policy: String,
    plan_hash: String,
    confidence_level: String,
    approximate: bool,
    families: Vec<ValidationHolmFamilyResult>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationHolmResult {
    pub(crate) fn matches_plan(&self, normalized: &ValidationHypothesisPlan) -> Result<bool> {
        Ok(self.plan_hash == declared_hash(normalized)?)
    }
    pub fn families(&self) -> &[ValidationHolmFamilyResult] {
        &self.families
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.reference_visits
    }
}

pub fn calculate_validation_holm<E: From<DomainError>>(
    declared: &ValidationHypothesisPlan,
    observations: &[ValidationHolmObservation],
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationHolmResult, E> {
    check()?;
    let rules = ValidationRules::baseline();
    if observations.len() > rules.maximum_hypotheses {
        return Err(capacity("validation_holm_hypotheses").into());
    }
    visit_prefix(
        previous_visits,
        observations
            .iter()
            .map(|v| v.reference_visits)
            .max()
            .unwrap_or(0),
    )?;
    let mut visits = Visits {
        used: previous_visits,
        check,
    };
    let observation_bytes = observations
        .iter()
        .try_fold(0usize, |n, v| bytes(&[n, v.retained_bytes()]))?;
    let (plan, plan_hash, held) = plan(
        declared,
        bytes(&[reserved, observation_bytes, observation_bytes, SCRATCH])?,
        &mut visits,
    )?;
    let total: usize = plan.families.iter().map(|f| f.hypotheses.len()).sum();
    if observations.len() != total {
        return Err(conflict("validation_holm_complete_family").into());
    }
    let mut by_id = BTreeMap::new();
    for observation in observations {
        visits.tick()?;
        if observation.plan_hash != plan_hash
            || by_id
                .insert(observation.hypothesis_id.as_str(), observation)
                .is_some()
        {
            return Err(conflict("validation_holm_observation_identity").into());
        }
    }
    // Existing declaration authority keeps the resolution limitation independent of observed p.
    let resolutions = plan.resolutions(&rules)?;
    let denominator = rules.bootstrap_replicates + 1;
    let mut families = Vec::with_capacity(plan.families.len());
    for (family, resolution) in plan.families.iter().zip(resolutions) {
        visits.tick()?;
        let mut ordered = Vec::with_capacity(family.hypotheses.len());
        for hypothesis in &family.hypotheses {
            visits.tick()?;
            let observation = *by_id
                .get(hypothesis.hypothesis_id.as_str())
                .ok_or_else(|| conflict("validation_holm_complete_family"))?;
            let work = observation
                .raw_p
                .as_ref()
                .map_or(denominator, |p| p.numerator);
            ordered.push((work, hypothesis, observation));
        }
        ordered.sort_unstable_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.hypothesis_id.cmp(&b.1.hypothesis_id))
        });
        let alpha = number(&family.alpha)?;
        let mut prefix = 0usize;
        let mut hypotheses = Vec::with_capacity(ordered.len());
        let mut computed = 0;
        let mut rejected = 0;
        for (index, (work, hypothesis, observation)) in ordered.into_iter().enumerate() {
            visits.tick()?;
            let multiplier = family.hypotheses.len() - index;
            let scaled = work
                .checked_mul(multiplier)
                .ok_or_else(|| capacity("validation_holm_integer"))?;
            prefix = prefix.max(scaled).min(denominator);
            let defined = observation.raw_p.is_some();
            computed += usize::from(defined);
            let permits = resolution.status() == ValidationResolutionStatus::PermitsRejection;
            let reject_null =
                defined && permits && ratio_at_most_probability(prefix, denominator, alpha)?;
            rejected += usize::from(reject_null);
            let conclusion = if !defined {
                ValidationHolmConclusion::NotComputable
            } else if !permits {
                ValidationHolmConclusion::InsufficientMonteCarloResolution
            } else if reject_null {
                ValidationHolmConclusion::Rejected
            } else {
                ValidationHolmConclusion::NotRejected
            };
            hypotheses.push(ValidationHolmHypothesisResult {
                hypothesis: hypothesis.clone(),
                observation_hash: observation.content_hash.clone(),
                evidence: observation.evidence.clone(),
                raw_p: observation.raw_p.clone(),
                work_p: ValidationHolmRatio::new(work)?,
                adjusted_p: ValidationHolmRatio::new(prefix)?,
                rank: index + 1,
                multiplier,
                reject_null,
                conclusion,
            });
        }
        families.push(ValidationHolmFamilyResult {
            family_id: family.family_id.clone(),
            alpha: family.alpha.clone(),
            family_size: family.hypotheses.len(),
            computed,
            not_computable: family.hypotheses.len() - computed,
            rejected,
            resolution,
            hypotheses,
        });
    }
    let mut out = ValidationHolmResult {
        version: VERSION,
        p_value_policy: rules.p_value_policy,
        plan_hash,
        confidence_level: plan.confidence_level,
        approximate: true,
        families,
        content_hash: String::new(),
        retained: 0,
        reference_visits: 0,
    };
    let encoded = encoded_size(&out, rules.maximum_frozen_bytes)?;
    bytes(&[held, encoded, encoded, encoded])?;
    visits.tick()?;
    out.content_hash = content_hash(&(VERSION, "complete_families", &out))?;
    out.retained = bytes(&[encoded, SCRATCH])?;
    out.reference_visits = visits.used;
    bytes(&[reserved, observation_bytes, out.retained])?;
    check()?;
    Ok(out)
}

#[cfg(test)]
#[path = "validation_holm_tests.rs"]
mod tests;
