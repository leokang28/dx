//! Immutable post-close episode inputs. Discovery identity is not membership proof.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    record::Provenance,
    source_read::exchange_for_code,
    theme_evidence::ThemeOrigin,
    time::{Mode, validate_timestamp},
};
use chrono::{DateTime, NaiveDate, Timelike, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const EPISODE_VERSION: &str = "m3-episode-v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeRules {
    pub version: String,
    pub minimum_common_members: usize,
    pub overlap_numerator: usize,
    pub overlap_denominator: usize,
    pub max_inactive_sessions: u32,
    pub max_observations: usize,
    pub max_members: usize,
    pub max_member_references: usize,
    pub max_previous: usize,
    pub max_restart_candidates: usize,
    pub max_candidate_pairs: usize,
    pub max_match_operations: usize,
    pub max_edges: usize,
    pub max_event_relations: usize,
    pub max_input_bytes: usize,
    pub max_output_bytes: usize,
}

impl EpisodeRules {
    pub fn baseline() -> Self {
        Self {
            version: EPISODE_VERSION.into(),
            minimum_common_members: 3,
            overlap_numerator: 1,
            overlap_denominator: 2,
            max_inactive_sessions: 3,
            max_observations: 21024,
            max_members: 10000,
            max_member_references: 100000,
            max_previous: 21024,
            max_restart_candidates: 21024,
            max_candidate_pairs: 2000000,
            max_match_operations: 20000000,
            max_edges: 100000,
            max_event_relations: 100000,
            max_input_bytes: 128 * 1024 * 1024,
            max_output_bytes: 64 * 1024 * 1024,
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self != &Self::baseline() {
            return Err(DomainError::invalid(
                "episode_rules",
                "registered episode rules required; changes need a new version",
            ));
        }
        Ok(())
    }

    pub fn content_hash(&self) -> Result<String> {
        self.validate()?;
        content_hash(self)
    }
}

pub(crate) fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|v| v.is_ascii_digit() || (b'a'..=b'f').contains(&v))
}

pub(crate) fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "episode identity, frozen input or temporal context differs",
    )
}

pub(crate) fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "episode input or output exceeds the registered budget",
    )
}

