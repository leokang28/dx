//! Source-qualified state features remain distinct from a qualified state label or prediction.
use super::research_state_members::ResearchStateMemberInputs;
use crate::domain::{
    error::Result,
    policy::content_hash,
    research_capabilities::ResearchCapabilityEvidence,
    research_rules::ResearchRules,
    research_state_calculation::{STATE_CALCULATION_POLICY, verify_recorded_state},
    research_state_qualification::{
        StateQualificationInput, informative_metric, qualify_original_state_run,
    },
    state_features::{MetricStatus, check_cancelled},
    state_inputs::{bounded_encoding, conflict},
    state_tracking::StateStatus,
    time::TimeEvidence,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub use crate::domain::research_state_qualification::{
    ResearchStateRunEvidence, STATE_QUALIFICATION_POLICY,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStateReceipt {
    pub report_id: Uuid,
    pub report_hash: String,
    pub manifest_id: Uuid,
    pub manifest_hash: String,
    pub receipt_hash: String,
    /// All explicitly selected units in the original report, including news.
    pub latest_received_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStateCounts {
    pub selected_runs: usize,
    pub frozen_member_records: usize,
    pub runs_with_qualified_fixed_metrics: usize,
    pub qualified_metric_cells: usize,
    pub unknown_metric_cells: usize,
    pub waiting_metric_cells: usize,
    pub not_applicable_metric_cells: usize,
    pub unqualified_observed_metric_cells: usize,
    pub qualified_state_labels: usize,
    pub original_insufficient_states: usize,
    pub original_provisional_states: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStateEvidence {
    pub source_day_hash: String,
    pub state_input_hash: String,
    pub selected_runs: Vec<Uuid>,
    pub receipts: Vec<ResearchStateReceipt>,
    /// Complete actual predecessor closure; counts below use selected runs only.
    pub runs: Vec<ResearchStateRunEvidence>,
    pub counts: ResearchStateCounts,
    pub latest_received_at: Option<DateTime<Utc>>,
    pub capability: ResearchCapabilityEvidence,
    pub limitations: Vec<String>,
    pub content_hash: String,
}
impl ResearchStateEvidence {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        content_hash(&(
            STATE_QUALIFICATION_POLICY,
            &self.source_day_hash,
            &self.state_input_hash,
            &self.selected_runs,
            &self.receipts,
            &self.runs,
            &self.counts,
            self.latest_received_at,
            &self.capability,
            &self.limitations,
        ))
    }
}

fn retain(value: &impl Serialize, remaining: &mut usize) -> Result<()> {
    bounded_encoding(value, *remaining)?;
    let bytes = serde_json::to_vec(value)
        .map_err(|_| conflict("research_state_evidence_encoding"))?
        .len();
    *remaining = remaining
        .checked_sub(bytes)
        .ok_or_else(|| conflict("research_state_evidence_budget"))?;
    Ok(())
}

/// Requires the actual c7a-c7c2 source proofs and verified receipt roots from one DB snapshot.
/// DTO hashes alone are not physical source verification.
pub fn derive_state_evidence(
    input: &ResearchStateMemberInputs,
    receipts: Vec<ResearchStateReceipt>,
    as_of: DateTime<Utc>,
    rules: &ResearchRules,
    retained: &mut usize,
    cancelled: impl Fn() -> bool,
) -> Result<ResearchStateEvidence> {
    if input.content_hash != input.fingerprint(rules)? {
        return Err(conflict("research_state_evidence_inputs"));
    }
    let by_window: BTreeMap<_, _> = input.windows.iter().map(|w| (w.state_run_id, w)).collect();
    let by_member: BTreeMap<_, _> = input.proofs.iter().map(|p| (p.run_id, p)).collect();
    if by_window.len() != input.inventory.runs.len()
        || by_window.len() != input.windows.len()
        || by_member.len() != input.proofs.len()
    {
        return Err(conflict("research_state_evidence_sources"));
    }
    let mut ordered: Vec<_> = input.inventory.runs.iter().collect();
    ordered.sort_by_key(|r| (r.input.input.days.last().map(|d| d.as_of), r.id));
    let mut assessments = BTreeMap::<Uuid, ResearchStateRunEvidence>::new();
    for run in ordered {
        check_cancelled(&cancelled)?;
        verify_recorded_state(
            &run.input.input,
            &run.request.rules,
            run.input.previous.as_ref(),
            &run.result,
            &cancelled,
        )?;
        let window = by_window
            .get(&run.id)
            .ok_or_else(|| conflict("research_state_evidence_window"))?;
        let assessment = qualify_original_state_run(
            StateQualificationInput {
                run_id: run.id,
                input: &run.input.input,
                rules: &run.request.rules,
                result: &run.result,
                window,
                by_member: &by_member,
                previous_run_id: run.request.previous.as_ref().map(|p| p.run_id),
                prior_assessments: &assessments,
            },
            &cancelled,
        )?;
        retain(&assessment, retained)?;
        if assessments.insert(run.id, assessment).is_some() {
            return Err(conflict("research_state_evidence_duplicate"));
        }
    }
    let selected_runs: Vec<_> = input
        .inventory
        .selected
        .iter()
        .map(|s| s.receipt.child_id)
        .collect();
    let mut counts = ResearchStateCounts {
        selected_runs: selected_runs.len(),
        ..Default::default()
    };
    let mut seen = BTreeSet::new();
    for id in &selected_runs {
        let proof = assessments
            .get(id)
            .ok_or_else(|| conflict("research_state_evidence_selection"))?;
        if !seen.insert(*id) || proof.as_of != as_of {
            return Err(conflict("research_state_evidence_selection"));
        }
        counts.frozen_member_records += proof.frozen_denominator;
        counts.runs_with_qualified_fixed_metrics += usize::from(
            proof
                .qualified_metrics
                .iter()
                .any(|m| informative_metric(*m)),
        );
        counts.qualified_metric_cells += proof.qualified_metrics.len();
        for status in proof.unavailable_metrics.values() {
            match status {
                MetricStatus::Unknown => counts.unknown_metric_cells += 1,
                MetricStatus::WaitingWindow => counts.waiting_metric_cells += 1,
                MetricStatus::NotApplicable => counts.not_applicable_metric_cells += 1,
                MetricStatus::Observed => {
                    return Err(conflict("research_state_evidence_metric_status"));
                }
            }
        }
        counts.unqualified_observed_metric_cells += proof.unqualified_observed_metrics.len();
        counts.qualified_state_labels += usize::from(proof.state_label_qualified);
        counts.original_insufficient_states +=
            usize::from(proof.original_status == StateStatus::InsufficientData);
        counts.original_provisional_states +=
            usize::from(proof.original_status == StateStatus::Provisional);
    }
    if counts.frozen_member_records != input.inventory.selected_pool_rows {
        return Err(conflict("research_state_evidence_denominator"));
    }
    let latest_received_at = receipts
        .iter()
        .map(|r| r.latest_received_at)
        .chain(input.latest_member_received_at)
        .max();
    let runs: Vec<_> = assessments.into_values().collect();
    let mut limitations = vec![
        "original_metrics_states_denominators_and_computational_identity_retained".into(),
        "source_qualified_continuous_features_are_distinct_from_state_label_qualification".into(),
        "registered_state_rules_have_no_predictive_validation".into(),
    ];
    if counts.qualified_state_labels < counts.selected_runs {
        limitations.push("state_label_qualification_is_partial_or_unavailable".into());
    }
    if counts.unknown_metric_cells > 0 || counts.unqualified_observed_metric_cells > 0 {
        limitations.push("unknown_and_unqualified_metric_cells_are_not_zero_features".into());
    }
    let capability = if counts.runs_with_qualified_fixed_metrics > 0 {
        ResearchCapabilityEvidence::Available {
            source_ref_hash: content_hash(&(&input.content_hash, &receipts, &runs))?,
            rule_hash: content_hash(&(
                STATE_CALCULATION_POLICY,
                STATE_QUALIFICATION_POLICY,
                input
                    .inventory
                    .runs
                    .iter()
                    .map(|r| &r.input.rule_hash)
                    .collect::<Vec<_>>(),
            ))?,
            known_at: TimeEvidence::Unverified {
                at: as_of,
                reason: "original_derived_state_cutoffs; exploratory_source_publication_timing"
                    .into(),
            },
            received_at: latest_received_at
                .ok_or_else(|| conflict("research_state_evidence_receipts"))?,
            limitations: limitations.clone(),
        }
    } else {
        ResearchCapabilityEvidence::Missing {reason:if selected_runs.is_empty() {"no_selected_state_runs"} else {"independently_qualified_fixed_state_metrics_unavailable; original_denominator_retained"}.into()}
    };
    let mut result = ResearchStateEvidence {
        source_day_hash: input.inventory.source_day_hash.clone(),
        state_input_hash: input.content_hash.clone(),
        selected_runs,
        receipts,
        runs,
        counts,
        latest_received_at,
        capability,
        limitations,
        content_hash: "0".repeat(64),
    };
    // Receipts and run assessments already spent this same cumulative allowance.
    retain(
        &(
            &result.source_day_hash,
            &result.state_input_hash,
            &result.selected_runs,
            &result.counts,
            result.latest_received_at,
            &result.capability,
            &result.limitations,
            &result.content_hash,
        ),
        retained,
    )?;
    result.content_hash = result.fingerprint(rules)?;
    Ok(result)
}
