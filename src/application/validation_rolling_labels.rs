//! Original complete label clocks. This projection neither refits labels nor admits rolling reuse.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    research_outcomes::ResearchOutcomeLabel,
    research_samples::{ResearchSampleCounts, ResearchSamplePosition},
    validation_dependencies::ValidationDependencySource,
    validation_dependency_projection::ValidationDependencyProjection,
};
use crate::domain::{
    outcome_measure::OutcomeStatus,
    outcome_version::OutcomeVersion,
    policy::content_hash,
    research_isolation::{ResearchInformationInterval, ResearchIsolatedSample},
    research_label_versions::{ResearchLabelCoordinate, ResearchVersionAbsence},
    research_labels::ResearchLabel,
    research_partitions::{
        ResearchPartitionAssignment, ResearchPartitionMembership, ResearchStage,
    },
    research_request::{ResearchIsolation, ResearchPartitions, ResearchTarget},
    state_inputs::conflict,
    validation_dependency_projection::ValidationDependencyObservation,
    validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

const VERSION: &str = "m4-validation-rolling-labels-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationRollingVersion {
    pub run_id: Uuid,
    pub result_hash: String,
    pub version: OutcomeVersion,
    pub knowledge_floor: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationRollingLabelClock {
    pub label_hash: String,
    pub selection_hash: String,
    pub version_index_hash: String,
    pub selection_rule_hash: String,
    pub label_read_as_of: DateTime<Utc>,
    pub selected: Option<ValidationRollingVersion>,
    pub absence: Option<ResearchVersionAbsence>,
    pub actual_label_end: Option<DateTime<Utc>>,
    pub status: Option<OutcomeStatus>,
    pub value_known: bool,
    pub required_evidence_available_at: Option<DateTime<Utc>>,
    pub outcome_available_at: Option<DateTime<Utc>>,
    /// An original audit clock; it does not silently replace the original temporal rule.
    pub latest_received_at: Option<DateTime<Utc>>,
    pub temporal_eligible: bool,
    pub research_eligible: bool,
    pub reasons: Vec<String>,
}
impl From<&ResearchLabel> for ValidationRollingLabelClock {
    fn from(label: &ResearchLabel) -> Self {
        Self {
            label_hash: label.content_hash.clone(),
            selection_hash: label.selection.content_hash.clone(),
            version_index_hash: label.selection.version_index_hash.clone(),
            selection_rule_hash: label.selection.rule_hash.clone(),
            label_read_as_of: label.selection.label_read_as_of,
            selected: label
                .selection
                .selected
                .as_ref()
                .map(|s| ValidationRollingVersion {
                    run_id: s.run_id,
                    result_hash: s.result_hash.clone(),
                    version: s.version.clone(),
                    knowledge_floor: s.version.knowledge_floor(),
                }),
            absence: label.selection.absence,
            actual_label_end: label.actual_label_end,
            status: label.status,
            value_known: label.value.is_some(),
            required_evidence_available_at: label.required_evidence_available_at,
            outcome_available_at: label.outcome_available_at,
            latest_received_at: label.latest_received_at,
            temporal_eligible: label.temporal_eligible,
            research_eligible: label.research_eligible,
            reasons: label.reasons.clone(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ValidationRollingLabelObservation {
    pub ordinal: usize,
    pub sample_id: String,
    pub sample_hash: String,
    pub observation_id: String,
    pub outcome_index: usize,
    pub stage: Option<ResearchStage>,
    pub coordinate: ResearchLabelCoordinate,
    /// None is outside the registered partitions, not a label with an unknown value or version.
    pub label: Option<ValidationRollingLabelClock>,
}

/// Only the actual complete original source and its immutable dependency projection can bind this.
/// ```compile_fail
/// let _: dx::application::validation_rolling_labels::ValidationRollingLabelSource = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn delete(p: &mut dx::application::validation_rolling_labels::ValidationRollingLabelSource) {
///     p.rows().clear();
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationRollingLabelSource {
    version: &'static str,
    source_hash: String,
    dependency_source_hash: String,
    projection_hash: String,
    preparation_hash: String,
    partition_hash: String,
    isolation_hash: String,
    dependency_hash: String,
    original_source_hash: String,
    outcomes_hash: String,
    target: ResearchTarget,
    partitions: ResearchPartitions,
    isolation: ResearchIsolation,
    original_counts: ResearchSampleCounts,
    rows: Vec<ValidationRollingLabelObservation>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
    #[serde(skip)]
    starting_visits: usize,
}
impl ValidationRollingLabelSource {
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
    pub fn dependency_source_hash(&self) -> &str {
        &self.dependency_source_hash
    }
    pub fn projection_hash(&self) -> &str {
        &self.projection_hash
    }
    pub fn preparation_hash(&self) -> &str {
        &self.preparation_hash
    }
    pub fn partition_hash(&self) -> &str {
        &self.partition_hash
    }
    pub fn isolation_hash(&self) -> &str {
        &self.isolation_hash
    }
    pub fn dependency_hash(&self) -> &str {
        &self.dependency_hash
    }
    pub fn original_source_hash(&self) -> &str {
        &self.original_source_hash
    }
    pub fn outcomes_hash(&self) -> &str {
        &self.outcomes_hash
    }
    pub fn target(&self) -> &ResearchTarget {
        &self.target
    }
    pub fn partitions(&self) -> &ResearchPartitions {
        &self.partitions
    }
    pub fn isolation(&self) -> &ResearchIsolation {
        &self.isolation
    }
    pub fn original_counts(&self) -> &ResearchSampleCounts {
        &self.original_counts
    }
    pub fn rows(&self) -> &[ValidationRollingLabelObservation] {
        &self.rows
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
    pub fn starting_reference_visits(&self) -> usize {
        self.starting_visits
    }
}

fn bytes(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_rolling_label_visits"))?;
    Ok(())
}

struct OriginalRow<'a> {
    ordinal: usize,
    position: &'a ResearchSamplePosition,
    partition: &'a ResearchPartitionAssignment,
    isolation: &'a ResearchIsolatedSample,
    projected: &'a ValidationDependencyObservation,
    outcome: &'a ResearchOutcomeLabel,
    target: &'a ResearchTarget,
}

fn project_row(row: OriginalRow<'_>) -> Result<ValidationRollingLabelObservation> {
    let OriginalRow {
        ordinal,
        position,
        partition,
        isolation,
        projected,
        outcome,
        target,
    } = row;
    let stage = match partition.membership {
        ResearchPartitionMembership::Assigned { stage, .. } => Some(stage),
        ResearchPartitionMembership::OutsideRegisteredIntervals {} => None,
    };
    outcome.coordinate.validate()?;
    if projected.ordinal != ordinal
        || projected.sample_id != position.sample_id
        || projected.sample_hash != position.sample_hash
        || partition.trigger.sample_id != position.sample_id
        || partition.trigger.trigger_at != outcome.coordinate.trigger_at
        || projected.snapshot_id != outcome.coordinate.snapshot_id
        || projected.isolation != *isolation
        || isolation.stage != stage
        || outcome.stage != stage
        || isolation.interval
            != ResearchInformationInterval::from_label(
                partition,
                isolation.interval.population_member,
                outcome.label.as_ref(),
            )?
        || outcome.label.as_ref().is_some_and(|label| {
            label.target != *target || label.selection.coordinate != outcome.coordinate
        })
    {
        return Err(conflict("validation_rolling_label_original_row").into());
    }
    Ok(ValidationRollingLabelObservation {
        ordinal,
        sample_id: position.sample_id.clone(),
        sample_hash: position.sample_hash.clone(),
        observation_id: projected.observation_id.clone(),
        outcome_index: position.outcome,
        stage,
        coordinate: outcome.coordinate.clone(),
        label: outcome
            .label
            .as_ref()
            .map(ValidationRollingLabelClock::from),
    })
}

/// `reserved` covers other live inputs, excluding this source (and its original models) and projection.
/// No selected result is looked up afresh or chosen relative to a later processing/query clock.
pub fn project_validation_rolling_labels(
    source: &ValidationDependencySource<'_>,
    projection: &ValidationDependencyProjection,
    previous_visits: usize,
    reserved: usize,
    check: Check<'_>,
) -> Result<ValidationRollingLabelSource> {
    check()?;
    let rules = ValidationRules::baseline();
    let original = source.original_source();
    let prepared = source.preparation();
    let n = prepared.samples.len();
    if n > rules.maximum_samples {
        return Err(capacity("validation_rolling_label_rows").into());
    }
    if source.source_hash() != projection.source_hash()
        || source.content_hash() != projection.dependency_source_hash()
        || n != projection.facts().rows.len()
        || n != prepared.counts.registered
    {
        return Err(conflict("validation_rolling_label_original_source").into());
    }
    let held = bytes(&[
        reserved,
        source.working_bytes()?,
        projection.retained_bytes(),
        SCRATCH,
    ])?;
    let mut visits = previous_visits;
    tick(&mut visits, check)?;
    let metadata = size(
        &(
            source.original_target(),
            &prepared.partitions.partitions,
            &prepared.isolation.policy,
            &prepared.counts,
        ),
        rules.maximum_frozen_bytes,
    )?;
    let mut upper = bytes(&[metadata, SCRATCH])?;
    for position in &prepared.samples {
        tick(&mut visits, check)?;
        let label = original
            .outcomes
            .labels
            .get(position.outcome)
            .ok_or_else(|| conflict("validation_rolling_label_position"))?;
        // Full original outcome encoding covers the clock projection; padding covers row roots.
        upper = bytes(&[upper, size(label, rules.maximum_frozen_bytes)?, 1024])?;
    }
    bytes(&[held, upper, upper, upper, upper, SCRATCH])?;
    let mut rows = Vec::with_capacity(n);
    for (ordinal, position) in prepared.samples.iter().enumerate() {
        tick(&mut visits, check)?;
        let missing = || conflict("validation_rolling_label_position");
        rows.push(project_row(OriginalRow {
            ordinal,
            position,
            partition: prepared
                .partitions
                .assignments
                .get(position.partition)
                .ok_or_else(missing)?,
            isolation: prepared
                .isolation
                .samples
                .get(position.isolation)
                .ok_or_else(missing)?,
            projected: &projection.facts().rows[ordinal],
            outcome: original
                .outcomes
                .labels
                .get(position.outcome)
                .ok_or_else(missing)?,
            target: source.original_target(),
        })?);
    }
    let mut out = ValidationRollingLabelSource {
        version: VERSION,
        source_hash: source.source_hash().into(),
        dependency_source_hash: source.content_hash().into(),
        projection_hash: projection.content_hash().into(),
        preparation_hash: source.preparation_hash().into(),
        partition_hash: prepared.partitions.content_hash.clone(),
        isolation_hash: prepared.isolation.content_hash.clone(),
        dependency_hash: prepared.dependencies.content_hash.clone(),
        original_source_hash: original.content_hash.clone(),
        outcomes_hash: original.outcomes.content_hash.clone(),
        target: source.original_target().clone(),
        partitions: prepared.partitions.partitions.clone(),
        isolation: prepared.isolation.policy.clone(),
        original_counts: prepared.counts.clone(),
        rows,
        content_hash: String::new(),
        retained: 0,
        visits: 0,
        starting_visits: previous_visits,
    };
    let encoded = size(&out, rules.maximum_frozen_bytes)?;
    if encoded > upper {
        return Err(capacity("validation_rolling_label_projection_size").into());
    }
    bytes(&[held, encoded, encoded, encoded, encoded, SCRATCH])?;
    tick(&mut visits, check)?;
    out.content_hash = content_hash(&(VERSION, &out))?;
    out.retained = bytes(&[encoded, encoded, SCRATCH])?;
    out.visits = visits;
    check()?;
    Ok(out)
}

#[cfg(test)]
#[path = "validation_rolling_labels_tests.rs"]
mod tests;
