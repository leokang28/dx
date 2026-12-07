//! Compose the complete experiment source index in the caller's single read-only snapshot.
use super::{research_market::retain, research_sources::history_views};
use crate::{
    application::{
        error::Result,
        research_calendar::{ResearchOutcomeCalendars, research_calendar},
        research_lineage::{
            ResearchLineageInventory, ResearchLineageSource, ResearchSnapshotReference,
        },
        research_source_index::{ResearchIndexedDay, ResearchSourceIndex, add_counts},
    },
    domain::{
        episode_contract::EpisodeSnapshot, policy::content_hash,
        research_candidates::ResearchCandidateCounts, research_request::ResearchRunRequest,
        state_inputs::conflict,
    },
};
use sqlx::{Postgres, Transaction};
use std::collections::BTreeMap;

pub(super) async fn source_index(
    tx: &mut Transaction<'_, Postgres>,
    request: &ResearchRunRequest,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<ResearchSourceIndex> {
    source_index_at_build(tx, request, crate::BUILD_FINGERPRINT, remaining, retained).await
}

pub(super) async fn source_index_at_build(
    tx: &mut Transaction<'_, Postgres>,
    request: &ResearchRunRequest,
    build: &str,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<ResearchSourceIndex> {
    let started = std::time::Instant::now();
    let capabilities = super::research_capability_sources::capability_inventory_at_build(
        tx, request, build, remaining, retained,
    )
    .await?;
    tracing::debug!(
        stage = "capabilities",
        elapsed_ms = started.elapsed().as_millis() as u64,
        source_bytes_remaining = *remaining,
        retained_bytes_remaining = *retained,
        "research source index progress"
    );
    let views = history_views(tx, request).await?;
    retain(&views, retained)?;
    let mut day_sources = Vec::new();
    let mut candidates = Vec::new();
    let mut counts = ResearchCandidateCounts::default();
    let mut snapshots = BTreeMap::<String, EpisodeSnapshot>::new();
    let mut physical = BTreeMap::<ResearchSnapshotReference, ResearchLineageSource>::new();
    for day in &capabilities.history.days {
        let view = &views[day.history_ordinal];
        let detail =
            super::history_queries::day_detail(tx, view, day.day.day_index, remaining).await?;
        // Only the source identity/calendar survives this scope, not the growing M3 day result.
        let source = detail.source;
        drop(detail.plan);
        drop(detail.result);
        retain(&source, retained)?;
        day_sources.push(source);
        let candidate = super::research_candidates::candidate_day(
            tx,
            view,
            day.day.day_index,
            &request.rules,
            remaining,
        )
        .await?;
        let mut working = *retained;
        retain(&candidate, &mut working)?;
        let lineage = super::research_lineage::lineage_with_limit(
            tx,
            &candidate,
            &request.rules,
            remaining,
            working,
        )
        .await?;
        retain(&lineage, &mut working)?;
        let indexed = ResearchIndexedDay::from_day(day.ordinal, candidate, &request.rules)?;
        add_counts(&mut counts, &indexed.counts, &request.rules)?;
        retain(&indexed, retained)?;
        candidates.push(indexed);
        merge_lineage(lineage, &mut snapshots, &mut physical, retained)?;
        if snapshots.len() > request.rules.maximum_lineage_snapshots
            || physical.len() > request.rules.maximum_lineage_snapshots
        {
            return Err(crate::application::history_inputs::capacity(
                "research_index_lineage_count",
            )
            .into());
        }
        tokio::task::yield_now().await;
        tracing::debug!(
            stage = "candidate_day",
            ordinal = day.ordinal,
            elapsed_ms = started.elapsed().as_millis() as u64,
            source_bytes_remaining = *remaining,
            retained_bytes_remaining = *retained,
            "research source index progress"
        );
    }
    let mut lineage = ResearchLineageInventory {
        snapshots: snapshots.into_values().collect(),
        sources: physical.into_values().collect(),
        content_hash: "0".repeat(64),
    };
    lineage.content_hash = lineage.fingerprint(&request.rules)?;
    let mut outcome_calendars = ResearchOutcomeCalendars::default();
    let outcomes = super::research_outcomes::inventory_with_budget_at_build(
        tx,
        (request, build),
        &views,
        &capabilities.history,
        remaining,
        retained,
        Some(&mut outcome_calendars),
    )
    .await?;
    tracing::debug!(
        stage = "outcomes",
        elapsed_ms = started.elapsed().as_millis() as u64,
        source_bytes_remaining = *remaining,
        retained_bytes_remaining = *retained,
        "research source index progress"
    );
    let calendar = research_calendar(&day_sources, &outcomes, &outcome_calendars, request)?;
    retain(&calendar, retained)?;
    let mut result = ResearchSourceIndex {
        histories: views,
        capabilities,
        day_sources,
        candidates,
        lineage,
        outcomes,
        outcome_calendars,
        calendar,
        counts,
        content_hash: "0".repeat(64),
    };
    result.content_hash = result.fingerprint(request)?;
    result.validate(request, build)?;
    Ok(result)
}

fn merge_lineage(
    lineage: ResearchLineageInventory,
    snapshots: &mut BTreeMap<String, EpisodeSnapshot>,
    physical: &mut BTreeMap<ResearchSnapshotReference, ResearchLineageSource>,
    retained: &mut usize,
) -> Result<()> {
    for snapshot in lineage.snapshots {
        if let Some(previous) = snapshots.get(&snapshot.snapshot_id) {
            if content_hash(previous)? != content_hash(&snapshot)? {
                return Err(conflict("research_index_snapshot_alias").into());
            }
        } else {
            retain(&snapshot, retained)?;
            snapshots.insert(snapshot.snapshot_id.clone(), snapshot);
        }
    }
    for source in lineage.sources {
        if let Some(previous) = physical.get(&source.reference) {
            if content_hash(previous)? != content_hash(&source)? {
                return Err(conflict("research_index_physical_alias").into());
            }
        } else {
            retain(&source, retained)?;
            physical.insert(source.reference.clone(), source);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::episode_contract::{
        EpisodeRules, EpisodeTransition,
        tests::{context, observation},
    };

    #[test]
    fn research_index_retains_shared_snapshots_once_but_every_physical_alias_spends_the_same_budget()
     {
        let node = EpisodeSnapshot::new(
            context(1, 0),
            observation("synthetic shared ancestor", &["000001.SZ"]),
            EpisodeTransition::Started,
            vec![],
            &EpisodeRules::baseline(),
        )
        .unwrap();
        let source = ResearchLineageSource {
            reference: ResearchSnapshotReference {
                run_id: uuid::Uuid::from_u128(1),
                snapshot_id: node.snapshot_id.clone(),
            },
            run_hash: content_hash(&"synthetic sealed run").unwrap(),
            snapshot_hash: content_hash(&node).unwrap(),
            parents: vec![],
        };
        let original = ResearchLineageInventory {
            snapshots: vec![node.clone()],
            sources: vec![source.clone()],
            content_hash: "0".repeat(64),
        };
        let node_bytes = serde_json::to_vec(&node).unwrap().len();
        let source_bytes = serde_json::to_vec(&source).unwrap().len();
        let mut remaining = node_bytes + source_bytes;
        let mut nodes = BTreeMap::new();
        let mut sources = BTreeMap::new();
        merge_lineage(original.clone(), &mut nodes, &mut sources, &mut remaining).unwrap();
        assert_eq!(remaining, 0);
        merge_lineage(original.clone(), &mut nodes, &mut sources, &mut remaining).unwrap();
        assert_eq!((nodes.len(), sources.len(), remaining), (1, 1, 0));
        let mut alias = original.clone();
        alias.sources[0].reference.run_id = uuid::Uuid::from_u128(2);
        assert!(merge_lineage(alias.clone(), &mut nodes, &mut sources, &mut remaining).is_err());
        let mut allowance = serde_json::to_vec(&alias.sources[0]).unwrap().len();
        merge_lineage(alias, &mut nodes, &mut sources, &mut allowance).unwrap();
        assert_eq!((nodes.len(), sources.len(), allowance), (1, 2, 0));
        let mut changed = original.clone();
        changed.sources[0].run_hash = "f".repeat(64);
        assert!(merge_lineage(changed, &mut nodes, &mut sources, &mut remaining).is_err());
        let mut changed = original.clone();
        changed.snapshots[0].observation.omitted_name_hints += 1;
        assert!(merge_lineage(changed, &mut nodes, &mut sources, &mut remaining).is_err());
        let mut insufficient = node_bytes + source_bytes - 1;
        assert!(
            merge_lineage(
                original,
                &mut BTreeMap::new(),
                &mut BTreeMap::new(),
                &mut insufficient
            )
            .is_err()
        );
    }
}
