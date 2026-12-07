//! Fixed history state roots and actual cross-window closure. No source capability is inferred.
use super::{history_queries::day_detail, research_market::retain, research_state_rows::read_run};
use crate::{
    application::{
        error::Result,
        history_inputs::HistoryDaySource,
        history_queries::HistoryView,
        history_runs::HistoryChildReference,
        research_states::{ResearchStateInventory, ResearchStateRun},
    },
    domain::{
        error::DomainError, policy::content_hash, research_rules::ResearchRules,
        state_inputs::conflict,
    },
};
use serde::Serialize;
use sqlx::{Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Serialize)]
struct Day {
    source: HistoryDaySource,
    episode_run_id: Uuid,
    episode_hash: String,
    states: BTreeMap<String, HistoryChildReference>,
}
fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "research_state_inventory",
        "complete state closure exceeds registered capacity",
    )
}

fn bind_window(run: &ResearchStateRun, view: &HistoryView, days: &[Day], day: usize) -> Result<()> {
    let reference = days[day]
        .states
        .get(&run.request.episode_id)
        .ok_or_else(|| conflict("research_state_history_reference"))?;
    reference.validate("theme_states", view.context.parent_id, day)?;
    let window = reference.state_window.as_ref().expect("validated window");
    let input = &run.input.input;
    let result = &run.result;
    let last = result.snapshots.last().expect("validated result");
    if reference.receipt.child_id != run.id
        || reference.receipt.result_hash != result.content_hash
        || reference.receipt.snapshot_hash.as_ref() != Some(&last.content_hash)
        || run.input.build_fingerprint != view.build_fingerprint
        || run.input.rule_hash != view.context.rule_hashes.state
        || window.window_start != days[window.window_start_index].source.as_of
        || window.prior_member_run_id != run.request.prior_member_run_id
        || input.days.len() != day - window.window_start_index + 1
        || window
            .previous_snapshot
            .as_ref()
            .map(|p| (p.run_id, p.snapshot_as_of))
            != run
                .request
                .previous
                .as_ref()
                .map(|p| (p.run_id, p.snapshot_as_of))
        || window
            .previous_snapshot
            .as_ref()
            .map(|p| p.content_hash.as_str())
            != run.input.previous.as_ref().map(|p| p.content_hash.as_str())
    {
        return Err(conflict("research_state_window").into());
    }
    if let Some(previous) = &window.previous_snapshot {
        let prior = days[window.window_start_index - 1]
            .states
            .get(&run.request.episode_id)
            .ok_or_else(|| conflict("research_state_history_predecessor"))?;
        if prior.receipt.child_id != previous.run_id
            || prior.receipt.snapshot_hash.as_ref() != Some(&previous.content_hash)
            || days[window.window_start_index - 1].source.as_of != previous.snapshot_as_of
            || prior.state_window.as_ref().is_none_or(|p| {
                p.window_index + 1 != window.window_index
                    || p.first_day_index != window.first_day_index
            })
        {
            return Err(conflict("research_state_history_predecessor").into());
        }
    }
    for (i, observed) in input.days.iter().enumerate() {
        let original = &days[window.window_start_index + i];
        let old = original
            .states
            .get(&input.episode_id)
            .ok_or_else(|| conflict("research_state_window_prefix"))?;
        // Earlier publications freeze the window selection, not a later run's snapshot hash.
        // M3 merges calendar evidence as the window grows; only the terminal snapshot
        // is the selected day state. Earlier frames cannot replace an old publication.
        if observed.as_of != original.source.as_of
            || observed.session_date != original.source.session_date
            || observed.report_id != original.source.report_id
            || observed.report_hash != original.source.report_hash
            || observed.episode_run_id != original.episode_run_id
            || observed.episode_run_hash != original.episode_hash
            || input.policy_hash != original.source.policy_hash
            || input.mode != original.source.mode
            || input.provenance != original.source.provenance
            || old.state_window.as_ref() != Some(window)
            || run.request.sources[i].member_run_id.is_some_and(|id| {
                !original.source.members.iter().any(|m| {
                    m.run_id == id
                        && Some(&m.content_hash) == observed.confirmation_source_hash.as_ref()
                })
            })
        {
            return Err(conflict("research_state_window_prefix").into());
        }
    }
    Ok(())
}

