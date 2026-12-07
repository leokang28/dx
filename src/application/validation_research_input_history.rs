//! The complete frozen-research-input section of a history scan, never the complete use history.
//! Comparison use and prior reservations still need their own evidence.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    research_runs::ResearchRegistration,
    validation_observation_scope::{
        ValidationObservationKey, ValidationObservationTarget, ValidationTestObservationScope,
    },
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration_scope::{ValidationRegistrationScopes, tick},
};
use crate::domain::{
    episode_contract::EpisodeSnapshot,
    policy::content_hash,
    research_labels::ResearchLabel,
    research_partitions::ResearchStage,
    research_request::{ResearchTarget, ResearchTrack},
    state_inputs::conflict,
    validation_dependency_projection::daily_observation_identity,
    validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

pub struct ValidationResearchInputHistoryQuery<'a> {
    pub scopes: &'a ValidationRegistrationScopes,
    /// Other live values, excluding the borrowed scopes.
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
    pub timeout_seconds: u32,
}
pub trait ValidationResearchInputHistoryRepository {
    fn validation_research_input_history(
        &self,
        query: ValidationResearchInputHistoryQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<ValidationResearchInputHistory>> + Send;
}

/// Physical rows remain distinct even when their canonical observations are identical.
#[derive(Debug, Serialize)]
pub struct ValidationResearchInputObservation {
    ordinal: usize,
    sample_id: String,
    sample_hash: String,
    key: ValidationObservationKey,
    stage: Option<ResearchStage>,
    /// First actual current source containing the key; None also covers a different target.
    scope_source: Option<usize>,
    /// Original complete value, selected version, clocks and reasons; absent is not zero.
    label: Option<ResearchLabel>,
}
impl ValidationResearchInputObservation {
    pub fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub fn sample_id(&self) -> &str {
        &self.sample_id
    }
    pub fn key(&self) -> &ValidationObservationKey {
        &self.key
    }
    pub fn stage(&self) -> Option<ResearchStage> {
        self.stage
    }
    pub fn scope_source(&self) -> Option<usize> {
        self.scope_source
    }
    pub fn label(&self) -> Option<&ResearchLabel> {
        self.label.as_ref()
    }
}

#[derive(Debug, Serialize)]
pub struct ValidationPriorResearchInput {
    job_id: Uuid,
    request: Box<crate::domain::research_request::ResearchRunRequest>,
    /// Diagnostic at the snapshot; it does not filter the immutable evidence.
    state_at_snapshot: String,
    registered_at: DateTime<Utc>,
    request_hash: String,
    build_fingerprint: String,
    preparation_hash: String,
    source_index_hash: String,
    target: ResearchTarget,
    track: ResearchTrack,
    purpose_counts: [usize; 5],
    /// Known numeric (including zero/false), unknown, and no label.
    label_counts: [usize; 3],
    overlap_physical_rows: usize,
    overlap_unique_observations: usize,
    visible_overlap_unique_observations: usize,
    rows: Vec<ValidationResearchInputObservation>,
}
impl ValidationPriorResearchInput {
    pub(crate) fn state_at_snapshot(&self) -> &str {
        &self.state_at_snapshot
    }
    pub fn request(&self) -> &crate::domain::research_request::ResearchRunRequest {
        &self.request
    }
    pub(crate) fn request_hash(&self) -> &str {
        &self.request_hash
    }
    pub fn build_fingerprint(&self) -> &str {
        &self.build_fingerprint
    }
    pub fn source_index_hash(&self) -> &str {
        &self.source_index_hash
    }
    pub fn registered_at(&self) -> DateTime<Utc> {
        self.registered_at
    }
    pub fn job_id(&self) -> Uuid {
        self.job_id
    }
    pub fn rows(&self) -> &[ValidationResearchInputObservation] {
        &self.rows
    }
    pub fn purpose_counts(&self) -> &[usize; 5] {
        &self.purpose_counts
    }
    pub fn label_counts(&self) -> &[usize; 3] {
        &self.label_counts
    }
    pub fn overlap_unique_observations(&self) -> usize {
        self.overlap_unique_observations
    }
    pub fn visible_overlap_unique_observations(&self) -> usize {
        self.visible_overlap_unique_observations
    }
}

/// Actual original research inputs, their complete physical publications, and snapshot token.
/// Publication entries correspond one-to-one to `sources`, including sources with no publication.
/// This type cannot authorize
/// first evaluation, classify comparison fitting, or substitute for the complete history scan.
/// ```compile_fail
/// let _: dx::application::validation_research_input_history::ValidationResearchInputHistory = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn alter(h: &mut dx::application::validation_research_input_history::ValidationResearchInputHistory) { h.sources().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationResearchInputHistory {
    pub(crate) version: &'static str,
    pub(crate) protocol_id: Uuid,
    pub(crate) protocol_hash: String,
    pub(crate) inventory_hash: String,
    pub(crate) snapshot_revision: i64,
    pub(crate) snapshot_read_at: DateTime<Utc>,
    pub(crate) sources: Vec<ValidationPriorResearchInput>,
    pub(crate) publications:
        Vec<super::validation_research_publications::ValidationResearchPublications>,
    pub(crate) content_hash: String,
    #[serde(skip)]
    pub(crate) retained: usize,
    #[serde(skip)]
    pub(crate) source_bytes: usize,
    #[serde(skip)]
    pub(crate) visits: usize,
}
impl ValidationResearchInputHistory {
    pub fn sources(&self) -> &[ValidationPriorResearchInput] {
        &self.sources
    }
    pub fn publications(
        &self,
    ) -> &[super::validation_research_publications::ValidationResearchPublications] {
        &self.publications
    }
    pub fn snapshot_revision(&self) -> i64 {
        self.snapshot_revision
    }
    pub fn snapshot_read_at(&self) -> DateTime<Utc> {
        self.snapshot_read_at
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn source_bytes_used(&self) -> usize {
        self.source_bytes
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}

pub(crate) fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
const SCRATCH: usize = 65536;

fn matching_source(
    sources: &[(usize, &ValidationTestObservationScope)],
    target: ValidationObservationTarget,
    key: &ValidationObservationKey,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<Option<usize>> {
    for (index, scope) in sources {
        tick(visits, 1, check)?;
        if scope.target() != target {
            continue;
        }
        let keys = scope.observations();
        let (mut low, mut high) = (0, keys.len());
        while low < high {
            tick(visits, 1, check)?;
            let middle = low + (high - low) / 2;
            match keys[middle].cmp(key) {
                std::cmp::Ordering::Less => low = middle + 1,
                std::cmp::Ordering::Greater => high = middle,
                std::cmp::Ordering::Equal => return Ok(Some(*index)),
            }
        }
    }
    Ok(None)
}

struct OriginalRow<'a> {
    ordinal: usize,
    sample_id: &'a str,
    sample_hash: &'a str,
    snapshot: &'a EpisodeSnapshot,
    stage: Option<ResearchStage>,
    label: Option<&'a ResearchLabel>,
}
fn observation(
    row: OriginalRow<'_>,
    sources: &[(usize, &ValidationTestObservationScope)],
    target: ValidationObservationTarget,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationResearchInputObservation> {
    tick(visits, 1, check)?;
    let key = ValidationObservationKey {
        session_date: row.snapshot.context.session_date,
        observation_id: daily_observation_identity(row.snapshot)?,
    };
    let scope_source = matching_source(sources, target, &key, visits, check)?;
    Ok(ValidationResearchInputObservation {
        ordinal: row.ordinal,
        sample_id: row.sample_id.into(),
        sample_hash: row.sample_hash.into(),
        key,
        stage: row.stage,
        scope_source,
        label: row.label.cloned(),
    })
}

/// The adapter must first restore and validate this registration in its existing snapshot.
pub(crate) fn project(
    registration: &ResearchRegistration,
    state: String,
    scopes: &ValidationRegistrationScopes,
    held: usize,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationPriorResearchInput> {
    check()?;
    let prepared = &registration.prepared;
    let n = prepared.preparation.samples.len();
    let map_bytes = prepared
        .source
        .lineage
        .snapshots
        .len()
        .checked_mul(128)
        .and_then(|v| v.checked_add(n.checked_mul(128)?))
        .ok_or_else(|| capacity("validation_research_history_workspace"))?;
    let held = space(&[held, map_bytes, SCRATCH])?;
    let mut snapshots = BTreeMap::new();
    for snapshot in &prepared.source.lineage.snapshots {
        tick(visits, 1, check)?;
        if snapshots
            .insert(snapshot.snapshot_id.as_str(), snapshot)
            .is_some()
        {
            return Err(conflict("validation_research_history_snapshot").into());
        }
    }
    let target = ValidationObservationTarget::from(&registration.request.target);
    let protected: Vec<_> = scopes
        .sources()
        .iter()
        .map(|s| (s.source_index(), s.test()))
        .collect();
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let request_bytes = size(&registration.request, maximum)?;
    // Admit the full request clone before allocating it, including an empty sample range.
    space(&[held, request_bytes, request_bytes, request_bytes])?;
    let mut result = ValidationPriorResearchInput {
        job_id: registration.job_id,
        request: Box::new(registration.request.clone()),
        state_at_snapshot: state,
        registered_at: registration.registered_at,
        request_hash: content_hash(&(&registration.business_hash, &registration.request.retry))?,
        build_fingerprint: prepared.build_fingerprint.clone(),
        preparation_hash: prepared.content_hash.clone(),
        source_index_hash: prepared.source.content_hash.clone(),
        target: registration.request.target.clone(),
        track: registration.request.track,
        purpose_counts: [0; 5],
        label_counts: [0; 3],
        overlap_physical_rows: 0,
        overlap_unique_observations: 0,
        visible_overlap_unique_observations: 0,
        rows: Vec::new(),
    };
    let mut encoded = size(&result, maximum)?;
    for (ordinal, position) in prepared.preparation.samples.iter().enumerate() {
        tick(visits, 1, check)?;
        let day = prepared
            .source
            .candidates
            .get(position.day)
            .ok_or_else(|| conflict("validation_research_history_row"))?;
        let sample = day
            .samples
            .get(position.candidate)
            .filter(|s| s.sample_id == position.sample_id)
            .ok_or_else(|| conflict("validation_research_history_row"))?;
        let snapshot = *snapshots
            .get(sample.snapshot_id.as_str())
            .ok_or_else(|| conflict("validation_research_history_snapshot"))?;
        let label = prepared
            .source
            .outcomes
            .labels
            .get(position.outcome)
            .ok_or_else(|| conflict("validation_research_history_label"))?;
        let stage = registration
            .request
            .partitions
            .stage_at(snapshot.context.as_of)?;
        if label.stage != stage
            || label.coordinate.snapshot_id != snapshot.snapshot_id
            || label.coordinate.episode_run_id != day.source.episode_run_id
            || label.coordinate.trigger_at != snapshot.context.as_of
        {
            return Err(conflict("validation_research_history_label").into());
        }
        // Before cloning the full original label, reserve its encoding, row overhead and
        // final canonical/hash workspaces. Counts below have at most usize::MAX's digits.
        let row_bound = budget(maximum, &[size(&label.label, maximum)?, 1024])?;
        let next = budget(maximum, &[encoded, row_bound])?;
        space(&[held, next, next, next])?;
        let row = observation(
            OriginalRow {
                ordinal,
                sample_id: &position.sample_id,
                sample_hash: &position.sample_hash,
                snapshot,
                stage,
                label: label.label.as_ref(),
            },
            &protected,
            target,
            visits,
            check,
        )?;
        encoded = budget(maximum, &[encoded, size(&row, maximum)?, 1])?;
        result.rows.push(row);
    }
    let counts = count_rows(&result.rows, visits, check)?;
    result.purpose_counts = counts.purposes;
    result.label_counts = counts.labels;
    result.overlap_physical_rows = counts.physical;
    result.overlap_unique_observations = counts.unique;
    result.visible_overlap_unique_observations = counts.visible;
    let bytes = size(&result, maximum)?;
    space(&[held, bytes, bytes, bytes])?;
    check()?;
    Ok(result)
}

#[derive(Debug, Default, PartialEq, Eq)]
struct Counts {
    purposes: [usize; 5],
    labels: [usize; 3],
    physical: usize,
    unique: usize,
    visible: usize,
}
fn count_rows(
    rows: &[ValidationResearchInputObservation],
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<Counts> {
    check()?;
    let mut counts = Counts::default();
    let mut all = BTreeSet::new();
    let mut visible = BTreeSet::new();
    for row in rows {
        tick(visits, 1, check)?;
        let purpose = row.stage.map_or(4, |s| {
            ResearchStage::ALL.iter().position(|x| *x == s).unwrap()
        });
        counts.purposes[purpose] += 1;
        let label_kind = row
            .label
            .as_ref()
            .map_or(2, |l| usize::from(l.value.is_none()));
        counts.labels[label_kind] += 1;
        counts.physical += usize::from(row.scope_source.is_some());
        if row.scope_source.is_some() {
            all.insert(&row.key);
            if row.label.as_ref().is_some_and(|l| l.value.is_some()) {
                visible.insert(&row.key);
            }
        }
    }
    counts.unique = all.len();
    counts.visible = visible.len();
    check()?;
    Ok(counts)
}

#[cfg(test)]
#[path = "validation_research_input_history_tests.rs"]
mod tests;
