//! Observed stage-specific detection delay within the original candidate union, never event lead time.
use super::{
    comparison_detection::{
        ComparisonDetectionCounts, ComparisonDetectionSummary, ComparisonDetectorIdentity,
        detection_input_hash,
    },
    comparison_rules::ComparisonRules,
    comparison_trigger::{ComparisonTriggerRow, ComparisonTriggerState},
    episode_contract::digest,
    error::{DomainError, Result},
    policy::content_hash,
    research_capabilities::{ResearchBaseline, ResearchCapabilityStatus},
    research_partitions::ResearchStage,
    state_inputs::bounded_encoding,
    time::validate_timestamp,
    validation_threshold::ValidationThresholdRule,
    validation_threshold_detection::threshold_input_hash,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::BTreeMap;

pub const COMPARISON_DELAY_VERSION: &str = "m4-baseline-relative-delay-v1";
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct ComparisonDetectionPoint {
    // Field order defines stable selection: actual timestamp first, then original identities.
    pub trigger_at: DateTime<Utc>,
    pub sample_id: String,
    pub snapshot_id: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonDelayStatus {
    NoPopulationSamples,
    Unsupported,
    ModelUnavailable,
    Unknown,
    NotTriggered,
    Observed,
    EarlierPredictionUnknown,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonDetectorDelay {
    pub counts: ComparisonDetectionCounts,
    pub first_observed_trigger: Option<ComparisonDetectionPoint>,
    pub first_unknown_prediction: Option<ComparisonDetectionPoint>,
    pub status: ComparisonDelayStatus,
    /// Exact elapsed natural time from the episode's registered-union reference. Not trading sessions.
    pub relative_microseconds: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonStageDelay {
    pub stage: Option<ResearchStage>,
    /// Same fixed eight identities as the summary; an absent model is never removed.
    pub detectors: Vec<ComparisonDetectorDelay>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonEpisodeDelay {
    pub episode_id: String,
    pub registered: usize,
    pub population: usize,
    pub reference: Option<ComparisonDetectionPoint>,
    /// Only original scopes with samples; None retains rows outside all four partitions.
    pub scopes: Vec<ComparisonStageDelay>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonDelaySummary {
    version: String,
    detection_summary_hash: String,
    registered_samples: usize,
    detectors: Vec<ComparisonDetectorIdentity>,
    episodes: Vec<ComparisonEpisodeDelay>,
    event_lead_lag: Option<String>,
    event_lead_lag_reason: String,
    research_eligible: bool,
    limitations: Vec<String>,
    content_hash: String,
}
impl ComparisonDelaySummary {
    pub fn episodes(&self) -> &[ComparisonEpisodeDelay] {
        &self.episodes
    }
    pub fn detectors(&self) -> &[ComparisonDetectorIdentity] {
        &self.detectors
    }
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
    pub fn event_lead_lag(&self) -> Option<&str> {
        self.event_lead_lag.as_deref()
    }
    pub fn event_lead_lag_reason(&self) -> &str {
        &self.event_lead_lag_reason
    }
    pub fn research_eligible(&self) -> bool {
        self.research_eligible
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

/// The application additionally binds episode/snapshot IDs to each immutable original page.
#[derive(Serialize)]
pub(crate) struct ComparisonDelayInput<'a> {
    pub episode_id: &'a str,
    pub snapshot_id: &'a str,
    pub rows: &'a [ComparisonTriggerRow],
}
#[derive(Clone, Debug, Default, Serialize)]
struct Detector {
    counts: ComparisonDetectionCounts,
    first_trigger: Option<ComparisonDetectionPoint>,
    first_unknown: Option<ComparisonDetectionPoint>,
}
fn earliest(slot: &mut Option<ComparisonDetectionPoint>, point: &ComparisonDetectionPoint) {
    if slot.as_ref().is_none_or(|old| point < old) {
        *slot = Some(point.clone());
    }
}
fn elapsed(
    point: &ComparisonDetectionPoint,
    reference: &ComparisonDetectionPoint,
) -> Result<String> {
    // A DateTime timestamp fits i64 seconds; microseconds and their difference fit i128 exactly.
    let micros = |at: DateTime<Utc>| {
        i128::from(at.timestamp()) * 1_000_000 + i128::from(at.timestamp_subsec_micros())
    };
    let result = micros(point.trigger_at) - micros(reference.trigger_at);
    if result < 0 {
        return Err(conflict());
    }
    Ok(result.to_string())
}
impl Detector {
    fn observe_prediction(
        &mut self,
        point: &ComparisonDetectionPoint,
        population: bool,
        state: ComparisonTriggerState,
    ) {
        if population {
            match state {
                ComparisonTriggerState::Triggered => earliest(&mut self.first_trigger, point),
                ComparisonTriggerState::Unknown => earliest(&mut self.first_unknown, point),
                ComparisonTriggerState::NotTriggered => {}
            }
        }
    }
    fn finish(
        self,
        reference: Option<&ComparisonDetectionPoint>,
        identity: &ComparisonDetectorIdentity,
    ) -> Result<ComparisonDetectorDelay> {
        use ComparisonDelayStatus::*;
        let status = if self.counts.population == 0 {
            NoPopulationSamples
        } else if identity.original_capability.status == ResearchCapabilityStatus::Unsupported {
            Unsupported
        } else if !identity.predictor_available {
            ModelUnavailable
        } else if let Some(trigger) = &self.first_trigger {
            if self
                .first_unknown
                .as_ref()
                .is_some_and(|unknown| unknown.trigger_at < trigger.trigger_at)
            {
                EarlierPredictionUnknown
            } else {
                Observed
            }
        } else if self.first_unknown.is_some() {
            Unknown
        } else {
            NotTriggered
        };
        let relative_microseconds = self
            .first_trigger
            .as_ref()
            .map(|point| elapsed(point, reference.ok_or_else(conflict)?))
            .transpose()?;
        Ok(ComparisonDetectorDelay {
            counts: self.counts,
            first_observed_trigger: self.first_trigger,
            first_unknown_prediction: self.first_unknown,
            status,
            relative_microseconds,
        })
    }
}
#[derive(Clone, Debug, Serialize)]
struct Scope {
    stage: Option<ResearchStage>,
    detectors: Vec<Detector>,
}
#[derive(Clone, Debug, Serialize)]
struct Episode {
    episode_id: String,
    registered: usize,
    population: usize,
    reference: Option<ComparisonDetectionPoint>,
    scopes: Vec<Scope>,
}
impl Episode {
    fn new(id: &str) -> Self {
        Self {
            episode_id: id.into(),
            registered: 0,
            population: 0,
            reference: None,
            scopes: vec![],
        }
    }
    fn observe(&mut self, input: &ComparisonDelayInput<'_>) {
        self.observe_states(input, None);
    }
    fn observe_states(
        &mut self,
        input: &ComparisonDelayInput<'_>,
        states: Option<&[Vec<ComparisonTriggerState>]>,
    ) {
        let original = &input.rows[0];
        let point = ComparisonDetectionPoint {
            trigger_at: original.context().trigger_at,
            sample_id: original.sample_id().into(),
            snapshot_id: input.snapshot_id.into(),
        };
        let population = original.original_isolation().interval.population_member;
        self.registered += 1;
        self.population += usize::from(population);
        if population {
            earliest(&mut self.reference, &point);
        }
        let stage = original.original_isolation().stage;
        let index = self
            .scopes
            .iter()
            .position(|s| s.stage == stage)
            .unwrap_or_else(|| {
                self.scopes.push(Scope {
                    stage,
                    detectors: vec![Detector::default(); 8],
                });
                self.scopes.len() - 1
            });
        let mut index_component = 0;
        for (model, row) in input.rows.iter().enumerate() {
            for (component_ordinal, component) in row.components().iter().enumerate() {
                let detector = &mut self.scopes[index].detectors[index_component];
                let state = states.map_or(component.state, |s| s[model][component_ordinal]);
                if states.is_some() {
                    detector.counts.observe_state(row, component, state);
                } else {
                    detector.counts.observe(row, component);
                }
                detector.observe_prediction(&point, population, state);
                index_component += 1;
            }
        }
    }
    fn finish(
        mut self,
        identities: &[ComparisonDetectorIdentity],
    ) -> Result<ComparisonEpisodeDelay> {
        self.scopes.sort_by_key(|s| s.stage);
        let scopes = self
            .scopes
            .into_iter()
            .map(|scope| {
                Ok(ComparisonStageDelay {
                    stage: scope.stage,
                    detectors: scope
                        .detectors
                        .into_iter()
                        .zip(identities)
                        .map(|(d, id)| d.finish(self.reference.as_ref(), id))
                        .collect::<Result<_>>()?,
                })
            })
            .collect::<Result<_>>()?;
        Ok(ComparisonEpisodeDelay {
            episode_id: self.episode_id,
            registered: self.registered,
            population: self.population,
            reference: self.reference,
            scopes,
        })
    }
}
fn conflict() -> DomainError {
    DomainError::new(
        "context_conflict",
        "comparison_delay_inputs",
        "complete original detection rows and episode identities required",
    )
}
fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "comparison_delay_budget",
        "relative detection delay exceeds the registered sample or byte budget",
    )
}
fn bytes(value: &impl Serialize, maximum: usize) -> Result<usize> {
    struct Counter {
        used: usize,
        maximum: usize,
    }
    impl std::io::Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.used = self
                .used
                .checked_add(bytes.len())
                .filter(|n| *n <= self.maximum)
                .ok_or_else(|| std::io::Error::other("comparison delay capacity"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Counter { used: 0, maximum };
    serde_json::to_writer(&mut count, value).map_err(|_| capacity())?;
    Ok(count.used)
}

#[derive(Clone)]
pub(crate) struct ComparisonDelayBuilder<'a> {
    original: &'a ComparisonDetectionSummary,
    rules: ComparisonRules,
    processed: usize,
    input_hash: String,
    episodes: BTreeMap<String, Episode>,
    retained_bytes: usize,
}

/// The complete owned accumulator, rebound only to the same original detection summary.
#[derive(Serialize)]
pub(crate) struct ComparisonDelayContinuation {
    original_hash: String,
    rules: ComparisonRules,
    processed: usize,
    input_hash: String,
    episodes: BTreeMap<String, Episode>,
    retained_bytes: usize,
}
impl ComparisonDelayContinuation {
    pub(crate) fn prepared_prefix(&self) -> impl Serialize + '_ {
        #[derive(Serialize)]
        struct Prefix<'a> {
            original_hash: &'a str,
            rules: &'a ComparisonRules,
            processed: usize,
            input_hash: &'a str,
            episodes: &'a BTreeMap<String, Episode>,
        }
        Prefix {
            original_hash: &self.original_hash,
            rules: &self.rules,
            processed: self.processed,
            input_hash: &self.input_hash,
            episodes: &self.episodes,
        }
    }
    pub(crate) fn resume(
        self,
        original: &ComparisonDetectionSummary,
    ) -> Result<ComparisonDelayBuilder<'_>> {
        if self.original_hash != original.content_hash()
            || self.processed > original.declared_sample_count()
        {
            return Err(conflict());
        }
        Ok(ComparisonDelayBuilder {
            original,
            rules: self.rules,
            processed: self.processed,
            input_hash: self.input_hash,
            episodes: self.episodes,
            retained_bytes: self.retained_bytes,
        })
    }
}
impl<'a> ComparisonDelayBuilder<'a> {
    pub(crate) fn into_continuation(self) -> ComparisonDelayContinuation {
        ComparisonDelayContinuation {
            original_hash: self.original.content_hash().into(),
            rules: self.rules,
            processed: self.processed,
            input_hash: self.input_hash,
            episodes: self.episodes,
            retained_bytes: self.retained_bytes,
        }
    }
    /// The borrowed detection summary is counted by the caller, never duplicated here.
    pub(crate) fn workspace_bytes(&self, maximum: usize) -> Result<usize> {
        super::state_inputs::encoded_size(
            &(
                &self.rules,
                self.processed,
                &self.input_hash,
                &self.episodes,
                self.retained_bytes,
            ),
            maximum,
        )
    }
    pub fn new(original: &'a ComparisonDetectionSummary) -> Self {
        Self {
            original,
            rules: ComparisonRules::baseline(),
            processed: 0,
            input_hash: original.plan_hash().into(),
            episodes: BTreeMap::new(),
            retained_bytes: 0,
        }
    }
    pub fn accept(&mut self, batch: &[ComparisonDelayInput<'_>]) -> Result<()> {
        self.accept_decisions(batch, None, None, &|| Ok(()))
    }
    pub(super) fn accept_threshold<E: From<DomainError>>(
        &mut self,
        batch: &[ComparisonDelayInput<'_>],
        rule: &ValidationThresholdRule,
        expected_root: &str,
        check: &dyn Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        self.accept_decisions(batch, Some(rule), Some(expected_root), check)
    }
    fn accept_decisions<E: From<DomainError>>(
        &mut self,
        batch: &[ComparisonDelayInput<'_>],
        threshold: Option<&ValidationThresholdRule>,
        expected_root: Option<&str>,
        check: &dyn Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        check()?;
        let remaining = self.original.declared_sample_count() - self.processed;
        if batch.len() > self.rules.batch_size {
            return Err(capacity().into());
        }
        if remaining == 0 || batch.len() != remaining.min(self.rules.batch_size) {
            return Err(conflict().into());
        }
        bounded_encoding(&batch, self.rules.maximum_batch_bytes)?;
        let mut touched = BTreeMap::new();
        let mut input_hash = self.input_hash.clone();
        for (offset, item) in batch.iter().enumerate() {
            check()?;
            bounded_encoding(item, self.rules.maximum_sample_bytes)?;
            if !digest(item.episode_id) || !digest(item.snapshot_id) || item.rows.len() != 7 {
                return Err(conflict().into());
            }
            let first = &item.rows[0];
            let mut states = Vec::new();
            validate_timestamp(first.context().trigger_at, "comparison_delay_trigger")?;
            for (baseline, row) in ResearchBaseline::ALL.iter().zip(item.rows) {
                check()?;
                if row.baseline() != *baseline
                    || row.components().len()
                        != if *baseline == ResearchBaseline::B0 {
                            2
                        } else {
                            1
                        }
                    || row.sample_id() != first.sample_id()
                    || row.context() != first.context()
                    || row.original_isolation() != first.original_isolation()
                    || row.original_label() != first.original_label()
                {
                    return Err(conflict().into());
                }
                if let Some(rule) = threshold {
                    states.push(rule.evaluate(row)?);
                }
            }
            let episode = touched
                .entry(item.episode_id.to_owned())
                .or_insert_with(|| {
                    self.episodes
                        .get(item.episode_id)
                        .cloned()
                        .unwrap_or_else(|| Episode::new(item.episode_id))
                });
            if let Some(rule) = threshold {
                episode.observe_states(item, Some(&states));
                input_hash = threshold_input_hash(
                    &input_hash,
                    self.processed + offset,
                    item.rows,
                    rule,
                    &states,
                )?;
            } else {
                episode.observe(item);
                input_hash = detection_input_hash(&input_hash, self.processed + offset, item.rows)?;
            }
        }
        if expected_root.is_some_and(|expected| expected != input_hash) {
            return Err(conflict().into());
        }
        let mut retained = self.retained_bytes;
        for (id, episode) in &touched {
            check()?;
            if let Some(previous) = self.episodes.get(id) {
                retained -= bytes(previous, self.rules.maximum_frozen_bytes)?;
            }
            retained = retained
                .checked_add(bytes(episode, self.rules.maximum_frozen_bytes)?)
                .filter(|n| *n <= self.rules.maximum_frozen_bytes)
                .ok_or_else(capacity)?;
        }
        check()?;
        // No fallible work after the whole changed subset and input root have been verified.
        self.episodes.extend(touched);
        self.retained_bytes = retained;
        self.processed += batch.len();
        self.input_hash = input_hash;
        Ok(())
    }
    pub fn finish(self) -> Result<ComparisonDelaySummary> {
        if self.processed != self.original.declared_sample_count()
            || self.input_hash != self.original.input_hash()
        {
            return Err(conflict());
        }
        let identities: Vec<_> = self
            .original
            .detectors()
            .iter()
            .map(|d| d.identity.clone())
            .collect();
        let episodes = self
            .episodes
            .into_values()
            .map(|e| e.finish(&identities))
            .collect::<Result<_>>()?;
        let mut result = ComparisonDelaySummary {
            version: COMPARISON_DELAY_VERSION.into(),
            detection_summary_hash: self.original.content_hash().into(),
            registered_samples: self.processed,
            detectors: identities,
            episodes,
            event_lead_lag: None,
            event_lead_lag_reason: "no_event_onset_evidence".into(),
            research_eligible: false,
            limitations: vec![
                "registered_candidate_union_only".into(),
                "stage_specific_observed_trigger_from_episode_union_reference".into(),
                "relative_elapsed_time_not_event_lead_time".into(),
                "original_isolation_and_in_sample_limits_retained".into(),
            ],
            content_hash: String::new(),
        };
        bounded_encoding(&result, self.rules.maximum_frozen_bytes)?;
        result.content_hash = content_hash(&(COMPARISON_DELAY_VERSION, &result))?;
        bounded_encoding(&result, self.rules.maximum_frozen_bytes)?;
        Ok(result)
    }
}

#[cfg(test)]
#[path = "comparison_delay_tests.rs"]
mod tests;
