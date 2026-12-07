//! Compose original source verification and confirmation ancestry without changing M2 outputs.
use super::{
    error::Result,
    history_inputs::{HistoryDaySource, conflict},
    research_member_facts::ResearchMemberFactSource,
    research_member_market::ResearchMemberMarketReport,
    research_members::{ResearchMemberInventory, ResearchMemberRun},
};
use crate::domain::{
    member_pools::{PoolInputs, PreviousMembership},
    member_result::MemberOutputManifest,
    member_rules::MemberRules,
    member_state::prior_members,
    policy::content_hash,
    research_capabilities::ResearchCapabilityEvidence,
    research_member_independence::{
        INDEPENDENCE_POLICY, ResearchMemberIndependence, assess_independent_members,
    },
    research_member_verification::{RecordedMemberSources, verify_recorded_members},
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
    time::TimeEvidence,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchMemberProofCounts {
    pub selected_runs: usize,
    pub selected_pool_rows: usize,
    /// Proven subset; this number never claims unknown members have failed.
    pub confirmed_members: usize,
    pub complete_response_trials: usize,
    pub passed_response_trials: usize,
    pub failed_response_trials: usize,
    pub unknown_members: usize,
    /// Only a nonempty, fully assessed selected denominator has a complete count.
    pub complete_confirmed_members: Option<usize>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchMemberEvidence {
    pub source_day_hash: String,
    pub inventory_hash: String,
    pub material_hash: String,
    pub selected_runs: Vec<Uuid>,
    /// Complete predecessor closure, canonical UUID order. Counts use selected runs only.
    pub proofs: Vec<ResearchMemberIndependence>,
    pub counts: ResearchMemberProofCounts,
    pub latest_received_at: Option<DateTime<Utc>>,
    pub capability: ResearchCapabilityEvidence,
    pub limitations: Vec<String>,
    pub content_hash: String,
}
impl ResearchMemberEvidence {
    pub fn fingerprint(&self, rules: &ResearchRules) -> crate::domain::error::Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        content_hash(&(
            "research-member-evidence-v1",
            &self.source_day_hash,
            &self.inventory_hash,
            &self.material_hash,
            &self.selected_runs,
            &self.proofs,
            &self.counts,
            self.latest_received_at,
            &self.capability,
            &self.limitations,
        ))
    }
}

pub(crate) struct MemberEvidenceInputs<'a> {
    pub source: &'a HistoryDaySource,
    pub inventory: &'a ResearchMemberInventory,
    pub reports: &'a [ResearchMemberMarketReport],
    pub facts: &'a [ResearchMemberFactSource],
    pub rules: &'a ResearchRules,
}

pub(crate) fn manifest(item: &ResearchMemberRun) -> Result<MemberOutputManifest> {
    Ok(MemberOutputManifest {
        business_hash: item.business_hash.clone(),
        observation_hashes: item
            .rows
            .observations
            .iter()
            .map(|r| (r.observation_id.clone(), r.source_hash.clone()))
            .collect(),
        link_hashes: item
            .rows
            .links
            .iter()
            .map(|r| (r.link_id.clone(), r.source_hash.clone()))
            .collect(),
        pool_hashes: item
            .rows
            .frozen
            .iter()
            .map(|r| Ok((r.security_id.clone(), content_hash(r)?)))
            .collect::<crate::domain::error::Result<_>>()?,
        member_hashes: item
            .rows
            .members
            .iter()
            .map(|r| Ok((r.security_id.clone(), content_hash(r)?)))
            .collect::<crate::domain::error::Result<_>>()?,
        frozen_context: item.run.frozen_context.clone(),
        summary: item
            .run
            .summary
            .clone()
            .ok_or_else(|| conflict("research_member_summary"))?,
        content_hash: item.run.prepared_hash.clone(),
    })
}

fn retain(value: &impl Serialize, remaining: &mut usize) -> Result<()> {
    bounded_encoding(value, *remaining)?;
    let size = serde_json::to_vec(value)
        .map_err(|_| conflict("research_member_proof_encoding"))?
        .len();
    *remaining = remaining
        .checked_sub(size)
        .ok_or_else(|| super::history_inputs::capacity("research_member_proof_bytes"))?;
    Ok(())
}