pub(super) async fn inventory(
    tx: &mut Transaction<'_, Postgres>,
    view: &HistoryView,
    day: usize,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchStateInventory> {
    inventory_with_budget(tx, view, day, rules, remaining, rules.maximum_frozen_bytes).await
}

pub(super) async fn inventory_with_budget(
    tx: &mut Transaction<'_, Postgres>,
    view: &HistoryView,
    day: usize,
    rules: &ResearchRules,
    remaining: &mut usize,
    mut retained: usize,
) -> Result<ResearchStateInventory> {
    if day >= view.days.len() {
        return Err(conflict("research_state_day").into());
    }
    let mut days = Vec::with_capacity(day + 1);
    let mut anchors = BTreeMap::new();
    for index in 0..=day {
        let detail = day_detail(tx, view, index, remaining).await?;
        for reference in &detail.result.states {
            if anchors.len() >= rules.maximum_lineage_snapshots {
                return Err(capacity().into());
            }
            if anchors.insert(reference.receipt.child_id, index).is_some() {
                return Err(conflict("research_state_duplicate_run").into());
            }
        }
        let value = Day {
            source: detail.source,
            episode_run_id: detail.plan.episode_run_id,
            episode_hash: detail.plan.episode_hash,
            states: detail
                .result
                .states
                .into_iter()
                .map(|r| (r.episode_id.clone().expect("validated episode"), r))
                .collect(),
        };
        retain(&value, &mut retained)?;
        days.push(value);
    }
    let selected: Vec<_> = days[day].states.values().cloned().collect();
    retain(&selected, &mut retained)?;
    let roots: BTreeSet<_> = selected.iter().map(|r| r.receipt.child_id).collect();
    let mut pending = roots.clone();
    let mut runs = BTreeMap::new();
    let mut closure_snapshots = 0usize;
    let mut selected_snapshots = 0usize;
    let mut selected_pool_rows = 0usize;
    let mut pool_rows = 0usize;
    while let Some(id) = pending.pop_first() {
        if runs.contains_key(&id) {
            continue;
        }
        if runs.len() >= rules.maximum_lineage_snapshots {
            return Err(capacity().into());
        }
        let run = read_run(tx, id, remaining).await?;
        let original_day = *anchors
            .get(&id)
            .ok_or_else(|| conflict("research_state_unselected_predecessor"))?;
        bind_window(&run, view, &days, original_day)?;
        if let Some(previous) = &run.request.previous {
            pending.insert(previous.run_id);
        }
        closure_snapshots = closure_snapshots
            .checked_add(run.result.snapshots.len())
            .ok_or_else(capacity)?;
        pool_rows = pool_rows
            .checked_add(run.input.input.pool.len())
            .ok_or_else(capacity)?;
        if closure_snapshots > rules.maximum_member_references
            || pool_rows > rules.maximum_member_references
        {
            return Err(capacity().into());
        }
        if roots.contains(&id) {
            selected_snapshots += run.result.snapshots.len();
            selected_pool_rows += run.input.input.pool.len();
        }
        retain(&run, &mut retained)?;
        runs.insert(id, run);
        tokio::task::yield_now().await;
    }
    for run in runs.values() {
        if let Some(prior) = &run.request.previous {
            let previous = runs
                .get(&prior.run_id)
                .ok_or_else(|| conflict("research_state_predecessor"))?;
            let snapshot = previous
                .result
                .snapshots
                .last()
                .expect("validated nonempty");
            if snapshot.frame.as_of != prior.snapshot_as_of
                || snapshot.frame.as_of >= run.input.input.days[0].as_of
                || snapshot.episode_id != run.request.episode_id
                || snapshot.policy_hash != run.input.input.policy_hash
                || snapshot.rule_hash != run.input.rule_hash
                || snapshot.mode != run.input.input.mode
                || snapshot.provenance != run.input.input.provenance
                || previous.input.build_fingerprint != run.input.build_fingerprint
                || Some(content_hash(snapshot)?)
                    != run.input.previous.as_ref().map(content_hash).transpose()?
            {
                return Err(conflict("research_state_predecessor").into());
            }
        }
    }
    let mut result = ResearchStateInventory {
        source_day_hash: content_hash(&days[day].source)?,
        history_day_hash: view.days[day].content_hash.clone(),
        selected,
        runs: runs.into_values().collect(),
        selected_snapshots,
        closure_snapshots,
        selected_pool_rows,
        limitations: vec![
            "sealed_inventory_does_not_prove_original_input_projection_or_state_capability".into(),
            "original_independent_evidence_does_not_prove_m4_independent_confirmation".into(),
            "state_supported_is_not_a_validated_prediction".into(),
            "snapshot_counts_include_overlapping_window_prefixes_not_independent_samples".into(),
            "only_terminal_snapshot_is_selected_day_state; earlier_frames_do_not_replace_historical_publications".into(),
        ],
        content_hash: String::new(),
    };
    result.content_hash = result.fingerprint(rules)?;
    Ok(result)
}