fn sorted_unique(values: &[String]) -> bool {
    values.windows(2).all(|w| w[0] < w[1])
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeContext {
    pub chain_id: String,
    pub previous_run_hash: Option<String>,
    pub source_run_id: Uuid,
    pub source_hash: String,
    pub input_manifest_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub session_date: NaiveDate,
    /// Increases by one per committed exchange session, verified against the frozen calendar.
    pub sequence: u32,
    /// Compatible extraction, market, return and calendar policies, not moving input windows.
    pub policy_hash: String,
    pub build_fingerprint: String,
}

impl EpisodeContext {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.as_of, "as_of")?;
        let local = self.as_of.with_timezone(&chrono_tz::Asia::Shanghai);
        if !digest(&self.chain_id)
            || !digest(&self.source_hash)
            || !digest(&self.policy_hash)
            || !digest(&self.build_fingerprint)
            || self.source_run_id.is_nil()
            || self.input_manifest_id.is_nil()
            || self.previous_run_hash.as_ref().is_some_and(|v| !digest(v))
            || (self.sequence == 0) != self.previous_run_hash.is_none()
        {
            return Err(DomainError::invalid(
                "episode_context",
                "explicit chain, source, policy and predecessor required",
            ));
        }
        if self.mode != Mode::Exploratory {
            return Err(DomainError::new(
                "capability_missing",
                "mode",
                "M1/M2-derived episodes currently support exploratory only",
            ));
        }
        if local.date_naive() != self.session_date || local.hour() < 15 {
            return Err(DomainError::invalid(
                "episode_session",
                "analysis must be at or after session close on the declared Shanghai date",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeObservation {
    pub origin: ThemeOrigin,
    pub source_observation_ids: Vec<String>,
    pub members: Vec<String>,
    pub omitted_name_hints: usize,
    pub provenance: Provenance,
}

impl EpisodeObservation {
    pub fn new(
        origin: ThemeOrigin,
        mut source_observation_ids: Vec<String>,
        mut members: Vec<String>,
        omitted_name_hints: usize,
        provenance: Provenance,
    ) -> Result<Self> {
        source_observation_ids.sort();
        members.sort();
        let result = Self {
            origin,
            source_observation_ids,
            members,
            omitted_name_hints,
            provenance,
        };
        result.validate(&EpisodeRules::baseline())?;
        Ok(result)
    }

    pub fn validate(&self, rules: &EpisodeRules) -> Result<()> {
        self.origin.validate()?;
        if self.source_observation_ids.len() > rules.max_observations
            || self.members.len() > rules.max_members
            || self.omitted_name_hints > rules.max_member_references
        {
            return Err(capacity("episode_observation"));
        }
        if self.source_observation_ids.is_empty()
            || self.source_observation_ids.iter().any(|v| !digest(v))
            || !sorted_unique(&self.source_observation_ids)
            || !sorted_unique(&self.members)
        {
            return Err(DomainError::invalid(
                "episode_observation",
                "nonempty evidence references and sorted unique semantic sets required",
            ));
        }
        for security in &self.members {
            let code = if self.provenance == Provenance::Synthetic {
                security.strip_prefix("TEST.").ok_or_else(|| {
                    DomainError::invalid(
                        "episode_member",
                        "synthetic members require TEST namespace",
                    )
                })?
            } else {
                security
            };
            exchange_for_code(code)?;
        }
        Ok(())
    }

    pub fn theme_id(&self) -> Result<String> {
        self.origin.theme_id()
    }

    pub fn event_id(&self) -> Option<&str> {
        match &self.origin {
            ThemeOrigin::NewsEvent { event_id } => Some(event_id),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeTransition {
    Started,
    Continued,
    Split,
    Merged,
    Restructured,
    Restarted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeMatchEvidence {
    pub common_members: usize,
    pub union_members: usize,
    pub same_origin: bool,
    pub event_relation_ids: Vec<String>,
}

impl EpisodeMatchEvidence {
    pub fn validate(&self, rules: &EpisodeRules) -> Result<()> {
        if self.common_members > rules.max_members
            || self.common_members > self.union_members
            || self.union_members > 2 * rules.max_members
            || self.event_relation_ids.len() > rules.max_event_relations
            || !sorted_unique(&self.event_relation_ids)
            || self.event_relation_ids.iter().any(|v| !digest(v))
        {
            return Err(conflict("episode_match_evidence"));
        }
        let overlap = self.common_members >= rules.minimum_common_members
            && self.common_members * rules.overlap_denominator
                >= self.union_members * rules.overlap_numerator;
        if !self.same_origin && self.event_relation_ids.is_empty() && !overlap {
            return Err(conflict("episode_match_threshold"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeParent {
    pub episode_id: String,
    pub snapshot_id: String,
    pub evidence: EpisodeMatchEvidence,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodeSnapshot {
    pub snapshot_id: String,
    pub episode_id: String,
    pub context: EpisodeContext,
    pub rule_hash: String,
    pub observation: EpisodeObservation,
    pub transition: EpisodeTransition,
    /// Direct matching parents. Connected-component membership is recorded separately on output.
    pub parents: Vec<EpisodeParent>,
}

impl EpisodeSnapshot {
    pub fn new(
        context: EpisodeContext,
        observation: EpisodeObservation,
        transition: EpisodeTransition,
        mut parents: Vec<EpisodeParent>,
        rules: &EpisodeRules,
    ) -> Result<Self> {
        parents.sort_by(|a, b| a.episode_id.cmp(&b.episode_id));
        let mut result = Self {
            snapshot_id: String::new(),
            episode_id: String::new(),
            context,
            rule_hash: rules.content_hash()?,
            observation,
            transition,
            parents,
        };
        result.episode_id = result.expected_episode_id()?;
        result.snapshot_id = result.fingerprint()?;
        result.validate(rules)?;
        Ok(result)
    }

    fn expected_episode_id(&self) -> Result<String> {
        if self.transition == EpisodeTransition::Continued {
            return self
                .parents
                .first()
                .map(|p| p.episode_id.clone())
                .ok_or_else(|| conflict("episode_parent"));
        }
        content_hash(&(
            "episode-v1",
            &self.context,
            &self.rule_hash,
            self.observation.theme_id()?,
        ))
    }

    fn fingerprint(&self) -> Result<String> {
        content_hash(&(
            "episode-snapshot-v1",
            &self.episode_id,
            &self.context,
            &self.rule_hash,
            &self.observation,
            self.transition,
            &self.parents,
        ))
    }

    pub fn validate(&self, rules: &EpisodeRules) -> Result<()> {
        self.context.validate()?;
        self.observation.validate(rules)?;
        if self.rule_hash != rules.content_hash()?
            || !digest(&self.episode_id)
            || self.parents.len() > rules.max_previous + rules.max_restart_candidates
            || self
                .parents
                .windows(2)
                .any(|w| w[0].episode_id >= w[1].episode_id)
        {
            return Err(conflict("episode_snapshot"));
        }
        let count_valid = match self.transition {
            EpisodeTransition::Started => self.parents.is_empty(),
            EpisodeTransition::Continued | EpisodeTransition::Split => self.parents.len() == 1,
            EpisodeTransition::Merged => self.parents.len() >= 2,
            EpisodeTransition::Restructured | EpisodeTransition::Restarted => {
                !self.parents.is_empty()
            }
        };
        if !count_valid {
            return Err(conflict("episode_parent_count"));
        }
        for parent in &self.parents {
            if !digest(&parent.episode_id)
                || !digest(&parent.snapshot_id)
                || (parent.episode_id == self.episode_id
                    && self.transition != EpisodeTransition::Continued)
            {
                return Err(conflict("episode_parent"));
            }
            parent.evidence.validate(rules)?;
        }
        if self.episode_id != self.expected_episode_id()?
            || self.snapshot_id != self.fingerprint()?
        {
            return Err(conflict("episode_hash"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodePrior {
    pub snapshot: EpisodeSnapshot,
    pub missing_sessions: u32,
    pub unknown_sessions: u32,
}

impl EpisodePrior {
    pub fn validate_for(&self, current: &EpisodeContext, rules: &EpisodeRules) -> Result<()> {
        current.validate()?;
        self.snapshot.validate(rules)?;
        let previous = &self.snapshot.context;
        if previous.chain_id != current.chain_id
            || previous.policy_hash != current.policy_hash
            || previous.build_fingerprint != current.build_fingerprint
            || previous.mode != current.mode
            || previous.sequence >= current.sequence
            || previous.as_of >= current.as_of
            || previous.session_date >= current.session_date
            || u64::from(self.missing_sessions) + u64::from(self.unknown_sessions)
                != u64::from(current.sequence - previous.sequence - 1)
        {
            return Err(conflict("episode_predecessor"));
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests;
