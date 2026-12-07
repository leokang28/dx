//! Immutable outcome artifacts are independent of the contemporaneous state pipeline.
use super::{
    error::Result,
    outcome_context::OutcomeContextFrame,
    outcome_labels::{OutcomeLabels, derive_labels},
    outcome_measure::{OutcomeMeasure, OutcomeStatus},
    outcome_observations::{OutcomeObservationFrame, calculate_observations},
    outcome_plan::{OutcomePlan, conflict},
    outcome_returns::{OutcomePathMeasures, OutcomeReturns, calculate_returns},
    outcome_rules::OutcomeRules,
    outcome_version::{OutcomeData, OutcomeVersion},
    policy::content_hash,
    state_inputs::bounded_encoding,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeResult {
    pub rule_version: String,
    pub rule_hash: String,
    pub input_hash: String,
    pub plan: OutcomePlan,
    pub evaluation_as_of: DateTime<Utc>,
    pub version: OutcomeVersion,
    pub returns: OutcomeReturns,
    pub observations: Vec<OutcomeObservationFrame>,
    pub contexts: Vec<OutcomeContextFrame>,
    pub labels: OutcomeLabels,
    pub limitations: Vec<String>,
    pub content_hash: String,
}
fn correction_floor(metric: &mut OutcomeMeasure, known: DateTime<Utc>) {
    if metric.status == OutcomeStatus::Observed {
        metric.required_evidence_available_at = metric
            .required_evidence_available_at
            .map(|at| at.max(known));
        metric.outcome_available_at = metric.outcome_available_at.map(|at| at.max(known));
        metric
            .time_limitations
            .push("corrected_version_knowledge_boundary".into());
        metric.time_limitations.sort();
        metric.time_limitations.dedup();
    }
}
fn path_floor(path: &mut OutcomePathMeasures, known: DateTime<Utc>) {
    for metric in [
        &mut path.endpoint_return,
        &mut path.close_mfe,
        &mut path.close_mae,
        &mut path.close_max_drawdown,
    ] {
        correction_floor(metric, known);
    }
}
impl OutcomeResult {
    pub fn fingerprint(&self) -> Result<String> {
        content_hash(&(
            &self.rule_version,
            &self.rule_hash,
            &self.input_hash,
            &self.plan,
            self.evaluation_as_of,
            &self.version,
            &self.returns,
            &self.observations,
            &self.contexts,
            &self.labels,
            &self.limitations,
        ))
    }
    /// Used before immutable publication. Source data and the expected version
    /// come from the frozen intent, not from this result's own declarations.
    pub fn validate_for(
        &self,
        data: &OutcomeData,
        version: &OutcomeVersion,
        rules: &OutcomeRules,
    ) -> Result<()> {
        self.validate_for_cancellable(data, version, rules, &mut || Ok(()))
    }
    pub fn validate_for_cancellable(
        &self,
        data: &OutcomeData,
        version: &OutcomeVersion,
        rules: &OutcomeRules,
        check: &mut impl FnMut() -> Result<()>,
    ) -> Result<()> {
        check()?;
        bounded_encoding(self, rules.maximum_output_bytes)?;
        if self.content_hash != self.fingerprint()?
            || self.content_hash != calculate_outcomes(data, version, rules, check)?.content_hash
        {
            return Err(conflict("outcome_result"));
        }
        Ok(())
    }
    pub fn check_visible(&self, as_of: DateTime<Utc>) -> Result<()> {
        validate_timestamp(as_of, "outcome_read_as_of")?;
        if self.content_hash != self.fingerprint()? {
            return Err(conflict("outcome_result_hash"));
        }
        if self.version.visible_from > as_of {
            return Err(super::error::DomainError::new(
                "version_not_visible",
                "outcome_run",
                "explicit outcome version was not visible at the requested clock",
            ));
        }
        Ok(())
    }
}
pub fn calculate_outcomes(
    data: &OutcomeData,
    version: &OutcomeVersion,
    rules: &OutcomeRules,
    check: &mut impl FnMut() -> Result<()>,
) -> Result<OutcomeResult> {
    check()?;
    data.validate(rules)?;
    version.validate(data, rules)?;
    let mut returns = calculate_returns(&data.input, rules, check)?;
    let mut observations = calculate_observations(&data.input, rules, check)?;
    let contexts = data.contexts.frames(&data.input, rules)?;
    if let Some(known) = version.knowledge_floor() {
        for window in &mut returns.windows {
            path_floor(&mut window.total_return, known);
            path_floor(&mut window.analysis_price, known);
            correction_floor(&mut window.benchmark_return, known);
            correction_floor(&mut window.excess_return, known);
        }
        for frame in &mut returns.frames {
            correction_floor(&mut frame.total_return_factor, known);
            correction_floor(&mut frame.analysis_price_factor, known);
        }
        for frame in &mut observations {
            for metric in [
                &mut frame.activity_rate,
                &mut frame.mean_residual,
                &mut frame.liquidity_amount_cny,
                &mut frame.activity_hhi,
                &mut frame.core_amount_share,
                &mut frame.core_concentration_change,
            ] {
                correction_floor(metric, known);
            }
        }
    }
    let labels = derive_labels(&returns, rules)?;
    let limitations = vec![
        "exploratory_not_research_eligible".into(),
        "analysis_price_not_total_return".into(),
        "registered_parameters_unvalidated".into(),
        "candidate_anchor_not_executable".into(),
    ];
    let mut result = OutcomeResult {
        rule_version: rules.version.clone(),
        rule_hash: rules.content_hash()?,
        input_hash: data.fingerprint(rules)?,
        plan: data.input.plan.clone(),
        evaluation_as_of: data.input.evaluation_as_of,
        version: version.clone(),
        returns,
        observations,
        contexts,
        labels,
        limitations,
        content_hash: String::new(),
    };
    bounded_encoding(&result, rules.maximum_output_bytes)?;
    result.content_hash = result.fingerprint()?;
    check()?;
    Ok(result)
}