/// Source adapters prove existence in one snapshot; this layer performs the shared rules.
pub(crate) async fn derive_member_evidence(
    input: MemberEvidenceInputs<'_>,
    retained: &mut usize,
) -> Result<ResearchMemberEvidence> {
    let MemberEvidenceInputs {
        source,
        inventory,
        reports,
        facts,
        rules,
    } = input;
    if inventory.content_hash != inventory.fingerprint(rules)?
        || inventory.source_day_hash != content_hash(source)?
        || inventory.selected_runs != source.members.iter().map(|m| m.run_id).collect::<Vec<_>>()
    {
        return Err(conflict("research_member_proof_inventory").into());
    }
    let MemberConfirmationProofs {
        proofs,
        material_hash,
        latest_received_at,
    } = derive_member_confirmation_proofs(&inventory.runs, reports, facts, retained).await?;
    let mut counts = ResearchMemberProofCounts {
        selected_runs: inventory.selected_runs.len(),
        selected_pool_rows: inventory.selected_pool_rows,
        ..Default::default()
    };
    let mut selected_rows = 0;
    for id in &inventory.selected_runs {
        let proof = proofs
            .get(id)
            .ok_or_else(|| conflict("research_member_proof_selection"))?;
        selected_rows += proof.members.len();
        for row in &proof.members {
            counts.confirmed_members += usize::from(row.independently_confirmed == Some(true));
            counts.unknown_members += usize::from(row.independently_confirmed.is_none());
            counts.complete_response_trials +=
                usize::from(row.independent_response_passed.is_some());
            counts.passed_response_trials +=
                usize::from(row.independent_response_passed == Some(true));
            counts.failed_response_trials +=
                usize::from(row.independent_response_passed == Some(false));
        }
    }
    if selected_rows != counts.selected_pool_rows {
        return Err(conflict("research_member_proof_denominator").into());
    }
    if selected_rows > 0 && counts.unknown_members == 0 {
        counts.complete_confirmed_members = Some(counts.confirmed_members);
    }
    let proofs: Vec<_> = proofs.into_values().collect();
    let mut limitations = vec![
        "original_m2_roles_and_statistics_retained; independence_is_a_separate_proof".into(),
        "source_qualified_members_do_not_establish_causality_or_predictive_validity".into(),
        "registered_market_proxy_response; industry_style_and_exchangeability_remain_unverified"
            .into(),
    ];
    if counts.unknown_members > 0 {
        limitations.push(format!(
            "partial_member_assessment:unknown={};denominator={selected_rows}",
            counts.unknown_members
        ));
    }
    let capability = if counts.confirmed_members > 0 || counts.complete_response_trials > 0 {
        ResearchCapabilityEvidence::Available {
            source_ref_hash: content_hash(&(&inventory.content_hash, &material_hash, &proofs))?,
            rule_hash: content_hash(&(
                INDEPENDENCE_POLICY,
                MemberRules::baseline().content_hash()?,
            ))?,
            known_at: TimeEvidence::Unverified {
                at: source.as_of,
                reason: "original_member_confirmation_cutoffs; exploratory_source_timing".into(),
            },
            received_at: latest_received_at
                .ok_or_else(|| conflict("research_member_proof_receipts"))?,
            limitations: limitations.clone(),
        }
    } else {
        ResearchCapabilityEvidence::Missing {
            reason: if counts.selected_runs == 0 {
                "no_selected_member_validation_runs"
            } else if selected_rows == 0 {
                "selected_member_runs_have_no_candidate_securities"
            } else {
                "independent_member_assessment_unavailable; original_denominator_retained"
            }
            .into(),
        }
    };
    let mut result = ResearchMemberEvidence {
        source_day_hash: inventory.source_day_hash.clone(),
        inventory_hash: inventory.content_hash.clone(),
        material_hash,
        selected_runs: inventory.selected_runs.clone(),
        proofs,
        counts,
        latest_received_at,
        capability,
        limitations,
        content_hash: String::new(),
    };
    result.content_hash = result.fingerprint(rules)?;
    Ok(result)
}

/// Shared original-source verification and confirmation ledger, without inventing a history day.
pub(crate) struct MemberConfirmationProofs {
    pub proofs: BTreeMap<Uuid, ResearchMemberIndependence>,
    pub material_hash: String,
    pub latest_received_at: Option<DateTime<Utc>>,
}

