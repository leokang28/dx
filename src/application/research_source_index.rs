//! Compact candidate indexes reference one canonical snapshot inventory without losing identities.
use crate::domain::{
    episode_contract::EpisodeSnapshot,
    error::Result,
    policy::content_hash,
    research_candidates::{
        ResearchCandidateCounts, ResearchCandidateDay, ResearchCandidateExclusion,
        ResearchCandidateSource, ResearchDiscoveryPath, ResearchRawObservation,
        ResearchRegistrationNote,
    },
    research_rules::ResearchRules,
    state_inputs::{bounded_encoding, conflict},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use super::{
    history_inputs::HistoryDaySource,
    history_queries::HistoryView,
    research_calendar::{ResearchOutcomeCalendars, research_calendar},
    research_capability_sources::ResearchCapabilityInventory,
    research_inputs::ResearchHistoryIndex,
    research_lineage::{ResearchLineageInventory, ResearchLineageRoot, ResearchSnapshotReference},
    research_outcomes::ResearchOutcomeInventory,
};
use crate::domain::{
    market_rules::CalendarSnapshot, research_capabilities::derive_capabilities,
    research_dependencies::ResearchDependencyInput, research_request::ResearchRunRequest,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchSourceIndex {
    /// Complete original prefix proofs, including parent bounds even for a partial selection.
    pub histories: Vec<HistoryView>,
    pub capabilities: ResearchCapabilityInventory,
    pub day_sources: Vec<HistoryDaySource>,
    pub candidates: Vec<ResearchIndexedDay>,
    pub lineage: ResearchLineageInventory,
    pub outcomes: ResearchOutcomeInventory,
    pub outcome_calendars: ResearchOutcomeCalendars,
    pub calendar: CalendarSnapshot,
    pub counts: ResearchCandidateCounts,
    pub content_hash: String,
}

impl ResearchSourceIndex {
    pub fn fingerprint(&self, request: &ResearchRunRequest) -> Result<String> {
        bounded_encoding(self, request.rules.maximum_frozen_bytes)?;
        content_hash(&(
            "research-source-index-v1",
            &self.histories,
            &self.capabilities,
            &self.day_sources,
            &self.candidates,
            &self.lineage,
            &self.outcomes,
            &self.outcome_calendars,
            &self.calendar,
            &self.counts,
        ))
    }

    /// Validate complete cross-source bindings. Actual body existence is proved by the
    /// repository in one transaction, independently of these integrity fingerprints.
    pub fn validate(&self, request: &ResearchRunRequest, build: &str) -> super::error::Result<()> {
        request.validate()?;
        let rules = &request.rules;
        let history = &self.capabilities.history;
        if *history != ResearchHistoryIndex::from_views(request, &self.histories, build)?
            || history.days.is_empty()
            || history.days.len() > rules.maximum_sessions
            || self.day_sources.len() != history.days.len()
            || self.candidates.len() != history.days.len()
            || self.capabilities.days.len() != history.days.len()
            || self.outcomes.history_index_hash != history.content_hash
            || self.capabilities.content_hash != self.capabilities.fingerprint(rules)?
        {
            return Err(conflict("research_source_index_history").into());
        }
        let derived = derive_capabilities(
            self.capabilities
                .days
                .iter()
                .map(|d| d.day.clone())
                .collect(),
            &request.target.response,
            &request.random_seed,
            rules,
        )?;
        if content_hash(&derived)? != content_hash(&self.capabilities.matrix)? {
            return Err(conflict("research_source_index_capabilities").into());
        }
        let snapshots: BTreeMap<_, _> = self
            .lineage
            .snapshots
            .iter()
            .map(|s| (s.snapshot_id.as_str(), s))
            .collect();
        let mut samples = Vec::new();
        let mut roots = Vec::new();
        let mut counts = ResearchCandidateCounts::default();
        let mut coordinates = BTreeMap::new();
        for (ordinal, ((day, source), capability)) in self
            .candidates
            .iter()
            .zip(&self.day_sources)
            .zip(&self.capabilities.days)
            .enumerate()
        {
            let selected = &history.days[ordinal];
            let source_hash = content_hash(source)?;
            if day.ordinal != ordinal
                || selected.ordinal != ordinal
                || capability.ordinal != ordinal
                || source_hash != selected.day.source_hash
                || source_hash != capability.day.source_day_hash
                || selected.day.as_of != source.as_of
                || selected.session_date != source.session_date
                || capability.day.as_of != source.as_of
                || capability.day.mode != source.mode
                || capability.day.provenance != source.provenance
                || day.source.as_of != source.as_of
                || day.source.session_date != source.session_date
                || day.source.report_id != source.report_id
                || day.source.report_hash != source.report_hash
                || day.source.evidence_run_id != source.evidence_run_id
                || day.source.evidence_hash != source.evidence_hash
                || day.source.input_manifest_id != source.input_manifest_id
                || day.source.projection_hash != source.projection_hash
                || day.source.provenance != source.provenance
                || day.source.raw_observation_count != source.observations
                || day.source.projected_observation_count != source.projected_observations
                || source.calendar_hash != content_hash(&source.calendar)?
                || capability.content_hash != capability.fingerprint(rules)?
            {
                return Err(conflict("research_source_index_day").into());
            }
            day.verify_original(&snapshots, rules)?;
            add_counts(&mut counts, &day.counts, rules)?;
            for sample in &day.samples {
                let snapshot = snapshots[sample.snapshot_id.as_str()];
                let hash = content_hash(snapshot)?;
                if coordinates
                    .insert(
                        (day.source.episode_run_id, sample.snapshot_id.as_str()),
                        (snapshot.episode_id.as_str(), hash.clone(), day.source.as_of),
                    )
                    .is_some()
                {
                    return Err(conflict("research_source_index_duplicate").into());
                }
                samples.push(ResearchDependencyInput {
                    sample_id: sample.sample_id.clone(),
                    snapshot_id: sample.snapshot_id.clone(),
                });
                roots.push(ResearchLineageRoot {
                    reference: ResearchSnapshotReference {
                        run_id: day.source.episode_run_id,
                        snapshot_id: sample.snapshot_id.clone(),
                    },
                    run_hash: day.source.episode_hash.clone(),
                    snapshot_hash: hash,
                });
            }
        }
        self.lineage.validate_roots(&samples, &roots, rules)?;
        self.outcomes.validate(request, build)?;
        for label in &self.outcomes.labels {
            let c = &label.coordinate;
            if coordinates.remove(&(c.episode_run_id, c.snapshot_id.as_str()))
                != Some((c.episode_id.as_str(), c.snapshot_hash.clone(), c.trigger_at))
            {
                return Err(conflict("research_source_index_label").into());
            }
        }
        if !coordinates.is_empty()
            || counts != self.counts
            || self.counts.registered_samples != samples.len()
        {
            return Err(conflict("research_source_index_inventory").into());
        }
        let calendar = research_calendar(
            &self.day_sources,
            &self.outcomes,
            &self.outcome_calendars,
            request,
        )?;
        if calendar != self.calendar || self.content_hash != self.fingerprint(request)? {
            return Err(conflict("research_source_index_root").into());
        }
        Ok(())
    }
}

pub(crate) fn add_counts(
    total: &mut ResearchCandidateCounts,
    day: &ResearchCandidateCounts,
    rules: &ResearchRules,
) -> Result<()> {
    let capacity = || {
        crate::domain::error::DomainError::new(
            "capacity_exceeded",
            "research_index_candidate_counts",
            "complete candidate inventory exceeds registered capacity",
        )
    };
    for (to, from) in [
        (&mut total.registered_samples, day.registered_samples),
        (&mut total.population_samples, day.population_samples),
        (&mut total.excluded_samples, day.excluded_samples),
        (&mut total.raw_observations, day.raw_observations),
        (
            &mut total.covered_raw_observations,
            day.covered_raw_observations,
        ),
        (&mut total.member_references, day.member_references),
    ] {
        *to = to.checked_add(from).ok_or_else(capacity)?;
    }
    if total.registered_samples > rules.maximum_samples
        || total.member_references > rules.maximum_member_references
    {
        return Err(capacity());
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchIndexedCandidate {
    pub sample_id: String,
    pub snapshot_id: String,
    pub population_member: bool,
    pub discovery_path: Option<ResearchDiscoveryPath>,
    pub exclusions: Vec<ResearchCandidateExclusion>,
    pub registration_notes: Vec<ResearchRegistrationNote>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchIndexedDay {
    pub ordinal: usize,
    pub source: ResearchCandidateSource,
    pub rule_hash: String,
    pub raw_observations: Vec<ResearchRawObservation>,
    pub samples: Vec<ResearchIndexedCandidate>,
    pub counts: ResearchCandidateCounts,
    /// The exact full candidate reader fingerprint; compact storage never changes that root.
    pub original_content_hash: String,
}

#[derive(Serialize)]
struct CandidateProof<'a> {
    sample_id: &'a str,
    snapshot: &'a EpisodeSnapshot,
    population_member: bool,
    discovery_path: Option<ResearchDiscoveryPath>,
    exclusions: &'a [ResearchCandidateExclusion],
    registration_notes: &'a [ResearchRegistrationNote],
}

impl ResearchIndexedDay {
    /// Physical source validation remains the source adapter's responsibility.
    pub fn from_day(
        ordinal: usize,
        day: ResearchCandidateDay,
        rules: &ResearchRules,
    ) -> Result<Self> {
        if ordinal >= rules.maximum_sessions || day.content_hash != day.fingerprint(rules)? {
            return Err(conflict("research_indexed_candidate_day"));
        }
        let value = Self {
            ordinal,
            source: day.source,
            rule_hash: day.rule_hash,
            raw_observations: day.raw_observations,
            samples: day
                .samples
                .into_iter()
                .map(|s| ResearchIndexedCandidate {
                    sample_id: s.sample_id,
                    snapshot_id: s.snapshot.snapshot_id,
                    population_member: s.population_member,
                    discovery_path: s.discovery_path,
                    exclusions: s.exclusions,
                    registration_notes: s.registration_notes,
                })
                .collect(),
            counts: day.counts,
            original_content_hash: day.content_hash,
        };
        bounded_encoding(&value, rules.maximum_frozen_bytes)?;
        Ok(value)
    }

    /// Stream the original candidate shape from borrowed canonical snapshots, avoiding
    /// another complete snapshot copy just to verify the compact representation.
    pub fn verify_original(
        &self,
        snapshots: &BTreeMap<&str, &EpisodeSnapshot>,
        rules: &ResearchRules,
    ) -> Result<()> {
        rules.validate()?;
        if self.ordinal >= rules.maximum_sessions || self.samples.len() > rules.maximum_samples {
            return Err(conflict("research_indexed_candidate_day"));
        }
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        let samples = self
            .samples
            .iter()
            .map(|s| {
                let snapshot = snapshots
                    .get(s.snapshot_id.as_str())
                    .copied()
                    .ok_or_else(|| conflict("research_indexed_candidate_snapshot"))?;
                if snapshot.snapshot_id != s.snapshot_id {
                    return Err(conflict("research_indexed_candidate_snapshot"));
                }
                Ok(CandidateProof {
                    sample_id: &s.sample_id,
                    snapshot,
                    population_member: s.population_member,
                    discovery_path: s.discovery_path,
                    exclusions: &s.exclusions,
                    registration_notes: &s.registration_notes,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let proof = (
            "research-candidate-day-v1",
            &self.source,
            &self.rule_hash,
            &self.raw_observations,
            &samples,
            &self.counts,
        );
        bounded_encoding(&proof, rules.maximum_frozen_bytes)?;
        if content_hash(&proof)? != self.original_content_hash {
            return Err(conflict("research_indexed_candidate_root"));
        }
        Ok(())
    }
}
