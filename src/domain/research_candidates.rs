//! Complete discovery registration; membership in the declared population is separate.
use super::{
    episode_contract::{EpisodeRules, EpisodeSnapshot, digest},
    episode_tracking::EpisodeStep,
    error::{DomainError, Result},
    history_state_plan::state_targets,
    policy::content_hash,
    record::Provenance,
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
    theme_evidence::ThemeOrigin,
    time::validate_timestamp,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchCandidateSource {
    pub episode_run_id: Uuid,
    pub episode_hash: String,
    pub evidence_run_id: Uuid,
    pub evidence_hash: String,
    pub report_id: Uuid,
    pub report_hash: String,
    pub input_manifest_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub session_date: NaiveDate,
    pub projection_hash: String,
    /// Counts supplied by the independently verified sealed source inventory.
    pub raw_observation_count: usize,
    pub projected_observation_count: usize,
    pub provenance: Provenance,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchRawObservation {
    pub id: String,
    pub theme_id: String,
    pub origin: ThemeOrigin,
    /// Freeze verifies this hash against the actual sealed observation body.
    pub content_hash: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchDiscoveryPath {
    News,
    Market,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchCandidateExclusion {
    OriginOutsidePopulation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResearchRegistrationNote {
    NoMappedMembers,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchCandidate {
    pub sample_id: String,
    /// Retains original members, provenance and lineage without a second member pool.
    pub snapshot: EpisodeSnapshot,
    pub population_member: bool,
    /// Source discovery path, not an inferred B0--B6 detector decision.
    pub discovery_path: Option<ResearchDiscoveryPath>,
    pub exclusions: Vec<ResearchCandidateExclusion>,
    pub registration_notes: Vec<ResearchRegistrationNote>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchCandidateCounts {
    pub registered_samples: usize,
    pub population_samples: usize,
    pub excluded_samples: usize,
    pub raw_observations: usize,
    pub covered_raw_observations: usize,
    pub member_references: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchCandidateDay {
    pub source: ResearchCandidateSource,
    pub rule_hash: String,
    /// Stable complete index, including observations outside the declared population.
    pub raw_observations: Vec<ResearchRawObservation>,
    /// Stable sample-id order; every current snapshot is retained exactly once.
    pub samples: Vec<ResearchCandidate>,
    pub counts: ResearchCandidateCounts,
    pub content_hash: String,
}

// Identical wire fields, borrowing immutable bodies until all output budgets pass.
#[derive(Serialize)]
struct CandidateView<'a> {
    sample_id: String,
    snapshot: &'a EpisodeSnapshot,
    population_member: bool,
    discovery_path: Option<ResearchDiscoveryPath>,
    exclusions: Vec<ResearchCandidateExclusion>,
    registration_notes: Vec<ResearchRegistrationNote>,
}

#[derive(Serialize)]
struct DayView<'a> {
    source: &'a ResearchCandidateSource,
    rule_hash: &'a str,
    raw_observations: &'a [&'a ResearchRawObservation],
    samples: &'a [CandidateView<'a>],
    counts: &'a ResearchCandidateCounts,
    content_hash: &'a str,
}

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "research candidate inventory differs from the frozen source",
    )
}

fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "complete research registration exceeds the registered budget",
    )
}

fn check_bytes(value: &impl Serialize, limit: usize, field: &str) -> Result<()> {
    bounded_encoding(value, limit).map_err(|_| capacity(field))
}

impl ResearchCandidateDay {
    /// Integrity fingerprint only; external source existence is checked by freeze.
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        check_bytes(
            self,
            rules.maximum_frozen_bytes,
            "research_candidate_day_bytes",
        )?;
        content_hash(&(
            "research-candidate-day-v1",
            &self.source,
            &self.rule_hash,
            &self.raw_observations,
            &self.samples,
            &self.counts,
        ))
    }
}

