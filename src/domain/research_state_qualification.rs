//! Original state source qualification, shared without changing the registered M4 policy.
//! These serializable assessments are evidence records, not independently verified proof tokens.
use super::{
    error::Result,
    member_pools::confirmation_active,
    member_rules::MemberRules,
    research_member_independence::ResearchMemberIndependence,
    state_features::{MetricStatus, check_cancelled},
    state_inputs::{StateInputs, conflict},
    state_rules::{StateMetric, StateRules, ThemeState},
    state_tracking::{StateResult, StateStatus},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

pub const STATE_QUALIFICATION_POLICY: &str = "independent-original-state-features-v1";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStateActiveMember {
    pub security_id: String,
    /// References the complete original confirmation ledger; includes bootstrap confirmations.
    pub active_confirmation_hashes: Vec<String>,
    pub independent_confirmation_hashes: Vec<String>,
    /// False means independence is not established, never that a response test failed.
    pub independence_proven: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStateMemberProjection {
    pub source_run_id: Option<Uuid>,
    pub as_of: DateTime<Utc>,
    /// Every original projected member remains present, regardless of independence.
    pub members: Vec<ResearchStateActiveMember>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStateMemberWindow {
    pub state_run_id: Uuid,
    pub frozen: ResearchStateMemberProjection,
    pub days: Vec<ResearchStateMemberProjection>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStateRunEvidence {
    pub run_id: Uuid,
    pub result_hash: String,
    /// Only this original run's terminal snapshot can represent its selected historical day.
    pub snapshot_hash: String,
    pub as_of: DateTime<Utc>,
    pub original_state: ThemeState,
    pub original_status: StateStatus,
    pub frozen_denominator: usize,
    pub independent_members_at_freeze: usize,
    pub fixed_pool_qualified: bool,
    /// Unmodified original metric values are referenced through snapshot_hash.
    pub qualified_metrics: Vec<StateMetric>,
    pub unavailable_metrics: BTreeMap<StateMetric, MetricStatus>,
    pub unqualified_observed_metrics: Vec<StateMetric>,
    /// False means unproven, never a failed prediction or an alternate state.
    pub state_label_qualified: bool,
    pub limitations: Vec<String>,
}

fn pooled_metric(metric: StateMetric) -> bool {
    !matches!(
        metric,
        StateMetric::Candidate | StateMetric::IndependentEvidence | StateMetric::NewConfirmed
    )
}

pub(crate) fn informative_metric(metric: StateMetric) -> bool {
    matches!(
        metric,
        StateMetric::Breadth
            | StateMetric::AbnormalReturn
            | StateMetric::AbsoluteReturn
            | StateMetric::Activity
            | StateMetric::Concentration
            | StateMetric::PriceExtension
            | StateMetric::CoreResilience
            | StateMetric::PriceRepair
            | StateMetric::MemberRepair
    )
}

/// Internal boundary: physical sources, member projections, predecessor selection and
/// the original state calculation must already have been verified by the caller.
/// A rehashed DTO or a caller-supplied independence flag is not proof of those inputs.
pub(crate) struct StateQualificationInput<'a> {
    pub run_id: Uuid,
    pub input: &'a StateInputs,
    pub rules: &'a StateRules,
    pub result: &'a StateResult,
    pub window: &'a ResearchStateMemberWindow,
    pub by_member: &'a BTreeMap<Uuid, &'a ResearchMemberIndependence>,
    pub previous_run_id: Option<Uuid>,
    pub prior_assessments: &'a BTreeMap<Uuid, ResearchStateRunEvidence>,
}

pub(crate) fn qualify_original_state_run(
    source: StateQualificationInput<'_>,
    cancelled: impl Fn() -> bool,
) -> Result<ResearchStateRunEvidence> {
    let StateQualificationInput {
        run_id,
        input,
        rules,
        result,
        window,
        by_member,
        previous_run_id,
        prior_assessments,
    } = source;
    let original = input;
    if window.frozen.members.len() != original.pool.len()
        || window.days.len() != original.days.len()
    {
        return Err(conflict("research_state_evidence_denominator"));
    }
    let independent_members_at_freeze = window
        .frozen
        .members
        .iter()
        .filter(|m| m.independence_proven)
        .count();
    let mut fixed_pool_qualified =
        !original.pool.is_empty() && independent_members_at_freeze == original.pool.len();
    let prior_proof = window
        .frozen
        .source_run_id
        .map(|id| {
            by_member
                .get(&id)
                .copied()
                .ok_or_else(|| conflict("research_state_evidence_member"))
        })
        .transpose()?;
    // Recheck every use of the original fixed pool, not just the earlier freeze assessment.
    if fixed_pool_qualified {
        let members: BTreeMap<_, _> = prior_proof
            .ok_or_else(|| conflict("research_state_evidence_member"))?
            .members
            .iter()
            .map(|m| (m.security_id.as_str(), m))
            .collect();
        for day in &original.days {
            let date = day
                .as_of
                .with_timezone(&chrono_tz::Asia::Shanghai)
                .date_naive();
            for member in &original.pool {
                check_cancelled(&cancelled)?;
                let proof = members
                    .get(member.security_id.as_str())
                    .ok_or_else(|| conflict("research_state_evidence_member"))?;
                let mut independent = false;
                for c in &proof.confirmations {
                    if c.independent
                        && confirmation_active(
                            &c.confirmation,
                            day.as_of,
                            date,
                            &original.calendar,
                            MemberRules::baseline().member_max_age_sessions,
                        )?
                        .is_ok()
                    {
                        independent = true;
                    }
                }
                fixed_pool_qualified &= independent;
            }
        }
    }
    let mut current_complete = Vec::with_capacity(window.days.len());
    for (projection, day) in window.days.iter().zip(&original.days) {
        let complete = if let Some(id) = projection.source_run_id {
            let proof = by_member
                .get(&id)
                .ok_or_else(|| conflict("research_state_evidence_member"))?;
            // Candidates with unknown independent assessments cannot become a known zero count.
            day.confirmation_complete
                && proof
                    .members
                    .iter()
                    .all(|m| m.independently_confirmed.is_some())
                && projection.members.iter().all(|m| m.independence_proven)
        } else {
            false
        };
        current_complete.push(complete);
    }
    let prior_label_qualified = if let Some(previous) = previous_run_id {
        prior_assessments
            .get(&previous)
            .ok_or_else(|| conflict("research_state_evidence_predecessor"))?
            .state_label_qualified
    } else {
        true
    };
    let last = result
        .snapshots
        .last()
        .ok_or_else(|| conflict("research_state_evidence_snapshot"))?;
    let mut qualified_metrics = Vec::new();
    let mut unavailable_metrics = BTreeMap::new();
    let mut unqualified_observed_metrics = Vec::new();
    let has_observed_pool_measure = last.frame.metrics.iter().any(|(metric, value)| {
        informative_metric(*metric) && value.status == MetricStatus::Observed
    });
    for (&metric, value) in &last.frame.metrics {
        if value.status != MetricStatus::Observed {
            unavailable_metrics.insert(metric, value.status);
            continue;
        }
        let qualified = if pooled_metric(metric) {
            fixed_pool_qualified && (informative_metric(metric) || has_observed_pool_measure)
        } else if metric == StateMetric::NewConfirmed {
            current_complete.last() == Some(&true)
        } else {
            false
        };
        if qualified {
            qualified_metrics.push(metric);
        } else {
            unqualified_observed_metrics.push(metric);
        }
    }
    let state_label_qualified = fixed_pool_qualified
        && current_complete.iter().all(|b| *b)
        && prior_label_qualified
        && original.pool.len() >= rules.minimum_pool
        && last.state_status != StateStatus::InsufficientData;
    let mut limitations = Vec::new();
    if !fixed_pool_qualified {
        limitations.push("fixed_pool_independence_unproven_for_full_window".into());
    }
    if !current_complete.iter().all(|b| *b) {
        limitations.push("current_membership_assessment_incomplete".into());
    }
    if !prior_label_qualified {
        limitations.push("original_predecessor_label_source_unqualified".into());
    }
    if original.pool.len() < rules.minimum_pool {
        limitations.push("registered_minimum_state_pool_not_met".into());
    }
    if last.state_status == StateStatus::InsufficientData {
        limitations.push("original_state_evidence_insufficient".into());
    }
    if last.state_status == StateStatus::Provisional {
        limitations.push("original_state_is_provisional".into());
    }
    if !unavailable_metrics.is_empty() {
        limitations.push("original_unknown_waiting_or_not_applicable_metrics_retained".into());
    }
    Ok(ResearchStateRunEvidence {
        run_id,
        result_hash: result.content_hash.clone(),
        snapshot_hash: last.content_hash.clone(),
        as_of: last.frame.as_of,
        original_state: last.state,
        original_status: last.state_status,
        frozen_denominator: original.pool.len(),
        independent_members_at_freeze,
        fixed_pool_qualified,
        qualified_metrics,
        unavailable_metrics,
        unqualified_observed_metrics,
        state_label_qualified,
        limitations,
    })
}
