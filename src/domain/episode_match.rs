//! Exact member overlap and visible event evidence. No prices or future outcomes.
use super::{
    episode_contract::*,
    episode_inputs::EpisodeInputs,
    error::{DomainError, Result},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeEdge {
    pub current_theme_id: String,
    pub previous_episode_id: String,
    pub previous_snapshot_id: String,
    pub expired: bool,
    pub evidence: EpisodeMatchEvidence,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EpisodeMatches {
    pub edges: Vec<EpisodeEdge>,
    pub candidate_pairs: usize,
    pub match_operations: usize,
}

#[derive(Default)]
struct Accumulated {
    common: usize,
    same_origin: bool,
    relations: BTreeSet<String>,
}

struct MatchBudget {
    pairs: usize,
    operations: usize,
    relation_bytes: usize,
    max_pairs: usize,
    max_operations: usize,
    max_edges: usize,
    max_output_bytes: usize,
}

impl MatchBudget {
    fn new(rules: &EpisodeRules) -> Self {
        Self {
            pairs: 0,
            operations: 0,
            relation_bytes: 0,
            max_pairs: rules.max_candidate_pairs,
            max_operations: rules.max_match_operations,
            max_edges: rules.max_edges,
            max_output_bytes: rules.max_output_bytes,
        }
    }

    fn touch<'a>(
        &mut self,
        candidates: &'a mut BTreeMap<usize, Accumulated>,
        parent: usize,
        cancel: &mut impl FnMut() -> bool,
    ) -> Result<&'a mut Accumulated> {
        if self.operations >= self.max_operations {
            return Err(capacity("episode_match_operations"));
        }
        self.operations += 1;
        if self.operations.is_multiple_of(4096) {
            check_cancel(cancel)?;
        }
        match candidates.entry(parent) {
            std::collections::btree_map::Entry::Vacant(entry) => {
                if self.pairs >= self.max_pairs {
                    return Err(capacity("episode_candidate_pairs"));
                }
                self.pairs += 1;
                Ok(entry.insert(Accumulated::default()))
            }
            std::collections::btree_map::Entry::Occupied(entry) => Ok(entry.into_mut()),
        }
    }

    fn add_relation(
        &mut self,
        candidates: &mut BTreeMap<usize, Accumulated>,
        parent: usize,
        relation_id: &str,
        cancel: &mut impl FnMut() -> bool,
    ) -> Result<()> {
        let value = self.touch(candidates, parent, cancel)?;
        if value.relations.contains(relation_id) {
            return Ok(());
        }
        // Each quoted SHA-256 identity survives in matching output. Exclude
        // separators, other fields and later copies to keep this a lower bound.
        let relation_bytes = self
            .relation_bytes
            .checked_add(relation_id.len() + 2)
            .ok_or_else(|| capacity("episode_output_bytes"))?;
        if relation_bytes > self.max_output_bytes {
            return Err(capacity("episode_output_bytes"));
        }
        self.relation_bytes = relation_bytes;
        value.relations.insert(relation_id.to_string());
        Ok(())
    }
}

fn check_cancel(cancel: &mut impl FnMut() -> bool) -> Result<()> {
    if cancel() {
        return Err(DomainError::new(
            "cancelled",
            "episode_match",
            "episode matching was cancelled",
        ));
    }
    Ok(())
}

pub fn match_episodes(
    input: &EpisodeInputs,
    mut cancel: impl FnMut() -> bool,
) -> Result<EpisodeMatches> {
    input.validate()?;
    match_with_budget(input, MatchBudget::new(&input.rules), &mut cancel)
}

fn match_with_budget(
    input: &EpisodeInputs,
    mut budget: MatchBudget,
    cancel: &mut impl FnMut() -> bool,
) -> Result<EpisodeMatches> {
    check_cancel(cancel)?;
    let mut previous = input
        .previous
        .iter()
        .map(|p| (false, p))
        .chain(input.restart_candidates.iter().map(|p| (true, p)))
        .collect::<Vec<_>>();
    previous.sort_by(|a, b| a.1.snapshot.episode_id.cmp(&b.1.snapshot.episode_id));
    let mut members = BTreeMap::<&str, Vec<usize>>::new();
    let mut origins = BTreeMap::<String, Vec<usize>>::new();
    let mut events = BTreeMap::<&str, Vec<usize>>::new();
    for (i, (_, prior)) in previous.iter().enumerate() {
        let obs = &prior.snapshot.observation;
        for member in &obs.members {
            members.entry(member).or_default().push(i);
        }
        origins.entry(obs.theme_id()?).or_default().push(i);
        if let Some(event) = obs.event_id() {
            events.entry(event).or_default().push(i);
        }
    }
    let mut relations = BTreeMap::<&str, Vec<(&str, String)>>::new();
    for relation in &input.event_relations {
        if relation.relation.kind == "refutes" {
            continue;
        }
        let from = relation.relation.from_event.as_str();
        let to = relation.relation.to_event.as_str();
        let id = relation.identity()?;
        relations.entry(from).or_default().push((to, id.clone()));
        relations.entry(to).or_default().push((from, id));
    }
    let mut current = input
        .observations
        .iter()
        .map(|o| Ok((o.theme_id()?, o)))
        .collect::<Result<Vec<_>>>()?;
    current.sort_by(|a, b| a.0.cmp(&b.0));
    let mut edges = Vec::new();
    for (theme, observation) in current {
        check_cancel(cancel)?;
        let mut candidates = BTreeMap::<usize, Accumulated>::new();
        if let Some(indices) = origins.get(&theme) {
            for &parent in indices {
                budget.touch(&mut candidates, parent, cancel)?.same_origin = true;
            }
        }
        for member in &observation.members {
            if let Some(indices) = members.get(member.as_str()) {
                for &parent in indices {
                    budget.touch(&mut candidates, parent, cancel)?.common += 1;
                }
            }
        }
        if let Some(event) = observation.event_id()
            && let Some(related) = relations.get(event)
        {
            for (other, relation_id) in related {
                if let Some(indices) = events.get(other) {
                    for &parent in indices {
                        budget.add_relation(&mut candidates, parent, relation_id, cancel)?;
                    }
                }
            }
        }
        for (parent, value) in candidates {
            let (expired, previous) = previous[parent];
            let union = observation.members.len() + previous.snapshot.observation.members.len()
                - value.common;
            let enough_overlap = value.common >= input.rules.minimum_common_members
                && value.common * input.rules.overlap_denominator
                    >= union * input.rules.overlap_numerator;
            if !value.same_origin && value.relations.is_empty() && !enough_overlap {
                continue;
            }
            if edges.len() >= budget.max_edges {
                return Err(capacity("episode_edges"));
            }
            let evidence = EpisodeMatchEvidence {
                common_members: value.common,
                union_members: union,
                same_origin: value.same_origin,
                event_relation_ids: value.relations.into_iter().collect(),
            };
            evidence.validate(&input.rules)?;
            edges.push(EpisodeEdge {
                current_theme_id: theme.clone(),
                previous_episode_id: previous.snapshot.episode_id.clone(),
                previous_snapshot_id: previous.snapshot.snapshot_id.clone(),
                expired,
                evidence,
            });
        }
    }
    check_cancel(cancel)?;
    Ok(EpisodeMatches {
        edges,
        candidate_pairs: budget.pairs,
        match_operations: budget.operations,
    })
}

#[cfg(test)]
pub(crate) mod tests;
