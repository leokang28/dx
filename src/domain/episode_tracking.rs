//! Append-only episode lineage from exact bipartite matching components.
use super::{
    episode_contract::*,
    episode_inputs::{EpisodeCoverageStatus, EpisodeInputs},
    episode_match::{EpisodeEdge, EpisodeMatches, match_episodes},
    error::{DomainError, Result},
    policy::content_hash,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeComponent {
    pub component_id: String,
    pub transition: EpisodeTransition,
    pub previous_episode_ids: Vec<String>,
    pub current_theme_ids: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeAbsence {
    pub episode_id: String,
    pub last_snapshot_id: String,
    pub missing_sessions: u32,
    pub unknown_sessions: u32,
    pub coverage: EpisodeCoverageStatus,
    pub continuation_expired: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EpisodeStep {
    pub context: EpisodeContext,
    pub input_hash: String,
    pub rule_hash: String,
    pub snapshots: Vec<EpisodeSnapshot>,
    pub components: Vec<EpisodeComponent>,
    /// Structural replacement only; absence expiry is not a market-state conclusion.
    pub replaced_episode_ids: Vec<String>,
    pub absences: Vec<EpisodeAbsence>,
    pub matching: EpisodeMatches,
    pub content_hash: String,
}

impl EpisodeStep {
    pub fn fingerprint(&self) -> Result<String> {
        content_hash(&(
            "episode-step-v1",
            &self.context,
            &self.input_hash,
            &self.rule_hash,
            &self.snapshots,
            &self.components,
            &self.replaced_episode_ids,
            &self.absences,
            &self.matching,
        ))
    }
}

pub fn track_episodes(
    input: &EpisodeInputs,
    mut cancel: impl FnMut() -> bool,
) -> Result<EpisodeStep> {
    let input_hash = input.content_hash()?;
    let matching = match_episodes(input, &mut cancel)?;
    let observations = input
        .observations
        .iter()
        .map(|o| Ok((o.theme_id()?, o)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let mut by_current = BTreeMap::<&str, Vec<&EpisodeEdge>>::new();
    let mut by_parent = BTreeMap::<&str, BTreeSet<&str>>::new();
    let mut restarts = BTreeMap::<&str, Vec<&EpisodeEdge>>::new();
    for edge in &matching.edges {
        if edge.expired {
            restarts
                .entry(&edge.current_theme_id)
                .or_default()
                .push(edge);
        } else {
            by_current
                .entry(&edge.current_theme_id)
                .or_default()
                .push(edge);
            by_parent
                .entry(&edge.previous_episode_id)
                .or_default()
                .insert(&edge.current_theme_id);
        }
    }
    let mut visited = BTreeSet::new();
    let mut components = Vec::new();
    let mut snapshots = Vec::new();
    let mut replaced = BTreeSet::new();
    for root in observations.keys() {
        if visited.contains(root.as_str()) {
            continue;
        }
        if cancel() {
            return Err(DomainError::new(
                "cancelled",
                "episode_tracking",
                "episode tracking was cancelled",
            ));
        }
        let mut currents = BTreeSet::new();
        let mut parents = BTreeSet::new();
        let mut queue = VecDeque::from([root.as_str()]);
        while let Some(current) = queue.pop_front() {
            if !currents.insert(current) {
                continue;
            }
            visited.insert(current);
            if let Some(edges) = by_current.get(current) {
                for edge in edges {
                    let parent = edge.previous_episode_id.as_str();
                    if parents.insert(parent) {
                        queue.extend(by_parent[parent].iter().copied());
                    }
                }
            }
        }
        let transition = match (parents.len(), currents.len()) {
            (0, _) if restarts.contains_key(root.as_str()) => EpisodeTransition::Restarted,
            (0, _) => EpisodeTransition::Started,
            (1, 1) => EpisodeTransition::Continued,
            (1, _) => EpisodeTransition::Split,
            (_, 1) => EpisodeTransition::Merged,
            _ => EpisodeTransition::Restructured,
        };
        if transition == EpisodeTransition::Restarted {
            parents.extend(
                restarts[root.as_str()]
                    .iter()
                    .map(|e| e.previous_episode_id.as_str()),
            );
        }
        if matches!(
            transition,
            EpisodeTransition::Split | EpisodeTransition::Merged | EpisodeTransition::Restructured
        ) {
            replaced.extend(parents.iter().map(|id| (*id).to_string()));
        }
        for current in &currents {
            let edges = if transition == EpisodeTransition::Restarted {
                restarts.get(current)
            } else {
                by_current.get(current)
            };
            let direct_parents = edges
                .into_iter()
                .flatten()
                .map(|e| EpisodeParent {
                    episode_id: e.previous_episode_id.clone(),
                    snapshot_id: e.previous_snapshot_id.clone(),
                    evidence: e.evidence.clone(),
                })
                .collect();
            snapshots.push(EpisodeSnapshot::new(
                input.context.clone(),
                observations[*current].clone(),
                transition,
                direct_parents,
                &input.rules,
            )?);
        }
        let previous_episode_ids = parents.into_iter().map(str::to_string).collect::<Vec<_>>();
        let current_theme_ids = currents.into_iter().map(str::to_string).collect::<Vec<_>>();
        let component_id = content_hash(&(
            "episode-component-v1",
            &input.context,
            transition,
            &previous_episode_ids,
            &current_theme_ids,
        ))?;
        components.push(EpisodeComponent {
            component_id,
            transition,
            previous_episode_ids,
            current_theme_ids,
        });
    }
    snapshots.sort_by(|a, b| a.snapshot_id.cmp(&b.snapshot_id));
    components.sort_by(|a, b| a.component_id.cmp(&b.component_id));
    let matched = matching
        .edges
        .iter()
        .filter(|e| !e.expired)
        .map(|e| e.previous_episode_id.as_str())
        .collect::<BTreeSet<_>>();
    let mut absences = Vec::new();
    for prior in &input.previous {
        if matched.contains(prior.snapshot.episode_id.as_str()) {
            continue;
        }
        let coverage = input
            .coverage
            .for_origin(&prior.snapshot.observation.origin);
        let complete = coverage == EpisodeCoverageStatus::Complete;
        let missing_sessions = prior
            .missing_sessions
            .checked_add(u32::from(complete))
            .ok_or_else(|| conflict("episode_missing_sessions"))?;
        let unknown_sessions = prior
            .unknown_sessions
            .checked_add(u32::from(!complete))
            .ok_or_else(|| conflict("episode_unknown_sessions"))?;
        absences.push(EpisodeAbsence {
            episode_id: prior.snapshot.episode_id.clone(),
            last_snapshot_id: prior.snapshot.snapshot_id.clone(),
            missing_sessions,
            unknown_sessions,
            coverage,
            continuation_expired: missing_sessions > input.rules.max_inactive_sessions,
        });
    }
    absences.sort_by(|a, b| a.episode_id.cmp(&b.episode_id));
    let mut result = EpisodeStep {
        context: input.context.clone(),
        input_hash,
        rule_hash: input.rules.content_hash()?,
        snapshots,
        components,
        replaced_episode_ids: replaced.into_iter().collect(),
        absences,
        matching,
        // Reserve the exact final digest width for the pre-hash size check.
        content_hash: "0".repeat(64),
    };
    check_output_bytes(&result, input.rules.max_output_bytes)?;
    result.content_hash = result.fingerprint()?;
    Ok(result)
}

// Count compact JSON without allocating another full result or a canonical hash
// tree. Stop serializing at the boundary, before content_hash performs those copies.
fn check_output_bytes(value: &impl Serialize, limit: usize) -> Result<()> {
    struct Budget {
        remaining: usize,
        exceeded: bool,
    }
    impl std::io::Write for Budget {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            let Some(remaining) = self.remaining.checked_sub(bytes.len()) else {
                self.exceeded = true;
                return Err(std::io::ErrorKind::WriteZero.into());
            };
            self.remaining = remaining;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut budget = Budget {
        remaining: limit,
        exceeded: false,
    };
    if serde_json::to_writer(&mut budget, value).is_err() {
        return Err(if budget.exceeded {
            capacity("episode_output_bytes")
        } else {
            DomainError::invalid("episode_output", "cannot encode output")
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
