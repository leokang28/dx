//! Causal state work from complete episode output and fixed, persisted windows.
use super::{
    episode_contract::{EpisodeRules, EpisodeTransition, digest},
    episode_inputs::EpisodeCoverageStatus,
    episode_tracking::EpisodeStep,
    error::{DomainError, Result},
    history_request::HistoryRunRequest,
    policy::content_hash,
    state_inputs::bounded_encoding,
    state_request::{StatePreviousRequest, StateRunRequest, StateSourceRequest},
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "history state plan differs from its frozen context",
    )
}
fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "complete history state work exceeds its registered capacity",
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryRetirementReason {
    ContinuationExpired,
    StructurallyReplaced,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryRetirement {
    pub episode_id: String,
    pub reason: HistoryRetirementReason,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryStateTarget {
    pub episode_id: String,
    /// Current snapshot for observations, last snapshot for absences.
    pub snapshot_id: String,
    /// Missing coverage remains unknown, rather than becoming a negative candidate.
    pub candidate: Option<bool>,
    pub retired: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryStateTargets {
    pub targets: Vec<HistoryStateTarget>,
    /// Structural replacement retires an identity without inventing a current candidate.
    pub retirements: Vec<HistoryRetirement>,
}

/// `expected_observations` is the sealed M2 observation count, before theme grouping.
pub fn state_targets(
    step: &EpisodeStep,
    expected_observations: usize,
    rules: &EpisodeRules,
) -> Result<HistoryStateTargets> {
    rules.validate()?;
    if expected_observations > rules.max_observations
        || step.snapshots.len() > rules.max_observations
        || step.absences.len() > rules.max_previous
        || step.replaced_episode_ids.len() > rules.max_previous
        || step.components.len() > step.snapshots.len()
        || step.matching.edges.len() > rules.max_edges
        || step.matching.candidate_pairs > rules.max_candidate_pairs
        || step.matching.match_operations > rules.max_match_operations
    {
        return Err(capacity("history_state_targets"));
    }
    bounded_encoding(step, rules.max_output_bytes)
        .map_err(|_| capacity("history_episode_bytes"))?;
    step.context.validate()?;
    if !digest(&step.input_hash)
        || step.rule_hash != rules.content_hash()?
        || step.content_hash != step.fingerprint()?
    {
        return Err(conflict("history_episode_hash"));
    }
    let context_hash = content_hash(&step.context)?;
    let mut targets = BTreeMap::new();
    let mut snapshot_ids = BTreeSet::new();
    let mut observations = BTreeSet::new();
    let mut themes = BTreeMap::new();
    let mut active_parents = BTreeSet::new();
    let mut replaced = BTreeSet::new();
    for snapshot in &step.snapshots {
        snapshot.validate(rules)?;
        if content_hash(&snapshot.context)? != context_hash
            || !snapshot_ids.insert(snapshot.snapshot_id.as_str())
            || themes
                .insert(snapshot.observation.theme_id()?, snapshot)
                .is_some()
        {
            return Err(conflict("history_episode_snapshot"));
        }
        for id in &snapshot.observation.source_observation_ids {
            if !observations.insert(id.as_str()) {
                return Err(conflict("history_episode_observations"));
            }
            if observations.len() > rules.max_observations {
                return Err(capacity("history_episode_observations"));
            }
        }
        for parent in &snapshot.parents {
            if snapshot.transition != EpisodeTransition::Restarted {
                active_parents.insert(parent.episode_id.as_str());
            }
            if matches!(
                snapshot.transition,
                EpisodeTransition::Split
                    | EpisodeTransition::Merged
                    | EpisodeTransition::Restructured
            ) {
                replaced.insert(parent.episode_id.as_str());
            }
        }
        let target = HistoryStateTarget {
            episode_id: snapshot.episode_id.clone(),
            snapshot_id: snapshot.snapshot_id.clone(),
            candidate: Some(true),
            retired: false,
        };
        if targets.insert(target.episode_id.clone(), target).is_some() {
            return Err(conflict("history_episode_duplicate"));
        }
    }
    if observations.len() != expected_observations {
        return Err(conflict("history_episode_observations"));
    }
    // Components must partition the complete current themes, including unmapped themes.
    let mut component_ids = BTreeSet::new();
    let mut component_themes = BTreeSet::new();
    for component in &step.components {
        let expected = content_hash(&(
            "episode-component-v1",
            &step.context,
            component.transition,
            &component.previous_episode_ids,
            &component.current_theme_ids,
        ))?;
        if component.component_id != expected
            || !component_ids.insert(component.component_id.as_str())
            || component.current_theme_ids.is_empty()
            || component.current_theme_ids.windows(2).any(|w| w[0] >= w[1])
            || component
                .previous_episode_ids
                .windows(2)
                .any(|w| w[0] >= w[1])
        {
            return Err(conflict("history_episode_components"));
        }
        let mut parents = BTreeSet::new();
        for theme in &component.current_theme_ids {
            let snapshot = themes
                .get(theme)
                .ok_or_else(|| conflict("history_episode_components"))?;
            if !component_themes.insert(theme.as_str())
                || snapshot.transition != component.transition
            {
                return Err(conflict("history_episode_components"));
            }
            parents.extend(snapshot.parents.iter().map(|p| p.episode_id.as_str()));
        }
        if parents
            != component
                .previous_episode_ids
                .iter()
                .map(String::as_str)
                .collect()
        {
            return Err(conflict("history_episode_components"));
        }
    }
    if component_themes.len() != themes.len() {
        return Err(conflict("history_episode_components"));
    }
    let declared_replaced: BTreeSet<_> = step
        .replaced_episode_ids
        .iter()
        .map(String::as_str)
        .collect();
    if declared_replaced.len() != step.replaced_episode_ids.len() || declared_replaced != replaced {
        return Err(conflict("history_episode_retirements"));
    }
    let mut retirements = BTreeMap::new();
    for id in replaced {
        if targets.contains_key(id) {
            return Err(conflict("history_episode_retirements"));
        }
        retirements.insert(id.to_owned(), HistoryRetirementReason::StructurallyReplaced);
    }
    for absence in &step.absences {
        let expired = absence.missing_sessions > rules.max_inactive_sessions;
        if !digest(&absence.episode_id)
            || !digest(&absence.last_snapshot_id)
            || absence.continuation_expired != expired
            || absence.missing_sessions > rules.max_inactive_sessions + 1
            || u64::from(absence.missing_sessions) + u64::from(absence.unknown_sessions) == 0
            || u64::from(absence.missing_sessions) + u64::from(absence.unknown_sessions)
                > u64::from(step.context.sequence)
            || (expired && absence.coverage != EpisodeCoverageStatus::Complete)
            || !snapshot_ids.insert(absence.last_snapshot_id.as_str())
            || !active_parents.insert(absence.episode_id.as_str())
        {
            return Err(conflict("history_episode_absence"));
        }
        let target = HistoryStateTarget {
            episode_id: absence.episode_id.clone(),
            snapshot_id: absence.last_snapshot_id.clone(),
            candidate: (absence.coverage == EpisodeCoverageStatus::Complete).then_some(false),
            retired: expired,
        };
        if targets.insert(target.episode_id.clone(), target).is_some() {
            return Err(conflict("history_episode_duplicate"));
        }
        if expired {
            retirements.insert(
                absence.episode_id.clone(),
                HistoryRetirementReason::ContinuationExpired,
            );
        }
    }
    if active_parents.len() > rules.max_previous {
        return Err(capacity("history_episode_previous"));
    }
    Ok(HistoryStateTargets {
        targets: targets.into_values().collect(),
        retirements: retirements
            .into_iter()
            .map(|(episode_id, reason)| HistoryRetirement { episode_id, reason })
            .collect(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryStateSnapshotRef {
    pub run_id: Uuid,
    pub snapshot_as_of: DateTime<Utc>,
    pub content_hash: String,
}

/// The application binds these references to actual sealed state rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryStateWindow {
    pub parent_id: Uuid,
    pub episode_id: String,
    pub first_day_index: usize,
    pub window_index: usize,
    pub window_start_index: usize,
    pub window_start: DateTime<Utc>,
    pub prior_member_run_id: Option<Uuid>,
    pub previous_snapshot: Option<HistoryStateSnapshotRef>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryStateProgress {
    pub window: HistoryStateWindow,
    pub day_index: usize,
    pub source_prefix_hash: String,
    pub last_sealed: Option<HistoryStateSnapshotRef>,
}

#[derive(Clone, Copy, Debug)]
pub struct HistoryStateCoordinate<'a> {
    pub parent_id: Uuid,
    pub episode_id: &'a str,
    pub day_index: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryStatePlan {
    pub window: HistoryStateWindow,
    pub day_index: usize,
    pub source_prefix_hash: String,
    pub request: StateRunRequest,
}

fn check_reference(reference: &HistoryStateSnapshotRef, as_of: DateTime<Utc>) -> Result<()> {
    validate_timestamp(reference.snapshot_as_of, "history_previous_as_of")?;
    if reference.run_id.is_nil()
        || !digest(&reference.content_hash)
        || reference.snapshot_as_of != as_of
    {
        return Err(conflict("history_state_previous"));
    }
    Ok(())
}

fn check_prior(
    request: &HistoryRunRequest,
    window_start: usize,
    prior: Option<Uuid>,
) -> Result<()> {
    if let Some(id) = prior
        && (id.is_nil()
            || !request.prior_member_run_ids.contains(&id)
                && !request.sources[..window_start]
                    .iter()
                    .any(|s| s.member_run_ids.contains(&id)))
    {
        return Err(conflict("history_state_prior"));
    }
    Ok(())
}

/// `sources` contains exactly the resolved range prefix through `coordinate.day_index`.
/// Source/member provenance and actual sealing are established by the application.
pub fn plan_state_prefix(
    history: &HistoryRunRequest,
    coordinate: HistoryStateCoordinate<'_>,
    sources: &[StateSourceRequest],
    previous: Option<&HistoryStateProgress>,
    selected_prior_member_id: Option<Uuid>,
) -> Result<HistoryStatePlan> {
    history.validate()?;
    let day = coordinate.day_index;
    if coordinate.parent_id.is_nil()
        || !digest(coordinate.episode_id)
        || day >= history.sources.len()
        || sources.len() != day + 1
    {
        return Err(conflict("history_state_coordinate"));
    }
    let mut source_ids = BTreeSet::new();
    for (source, selected) in sources.iter().zip(&history.sources) {
        if source.episode_run_id.is_nil()
            || !source_ids.insert(source.episode_run_id)
            || source.as_of != selected.as_of
            || source
                .member_run_id
                .is_some_and(|id| !selected.member_run_ids.contains(&id))
        {
            return Err(conflict("history_state_sources"));
        }
    }
    let maximum = history.state_rules.maximum_sessions;
    let window = if let Some(previous) = previous {
        let old = &previous.window;
        let expected_start = old
            .window_index
            .checked_mul(maximum)
            .and_then(|n| old.first_day_index.checked_add(n));
        if old.parent_id != coordinate.parent_id
            || old.episode_id != coordinate.episode_id
            || previous.day_index.checked_add(1) != Some(day)
            || expected_start != Some(old.window_start_index)
            || old.window_start_index > previous.day_index
            || previous.day_index - old.window_start_index >= maximum
            || old.window_start != history.sources[old.window_start_index].as_of
        {
            return Err(conflict("history_state_window"));
        }
        check_prior(history, old.window_start_index, old.prior_member_run_id)?;
        match (&old.previous_snapshot, old.window_index) {
            (None, 0) => {}
            (Some(reference), index) if index > 0 => {
                check_reference(reference, history.sources[old.window_start_index - 1].as_of)?;
            }
            _ => return Err(conflict("history_state_window_previous")),
        }
        let frozen_sources = &sources[old.window_start_index..day];
        if previous.source_prefix_hash != content_hash(&frozen_sources)? {
            return Err(conflict("history_state_frozen_sources"));
        }
        let sealed = previous
            .last_sealed
            .as_ref()
            .ok_or_else(|| conflict("history_state_last_sealed"))?;
        check_reference(sealed, history.sources[previous.day_index].as_of)?;
        if day - old.window_start_index == maximum {
            check_prior(history, day, selected_prior_member_id)?;
            HistoryStateWindow {
                parent_id: coordinate.parent_id,
                episode_id: coordinate.episode_id.to_owned(),
                first_day_index: old.first_day_index,
                window_index: old.window_index + 1,
                window_start_index: day,
                window_start: history.sources[day].as_of,
                prior_member_run_id: selected_prior_member_id,
                previous_snapshot: Some(sealed.clone()),
            }
        } else {
            // A later confirmation never changes this window's original pool.
            old.clone()
        }
    } else {
        check_prior(history, day, selected_prior_member_id)?;
        HistoryStateWindow {
            parent_id: coordinate.parent_id,
            episode_id: coordinate.episode_id.to_owned(),
            first_day_index: day,
            window_index: 0,
            window_start_index: day,
            window_start: history.sources[day].as_of,
            prior_member_run_id: selected_prior_member_id,
            previous_snapshot: None,
        }
    };
    let request = StateRunRequest {
        intent_key: content_hash(&(
            "history-state-intent-v1",
            coordinate.parent_id,
            coordinate.episode_id,
            window.window_index,
            window.window_start_index,
            day,
        ))?,
        episode_id: coordinate.episode_id.to_owned(),
        sources: sources[window.window_start_index..=day].to_vec(),
        prior_member_run_id: window.prior_member_run_id,
        previous: window
            .previous_snapshot
            .as_ref()
            .map(|reference| StatePreviousRequest {
                run_id: reference.run_id,
                snapshot_as_of: reference.snapshot_as_of,
            }),
        rules: history.state_rules.clone(),
        retry: history.retry.clone(),
    };
    request.validate()?;
    Ok(HistoryStatePlan {
        source_prefix_hash: content_hash(&request.sources)?,
        window,
        day_index: day,
        request,
    })
}

#[cfg(test)]
#[path = "history_state_plan_tests.rs"]
mod tests;
