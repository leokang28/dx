//! State membership sources share one snapshot and one retained/transfer allowance.
use super::{
    research_market::retain, research_member_facts::member_fact_sources,
    research_member_market::member_market_reports, research_member_rows::Budget,
    research_members::member_closure, research_state_episodes::episode_sources,
    research_state_market::market_reports,
};
use crate::{
    application::{
        error::Result,
        research_market_report::ResearchMarketReport,
        research_member_evidence::derive_member_confirmation_proofs,
        research_member_facts::ResearchMemberFactSource,
        research_member_market::ResearchMemberMarketReport,
        research_members::ResearchMemberRun,
        research_state_episodes::{ResearchStateEpisodeSource, verify_episode_projection},
        research_state_members::{ResearchStateMemberInputs, verify_state_membership},
        research_states::ResearchStateInventory,
    },
    domain::{policy::content_hash, research_rules::ResearchRules, state_inputs::conflict},
};
use sqlx::{Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

/// Already-retained original material, reusable by the final state evidence composition.
pub(super) struct StateMemberMaterial {
    pub inputs: ResearchStateMemberInputs,
    pub reports: BTreeMap<Uuid, ResearchMarketReport>,
    pub episodes: BTreeMap<Uuid, ResearchStateEpisodeSource>,
    pub retained: usize,
    pub original_members: Option<OriginalStateMembers>,
}

pub(super) struct OriginalStateMembers {
    pub members: BTreeMap<Uuid, ResearchMemberRun>,
    pub reports: Vec<ResearchMemberMarketReport>,
    pub facts: Vec<ResearchMemberFactSource>,
}

pub(super) async fn member_inputs(
    tx: &mut Transaction<'_, Postgres>,
    inventory: ResearchStateInventory,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchStateMemberInputs> {
    Ok(member_material(tx, inventory, rules, remaining)
        .await?
        .inputs)
}

pub(super) async fn member_material(
    tx: &mut Transaction<'_, Postgres>,
    inventory: ResearchStateInventory,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<StateMemberMaterial> {
    member_material_with_budget(tx, inventory, rules, remaining, rules.maximum_frozen_bytes).await
}

pub(super) async fn member_material_with_budget(
    tx: &mut Transaction<'_, Postgres>,
    inventory: ResearchStateInventory,
    rules: &ResearchRules,
    remaining: &mut usize,
    retained: usize,
) -> Result<StateMemberMaterial> {
    read_material(tx, inventory, rules, remaining, retained, false).await
}

pub(super) async fn member_material_with_originals(
    tx: &mut Transaction<'_, Postgres>,
    inventory: ResearchStateInventory,
    rules: &ResearchRules,
    remaining: &mut usize,
    retained: usize,
) -> Result<StateMemberMaterial> {
    read_material(tx, inventory, rules, remaining, retained, true).await
}

async fn read_material(
    tx: &mut Transaction<'_, Postgres>,
    inventory: ResearchStateInventory,
    rules: &ResearchRules,
    remaining: &mut usize,
    mut retained: usize,
    keep_originals: bool,
) -> Result<StateMemberMaterial> {
    if inventory.content_hash != inventory.fingerprint(rules)? {
        return Err(conflict("research_state_member_inventory").into());
    }
    retain(&inventory, &mut retained)?;
    let reports = market_reports(tx, &inventory, remaining, &mut retained).await?;
    let episodes = episode_sources(tx, &inventory, rules, remaining, &mut retained).await?;
    let state_market_material_hash = content_hash(&reports)?;
    let episode_material_hash = content_hash(&episodes)?;
    let selected: BTreeSet<_> = inventory
        .runs
        .iter()
        .flat_map(|r| {
            r.request
                .prior_member_run_id
                .into_iter()
                .chain(r.request.sources.iter().filter_map(|s| s.member_run_id))
        })
        .collect();
    let selected_member_runs: Vec<_> = selected.into_iter().collect();
    let mut budget = Budget {
        source: remaining,
        retained,
        references: rules.maximum_member_references,
    };
    let members = member_closure(tx, &selected_member_runs, &mut budget).await?;
    retained = budget.retained;
    let members: Vec<_> = members.into_values().collect();
    let member_inventory_hash = content_hash(&(
        "research-state-member-roots-v1",
        &selected_member_runs,
        &members,
    ))?;
    let member_reports = member_market_reports(tx, &members, remaining, &mut retained).await?;
    let provenance = inventory.runs.first().map(|r| r.input.input.provenance);
    if inventory
        .runs
        .iter()
        .any(|r| Some(r.input.input.provenance) != provenance)
    {
        return Err(conflict("research_state_member_provenance").into());
    }
    let facts = if let Some(provenance) = provenance {
        member_fact_sources(tx, &members, provenance, rules, remaining, &mut retained).await?
    } else {
        vec![]
    };
    let proof =
        derive_member_confirmation_proofs(&members, &member_reports, &facts, &mut retained).await?;
    let by_report = reports
        .into_iter()
        .map(|r| (r.report.id, r))
        .collect::<BTreeMap<_, _>>();
    let by_episode = episodes
        .into_iter()
        .map(|e| (e.id, e))
        .collect::<BTreeMap<_, _>>();
    let by_member = members
        .into_iter()
        .map(|m| (m.run.id, m))
        .collect::<BTreeMap<_, _>>();
    let mut windows = Vec::with_capacity(inventory.runs.len());
    for state in &inventory.runs {
        let origins = verify_episode_projection(state, &by_episode)?;
        let window =
            verify_state_membership(state, &origins, &by_report, &by_member, &proof.proofs)?;
        retain(&window, &mut retained)?;
        windows.push(window);
        tokio::task::yield_now().await;
    }
    let mut result = ResearchStateMemberInputs {
        inventory,
        state_market_material_hash,
        episode_material_hash,
        selected_member_runs,
        member_inventory_hash,
        member_material_hash: proof.material_hash,
        proofs: proof.proofs.into_values().collect(),
        windows,
        latest_member_received_at: proof.latest_received_at,
        content_hash: "0".repeat(64),
    };
    result.content_hash = result.fingerprint(rules)?;
    Ok(StateMemberMaterial {
        inputs: result,
        reports: by_report,
        episodes: by_episode,
        retained,
        original_members: keep_originals.then_some(OriginalStateMembers {
            members: by_member,
            reports: member_reports,
            facts,
        }),
    })
}
