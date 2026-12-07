use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationInferenceGap {
    OriginalPairedResultUnavailable,
    IncompleteResampling,
    PointUnavailable,
    InsufficientSamples,
    InsufficientGroups,
    IntervalUnavailable,
    PointDoesNotExceedMinimum,
    IntervalDoesNotExceedMinimum,
    HolmNotComputable,
    HolmNotRejected,
    InsufficientMonteCarloResolution,
}

#[derive(Debug, Serialize)]
pub struct ValidationInferenceHypothesis<'a> {
    pub family_id: &'a str,
    pub required: bool,
    pub original: &'a ValidationHolmHypothesisResult,
    pub interval: &'a ValidationInferenceObservation,
    pub gaps: Vec<ValidationInferenceGap>,
}

/// Mathematical conditions only. Complete actual source/target/model mapping and release remain6.18.
/// ```compile_fail
/// let _: dx::domain::validation_release_inference::ValidationReleaseInference<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(p: &mut dx::domain::validation_release_inference::ValidationReleaseInference<'_>) { p.hypotheses().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationReleaseInference<'a> {
    version: &'static str,
    declared: ValidationHypothesisPlan,
    conditions: ValidationReleaseConditions,
    original: &'a ValidationHolmResult,
    hypotheses: Vec<ValidationInferenceHypothesis<'a>>,
    required_conditions_met: bool,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl<'a> ValidationReleaseInference<'a> {
    pub fn declared(&self) -> &ValidationHypothesisPlan {
        &self.declared
    }
    pub fn conditions(&self) -> &ValidationReleaseConditions {
        &self.conditions
    }
    pub fn original(&self) -> &'a ValidationHolmResult {
        self.original
    }
    pub fn hypotheses(&self) -> &[ValidationInferenceHypothesis<'a>] {
        &self.hypotheses
    }
    pub fn required_conditions_met(&self) -> bool {
        self.required_conditions_met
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

fn gaps(
    observation: &ValidationInferenceObservation,
    holm: &ValidationHolmHypothesisResult,
    conditions: &ValidationReleaseConditions,
) -> Result<Vec<ValidationInferenceGap>> {
    use ValidationInferenceGap::*;
    let mut gaps = Vec::new();
    if let Some(interval) = observation.interval() {
        if interval.status == ValidationIntervalStatus::IncompleteResampling {
            gaps.push(IncompleteResampling);
        }
        if interval.support.eligible_samples < conditions.evaluation.minimum_samples {
            gaps.push(InsufficientSamples);
        }
        if interval.support.groups < conditions.evaluation.minimum_groups {
            gaps.push(InsufficientGroups);
        }
        let minimum = number(&observation.hypothesis.minimum_improvement)?;
        if interval.point.status == ValidationIntervalValueStatus::Finite {
            let point = number(
                interval
                    .point
                    .value
                    .as_deref()
                    .ok_or_else(|| conflict("validation_inference_point"))?,
            )?;
            if point <= minimum {
                gaps.push(PointDoesNotExceedMinimum);
            }
        } else {
            gaps.push(PointUnavailable);
        }
        if let Some(bounds) = &interval.bounds {
            if number(&bounds.lower)? <= minimum {
                gaps.push(IntervalDoesNotExceedMinimum);
            }
        } else {
            gaps.push(IntervalUnavailable);
        }
    } else {
        gaps.push(OriginalPairedResultUnavailable);
    }
    match holm.conclusion {
        ValidationHolmConclusion::Rejected => {}
        ValidationHolmConclusion::NotRejected => gaps.push(HolmNotRejected),
        ValidationHolmConclusion::NotComputable => gaps.push(HolmNotComputable),
        ValidationHolmConclusion::InsufficientMonteCarloResolution => {
            gaps.push(InsufficientMonteCarloResolution)
        }
    }
    Ok(gaps)
}

pub fn assess_validation_release_inference<'a, E: From<DomainError>>(
    declared: &ValidationHypothesisPlan,
    conditions: &ValidationReleaseConditions,
    original: &'a ValidationHolmResult,
    observations: &[&'a ValidationInferenceObservation],
    previous_visits: usize,
    reserved: usize,
    check: Check<'_, E>,
) -> std::result::Result<ValidationReleaseInference<'a>, E> {
    let mut visits = previous_visits;
    tick(&mut visits, check)?;
    let rules = ValidationRules::baseline();
    if observations.len() > rules.maximum_hypotheses {
        return Err(capacity("validation_release_inference_count").into());
    }
    if previous_visits < original.reference_visits()
        || observations
            .iter()
            .any(|o| previous_visits < o.reference_visits())
    {
        return Err(conflict("validation_release_inference_reset_visits").into());
    }
    let request_bytes = encoded_size(&(declared, conditions), rules.maximum_request_bytes)?;
    let mut held = space(&[
        reserved,
        original.retained_bytes(),
        request_bytes,
        request_bytes,
        request_bytes,
        request_bytes,
        SCRATCH,
    ])?;
    for o in observations {
        tick(&mut visits, check)?;
        held = space(&[held, o.retained_bytes()])?;
    }
    let plan = normalize(declared, &mut visits, check)?;
    let conditions = conditions.normalized(&rules)?;
    if !original.matches_plan(&plan)? {
        return Err(conflict("validation_release_inference_complete_plan").into());
    }
    let total: usize = plan.families.iter().map(|f| f.hypotheses.len()).sum();
    if observations.len() != total {
        return Err(conflict("validation_release_inference_complete_inventory").into());
    }
    let plan_hash = content_hash(&plan)?;
    let declared: BTreeMap<_, _> = plan
        .families
        .iter()
        .flat_map(|f| &f.hypotheses)
        .map(|h| (h.hypothesis_id.as_str(), h))
        .collect();
    for id in &conditions.required_hypothesis_ids {
        tick(&mut visits, check)?;
        // Primary B6 control coverage belongs to the protocol binding. Additional required
        // hypotheses keep their own supported losses and original paired contracts.
        if !declared.contains_key(id.as_str()) {
            return Err(conflict("validation_release_inference_required_hypothesis").into());
        }
    }
    let mut indexed = BTreeMap::new();
    for &o in observations {
        tick(&mut visits, check)?;
        if o.plan_hash != plan_hash
            || declared.get(o.hypothesis.hypothesis_id.as_str()).copied() != Some(&o.hypothesis)
            || indexed
                .insert(o.hypothesis.hypothesis_id.as_str(), o)
                .is_some()
        {
            return Err(conflict("validation_release_inference_observation_identity").into());
        }
    }
    let mut hypotheses = Vec::with_capacity(total);
    for family in original.families() {
        tick(&mut visits, check)?;
        for h in &family.hypotheses {
            tick(&mut visits, check)?;
            let observation = indexed
                .remove(h.hypothesis.hypothesis_id.as_str())
                .ok_or_else(|| conflict("validation_release_inference_missing_observation"))?;
            if observation.holm_observation_hash != h.observation_hash
                || observation.hypothesis != h.hypothesis
            {
                return Err(conflict("validation_release_inference_original_observation").into());
            }
            hypotheses.push(ValidationInferenceHypothesis {
                family_id: &family.family_id,
                required: conditions
                    .required_hypothesis_ids
                    .contains(&h.hypothesis.hypothesis_id),
                original: h,
                interval: observation,
                gaps: gaps(observation, h, &conditions)?,
            });
        }
    }
    if !indexed.is_empty() {
        return Err(conflict("validation_release_inference_extra_observation").into());
    }
    let required_conditions_met = hypotheses
        .iter()
        .filter(|h| h.required)
        .all(|h| h.gaps.is_empty());
    let mut result = ValidationReleaseInference {
        version: VERSION,
        declared: plan,
        conditions,
        original,
        hypotheses,
        required_conditions_met,
        content_hash: String::new(),
        retained: 0,
        visits: 0,
    };
    let n = bytes(&result)?;
    space(&[held, n, n, n, n, SCRATCH])?;
    tick(&mut visits, check)?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = space(&[held - reserved, bytes(&result)?, SCRATCH])?;
    result.visits = visits;
    space(&[reserved, result.retained])?;
    check()?;
    Ok(result)
}
