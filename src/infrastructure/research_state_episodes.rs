//! Bounded actual episode windows and branch-specific initial observations.
use super::{research_market::retain, research_state_episode_rows::read_source};
use crate::{
    application::{
        error::Result,
        history_inputs::capacity,
        research_state_episodes::{
            ResearchStateEpisodeInputs, ResearchStateEpisodeSource, verify_episode_predecessor,
            verify_episode_projection,
        },
        research_states::ResearchStateInventory,
    },
    domain::{research_rules::ResearchRules, state_inputs::conflict},
};
use sqlx::{Postgres, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

struct Sources<'a> {
    rules: &'a ResearchRules,
    remaining: &'a mut usize,
    retained: usize,
    references: usize,
    values: BTreeMap<Uuid, ResearchStateEpisodeSource>,
}
impl Sources<'_> {
    async fn load(&mut self, tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<()> {
        if self.values.contains_key(&id) {
            return Ok(());
        }
        if self.values.len() >= self.rules.maximum_lineage_snapshots {
            return Err(capacity("research_state_episode_sources").into());
        }
        let value = read_source(tx, id, self.remaining, &mut self.retained).await?;
        for snapshot in &value.snapshots {
            self.references = self
                .references
                .checked_sub(1 + snapshot.observation.members.len())
                .ok_or_else(|| capacity("research_state_episode_references"))?;
        }
        self.values.insert(id, value);
        tokio::task::yield_now().await;
        Ok(())
    }
}

pub(super) async fn episode_inputs(
    tx: &mut Transaction<'_, Postgres>,
    inventory: ResearchStateInventory,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchStateEpisodeInputs> {
    if inventory.content_hash != inventory.fingerprint(rules)? {
        return Err(conflict("research_state_episode_inventory").into());
    }
    let mut retained = rules.maximum_frozen_bytes;
    retain(&inventory, &mut retained)?;
    let episodes = episode_sources(tx, &inventory, rules, remaining, &mut retained).await?;
    let mut result = ResearchStateEpisodeInputs {
        inventory,
        episodes,
        content_hash: "0".repeat(64),
    };
    result.content_hash = result.fingerprint(rules)?;
    Ok(result)
}

/// Same verified material with the enclosing caller's retained allowance.
pub(super) async fn episode_sources(
    tx: &mut Transaction<'_, Postgres>,
    inventory: &ResearchStateInventory,
    rules: &ResearchRules,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<Vec<ResearchStateEpisodeSource>> {
    let mut sources = Sources {
        rules,
        remaining,
        retained: *retained,
        references: rules.maximum_member_references,
        values: BTreeMap::new(),
    };
    for run in &inventory.runs {
        for day in &run.input.input.days {
            sources.load(tx, day.episode_run_id).await?;
        }
        let mut id = run.input.input.days[0].episode_run_id;
        loop {
            let current = &sources.values[&id];
            if current
                .snapshots
                .iter()
                .any(|s| s.episode_id == run.request.episode_id)
            {
                break;
            }
            let previous = current
                .previous_run_id
                .ok_or_else(|| conflict("research_state_episode_anchor"))?;
            sources.load(tx, previous).await?;
            verify_episode_predecessor(&sources.values[&id], &sources.values[&previous])?;
            // Strictly decreasing validated sequences also reject cycles.
            id = previous;
        }
        verify_episode_projection(run, &sources.values)?;
        tokio::task::yield_now().await;
    }
    *retained = sources.retained;
    Ok(sources.values.into_values().collect())
}