/// The source adapter proves report/evidence linkage and raw body hashes. This
/// pure function proves exact inventory, projection, context and population shape.
pub fn register_day_candidates(
    source: &ResearchCandidateSource,
    raw: &[ResearchRawObservation],
    step: &EpisodeStep,
    rules: &ResearchRules,
) -> Result<ResearchCandidateDay> {
    rules.validate()?;
    let episode_rules = EpisodeRules::baseline();
    if source.raw_observation_count > episode_rules.max_observations
        || raw.len() > episode_rules.max_observations
        || source.projected_observation_count > episode_rules.max_observations
        || source.projected_observation_count > rules.maximum_samples
        || step.snapshots.len() > episode_rules.max_observations
        || step.snapshots.len() > rules.maximum_samples
    {
        return Err(capacity("research_candidate_count"));
    }
    check_bytes(
        &(source, raw, step),
        rules.maximum_frozen_bytes,
        "research_candidate_input_bytes",
    )?;
    // Bound each body before validating its canonical fingerprint or cloning it.
    for snapshot in &step.snapshots {
        check_bytes(
            snapshot,
            rules.maximum_sample_bytes,
            "research_sample_bytes",
        )?;
    }
    validate_timestamp(source.as_of, "research_candidate_as_of")?;
    if [
        source.episode_run_id,
        source.evidence_run_id,
        source.report_id,
        source.input_manifest_id,
    ]
    .iter()
    .any(Uuid::is_nil)
        || [
            &source.episode_hash,
            &source.evidence_hash,
            &source.report_hash,
            &source.projection_hash,
        ]
        .iter()
        .any(|value| !digest(value))
        || source.raw_observation_count != raw.len()
        || source.projected_observation_count != step.snapshots.len()
        || source.projected_observation_count > source.raw_observation_count
        || source.episode_hash != step.content_hash
        || source.evidence_run_id != step.context.source_run_id
        || source.evidence_hash != step.context.source_hash
        || source.input_manifest_id != step.context.input_manifest_id
        || source.as_of != step.context.as_of
        || source.session_date != step.context.session_date
    {
        return Err(conflict("research_candidate_source"));
    }
    // Includes all current snapshots, absence consistency and complete components;
    // absence targets are deliberately not copied into new trigger registrations.
    state_targets(step, source.raw_observation_count, &episode_rules)?;
    let mut by_id = BTreeMap::new();
    for observation in raw {
        observation.origin.validate()?;
        if !digest(&observation.id)
            || !digest(&observation.content_hash)
            || observation.theme_id != observation.origin.theme_id()?
            || by_id.insert(observation.id.as_str(), observation).is_some()
        {
            return Err(conflict("research_raw_observation"));
        }
    }
    let mut projection = BTreeMap::new();
    let mut covered = BTreeSet::new();
    let mut member_references = 0usize;
    for snapshot in &step.snapshots {
        let observation = &snapshot.observation;
        let theme_id = observation.theme_id()?;
        if observation.provenance != source.provenance
            || projection.insert(theme_id.clone(), observation).is_some()
        {
            return Err(conflict("research_candidate_projection"));
        }
        member_references = member_references
            .checked_add(observation.members.len())
            .ok_or_else(|| capacity("research_member_references"))?;
        if member_references > rules.maximum_member_references {
            return Err(capacity("research_member_references"));
        }
        for id in &observation.source_observation_ids {
            let original = by_id
                .get(id.as_str())
                .ok_or_else(|| conflict("research_raw_coverage"))?;
            if original.theme_id != theme_id
                || original.origin != observation.origin
                || !covered.insert(id.as_str())
            {
                return Err(conflict("research_raw_coverage"));
            }
        }
    }
    if covered.len() != by_id.len() || by_id.keys().any(|id| !covered.contains(id)) {
        return Err(conflict("research_raw_coverage"));
    }
    // Projection is ordered by theme_id, while EpisodeStep orders by snapshot_id.
    let projection: Vec<_> = projection.into_values().collect();
    if content_hash(&projection)? != source.projection_hash {
        return Err(conflict("research_candidate_projection"));
    }
    let rule_hash = rules.content_hash()?;
    let mut counts = ResearchCandidateCounts {
        registered_samples: step.snapshots.len(),
        raw_observations: raw.len(),
        covered_raw_observations: covered.len(),
        member_references,
        ..Default::default()
    };
    let mut candidates = Vec::with_capacity(step.snapshots.len());
    for snapshot in &step.snapshots {
        let discovery_path = match &snapshot.observation.origin {
            ThemeOrigin::NewsEvent { .. } => Some(ResearchDiscoveryPath::News),
            ThemeOrigin::MarketGroup { .. } => Some(ResearchDiscoveryPath::Market),
            ThemeOrigin::BusinessTarget { .. } => None,
        };
        let population_member = discovery_path.is_some();
        counts.population_samples += usize::from(population_member);
        counts.excluded_samples += usize::from(!population_member);
        let mut candidate = CandidateView {
            sample_id: "0".repeat(64),
            snapshot,
            population_member,
            discovery_path,
            exclusions: if population_member {
                vec![]
            } else {
                vec![ResearchCandidateExclusion::OriginOutsidePopulation]
            },
            registration_notes: if snapshot.observation.members.is_empty() {
                vec![ResearchRegistrationNote::NoMappedMembers]
            } else {
                vec![]
            },
        };
        check_bytes(
            &candidate,
            rules.maximum_sample_bytes,
            "research_sample_bytes",
        )?;
        candidate.sample_id = content_hash(&(
            "research-sample-v1",
            source.episode_run_id,
            &source.episode_hash,
            &snapshot.snapshot_id,
            &snapshot.episode_id,
            source.as_of,
            source.evidence_run_id,
            &source.evidence_hash,
            source.report_id,
            &source.report_hash,
            source.input_manifest_id,
            &snapshot.observation.source_observation_ids,
            &rule_hash,
        ))?;
        candidates.push(candidate);
    }
    candidates.sort_by(|a, b| a.sample_id.cmp(&b.sample_id));
    let raw: Vec<_> = by_id.into_values().collect();
    check_bytes(
        &DayView {
            source,
            rule_hash: &rule_hash,
            raw_observations: &raw,
            samples: &candidates,
            counts: &counts,
            content_hash: &"0".repeat(64),
        },
        rules.maximum_frozen_bytes,
        "research_candidate_day_bytes",
    )?;
    let hash = content_hash(&(
        "research-candidate-day-v1",
        source,
        &rule_hash,
        &raw,
        &candidates,
        &counts,
    ))?;
    Ok(ResearchCandidateDay {
        source: source.clone(),
        rule_hash,
        raw_observations: raw.into_iter().cloned().collect(),
        samples: candidates
            .into_iter()
            .map(|candidate| ResearchCandidate {
                sample_id: candidate.sample_id,
                snapshot: candidate.snapshot.clone(),
                population_member: candidate.population_member,
                discovery_path: candidate.discovery_path,
                exclusions: candidate.exclusions,
                registration_notes: candidate.registration_notes,
            })
            .collect(),
        counts,
        content_hash: hash,
    })
}

#[cfg(test)]
#[path = "research_candidate_tests.rs"]
mod tests;