pub(crate) async fn derive_member_confirmation_proofs(
    runs: &[ResearchMemberRun],
    reports: &[ResearchMemberMarketReport],
    facts: &[ResearchMemberFactSource],
    retained: &mut usize,
) -> Result<MemberConfirmationProofs> {
    let by_run: BTreeMap<_, _> = runs.iter().map(|r| (r.run.id, r)).collect();
    let by_report: BTreeMap<_, _> = reports.iter().map(|r| (r.report.id, r)).collect();
    let by_fact: BTreeMap<_, _> = facts.iter().map(|r| (r.evidence.id, r)).collect();
    let needed_reports: BTreeSet<_> = runs
        .iter()
        .flat_map(|r| [r.run.freeze_report_id, r.run.evaluation_report_id])
        .collect();
    let needed_facts: BTreeSet<_> = runs.iter().map(|r| r.run.evidence_run_id).collect();
    if by_run.len() != runs.len()
        || by_report.len() != reports.len()
        || by_report.keys().ne(needed_reports.iter())
        || by_fact.len() != facts.len()
        || by_fact.keys().ne(needed_facts.iter())
    {
        return Err(conflict("research_member_proof_sources").into());
    }
    let material_hash = content_hash(&(reports, facts))?;
    let latest_received_at = reports
        .iter()
        .map(|r| r.latest_received_at)
        .chain(facts.iter().map(|r| r.latest_received_at))
        .max();
    let mut ordered: Vec<_> = runs.iter().collect();
    ordered.sort_by_key(|r| (r.run.context.as_of, r.run.id));
    let mut proofs = BTreeMap::new();
    for item in ordered {
        let fact = by_fact[&item.run.evidence_run_id];
        let freeze = by_report[&item.run.freeze_report_id];
        let evaluation = by_report[&item.run.evaluation_report_id];
        // The material reader unions multiple themes; each original run still has its own family.
        let observations: Vec<_> = fact
            .observations
            .iter()
            .filter(|o| o.theme_id == item.run.theme_id)
            .cloned()
            .collect();
        let links: Vec<_> = fact
            .links
            .iter()
            .filter(|l| l.theme_id == item.run.theme_id)
            .cloned()
            .collect();
        let previous = item
            .run
            .previous_member_run_id
            .map(|id| {
                let parent = by_run
                    .get(&id)
                    .ok_or_else(|| conflict("research_member_proof_parent"))?;
                Ok::<_, super::error::AppError>(PreviousMembership {
                    id,
                    origin: parent.run.frozen_context.origin.clone(),
                    as_of: parent.run.context.as_of,
                    mode: parent.run.context.mode,
                    sealed: parent.run.sealed,
                    content_hash: parent.run.content_hash.clone(),
                    members: prior_members(&parent.rows.members),
                })
            })
            .transpose()?;
        let parent_proof = item
            .run
            .previous_member_run_id
            .map(|id| {
                proofs
                    .get(&id)
                    .ok_or_else(|| conflict("research_member_proof_order"))
            })
            .transpose()?;
        let output = manifest(item)?;
        let verified = verify_recorded_members(
            &item.request,
            &item.build_fingerprint,
            RecordedMemberSources {
                pool: PoolInputs {
                    evidence_run: &fact.evidence,
                    evidence_report: &fact.report,
                    observations: &observations,
                    links: &links,
                    freeze_report: &freeze.report,
                    evaluation_report: &evaluation.report,
                    freeze_calendar: &freeze.market_request.calendar,
                    previous: previous.as_ref(),
                },
                freeze_market: &freeze.market_request,
                evaluation_market: &evaluation.market_request,
                freeze_features: &freeze.features,
                evaluation_features: &evaluation.features,
                news: &fact.news,
                business: &fact.business,
            },
            &item.rows,
            &output,
        )?;
        let proof = assess_independent_members(
            item.run.id,
            &item.request,
            &output,
            &item.rows,
            &verified,
            parent_proof,
        )?;
        retain(&proof, retained)?;
        proofs.insert(item.run.id, proof);
        tokio::task::yield_now().await;
    }
    Ok(MemberConfirmationProofs {
        proofs,
        material_hash,
        latest_received_at,
    })
}
