//! Verified inputs for one chronological episode step; no storage or future labels.
use super::{
    episode_contract::*,
    error::{DomainError, Result},
    news_result::EventRelationRequest,
    policy::content_hash,
    record::Provenance,
    theme_evidence::ThemeOrigin,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeCoverageStatus {
    Complete,
    Partial,
    Unavailable,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeCoverage {
    pub news: EpisodeCoverageStatus,
    pub market: EpisodeCoverageStatus,
    pub business: EpisodeCoverageStatus,
}

impl EpisodeCoverage {
    pub fn for_origin(&self, origin: &ThemeOrigin) -> EpisodeCoverageStatus {
        match origin {
            ThemeOrigin::NewsEvent { .. } => self.news,
            ThemeOrigin::MarketGroup { .. } => self.market,
            ThemeOrigin::BusinessTarget { .. } => self.business,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeEventRelation {
    pub relation: EventRelationRequest,
    pub provenance: Provenance,
}

impl EpisodeEventRelation {
    pub fn identity(&self) -> Result<String> {
        content_hash(&("episode-event-relation-v1", self))
    }

    pub fn validate_for(&self, context: &EpisodeContext) -> Result<()> {
        self.relation.validate()?;
        if !digest(&self.relation.from_event)
            || !digest(&self.relation.to_event)
            || self.relation.evidence_id.is_nil()
            || self.relation.known_at > context.as_of
            || self.relation.effective_at > context.as_of
        {
            return Err(conflict("episode_event_relation"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeInputs {
    pub context: EpisodeContext,
    pub rules: EpisodeRules,
    pub provenance: Provenance,
    pub observations: Vec<EpisodeObservation>,
    pub previous: Vec<EpisodePrior>,
    pub restart_candidates: Vec<EpisodePrior>,
    pub event_relations: Vec<EpisodeEventRelation>,
    pub coverage: EpisodeCoverage,
}

impl EpisodeInputs {
    pub fn content_hash(&self) -> Result<String> {
        self.validate()?;
        let observations = self
            .observations
            .iter()
            .map(|o| Ok((o.theme_id()?, o)))
            .collect::<Result<std::collections::BTreeMap<_, _>>>()?;
        let previous = self
            .previous
            .iter()
            .map(|p| (&p.snapshot.episode_id, p))
            .collect::<std::collections::BTreeMap<_, _>>();
        let restarts = self
            .restart_candidates
            .iter()
            .map(|p| (&p.snapshot.episode_id, p))
            .collect::<std::collections::BTreeMap<_, _>>();
        let relations = self
            .event_relations
            .iter()
            .map(|r| Ok((r.identity()?, r)))
            .collect::<Result<std::collections::BTreeMap<_, _>>>()?;
        content_hash(&(
            "episode-input-v1",
            &self.context,
            &self.rules,
            &self.provenance,
            &self.coverage,
            observations,
            previous,
            restarts,
            relations,
        ))
    }

    pub fn validate(&self) -> Result<()> {
        self.context.validate()?;
        self.rules.validate()?;
        let rules = &self.rules;
        if self.observations.len() > rules.max_observations
            || self.previous.len() > rules.max_previous
            || self.restart_candidates.len() > rules.max_restart_candidates
            || self.event_relations.len() > rules.max_event_relations
        {
            return Err(capacity("episode_input_rows"));
        }
        let references = self
            .observations
            .iter()
            .map(|o| o.members.len())
            .sum::<usize>()
            + self
                .previous
                .iter()
                .chain(&self.restart_candidates)
                .map(|p| p.snapshot.observation.members.len())
                .sum::<usize>();
        if references > rules.max_member_references {
            return Err(capacity("episode_member_references"));
        }
        let mut themes = BTreeSet::new();
        let mut source_ids = BTreeSet::new();
        for observation in &self.observations {
            observation.validate(rules)?;
            if observation.provenance != self.provenance
                || !themes.insert(observation.theme_id()?)
                || observation
                    .source_observation_ids
                    .iter()
                    .any(|id| !source_ids.insert(id))
            {
                return Err(conflict("episode_observation_set"));
            }
        }
        if source_ids.len() > rules.max_observations {
            return Err(capacity("episode_source_references"));
        }
        let mut episodes = BTreeSet::new();
        for (expired, prior) in self
            .previous
            .iter()
            .map(|p| (false, p))
            .chain(self.restart_candidates.iter().map(|p| (true, p)))
        {
            prior.validate_for(&self.context, rules)?;
            if prior.snapshot.observation.provenance != self.provenance
                || !episodes.insert(&prior.snapshot.episode_id)
                || expired != (prior.missing_sessions > rules.max_inactive_sessions)
            {
                return Err(conflict("episode_prior_set"));
            }
        }
        let mut relations = BTreeSet::new();
        for relation in &self.event_relations {
            relation.validate_for(&self.context)?;
            if relation.provenance != self.provenance || !relations.insert(relation.identity()?) {
                return Err(conflict("episode_relation_set"));
            }
        }
        if serde_json::to_vec(self)
            .map_err(|_| DomainError::invalid("episode_input", "cannot encode input"))?
            .len()
            > rules.max_input_bytes
        {
            return Err(capacity("episode_input_bytes"));
        }
        Ok(())
    }
}
