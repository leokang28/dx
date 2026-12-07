//! Full-population isolation and dependency ledgers, followed by fixed sample batches.
use super::research_outcomes::ResearchOutcomeLabel;
use super::{error::Result, research_source_index::ResearchSourceIndex};
use crate::domain::{
    episode_contract::EpisodeSnapshot,
    policy::content_hash,
    research_candidates::ResearchCandidate,
    research_dependencies::{
        ResearchDependencyInput, ResearchDependencyLedger, ResearchDependencySample,
        group_dependencies,
    },
    research_isolation::{
        ResearchInformationInterval, ResearchIsolatedSample, ResearchIsolationLedger,
        isolate_samples,
    },
    research_partitions::{
        ResearchPartitionAssignment, ResearchPartitionLedger, ResearchStage, ResearchTrigger,
        partition_samples,
    },
    research_request::ResearchRunRequest,
    research_rules::ResearchRules,
    state_inputs::{bounded_encoding, conflict},
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchSamplePosition {
    pub sample_id: String,
    pub day: usize,
    pub candidate: usize,
    pub outcome: usize,
    pub partition: usize,
    pub isolation: usize,
    /// Dependency position is the global sample ordinal, never the batch-local ordinal.
    pub sample_hash: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchStageSampleCounts {
    pub registered: usize,
    pub population: usize,
    pub known_labels: usize,
    pub unknown_labels: usize,
    /// Exploratory time/policy eligibility only. This is neither fitted nor research-valid.
    pub partition_eligible: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchSampleCounts {
    pub registered: usize,
    pub population: usize,
    pub outside_population: usize,
    pub outside_partitions: usize,
    pub stages: BTreeMap<ResearchStage, ResearchStageSampleCounts>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchSampleBatchPlan {
    pub ordinal: usize,
    pub first_sample: usize,
    pub samples: usize,
    pub content_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchSamplePreparation {
    pub partitions: ResearchPartitionLedger,
    pub isolation: ResearchIsolationLedger,
    pub dependencies: ResearchDependencyLedger,
    /// Stable global sample-id order. All positions point into complete frozen inventories.
    pub samples: Vec<ResearchSamplePosition>,
    pub batches: Vec<ResearchSampleBatchPlan>,
    pub counts: ResearchSampleCounts,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedResearchSamples {
    pub build_fingerprint: String,
    pub source: ResearchSourceIndex,
    pub preparation: ResearchSamplePreparation,
    pub content_hash: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchSample {
    pub ordinal: usize,
    pub source_day_ordinal: usize,
    pub candidate: ResearchCandidate,
    pub partition: ResearchPartitionAssignment,
    pub outcome: ResearchOutcomeLabel,
    pub isolation: ResearchIsolatedSample,
    pub dependency: ResearchDependencySample,
    pub content_hash: String,
}
impl ResearchSample {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        bounded_encoding(self, rules.maximum_sample_bytes)?;
        Ok(content_hash(&(
            "research-sample-v1",
            self.ordinal,
            self.source_day_ordinal,
            &self.candidate,
            &self.partition,
            &self.outcome,
            &self.isolation,
            &self.dependency,
        ))?)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchSampleBatch {
    pub preparation_hash: String,
    pub source_index_hash: String,
    pub ordinal: usize,
    pub samples: Vec<ResearchSample>,
    pub content_hash: String,
}

impl ResearchSampleBatch {
    pub fn fingerprint(&self, rules: &ResearchRules) -> Result<String> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_batch_bytes)?;
        batch_hash(
            &self.source_index_hash,
            self.ordinal,
            &self
                .samples
                .iter()
                .map(|s| s.content_hash.as_str())
                .collect::<Vec<_>>(),
        )
    }

    /// Bind stored or transferred rows to a previously validated frozen preparation.
    pub fn validate_against(
        &self,
        prepared: &PreparedResearchSamples,
        rules: &ResearchRules,
    ) -> Result<()> {
        let plan = prepared
            .preparation
            .batches
            .get(self.ordinal)
            .ok_or_else(|| conflict("research_batch_ordinal"))?;
        if prepared.content_hash != prepared.root_hash()?
            || self.preparation_hash != prepared.content_hash
            || self.source_index_hash != prepared.source.content_hash
            || self.samples.len() != plan.samples
            || self.samples.is_empty()
            || self.samples.len() > rules.batch_size
            || self.ordinal != plan.ordinal
            || self.content_hash != self.fingerprint(rules)?
            || self.content_hash != plan.content_hash
        {
            return Err(conflict("research_batch_contract").into());
        }
        for (offset, row) in self.samples.iter().enumerate() {
            let ordinal = plan
                .first_sample
                .checked_add(offset)
                .ok_or_else(|| conflict("research_batch_range"))?;
            let position = prepared
                .preparation
                .samples
                .get(ordinal)
                .ok_or_else(|| conflict("research_batch_range"))?;
            if row.ordinal != ordinal
                || row.candidate.sample_id != position.sample_id
                || row.content_hash != position.sample_hash
                || row.content_hash != row.fingerprint(rules)?
            {
                return Err(conflict("research_batch_sample").into());
            }
        }
        Ok(())
    }
}

fn batch_hash(source_hash: &str, ordinal: usize, hashes: &[&str]) -> Result<String> {
    Ok(content_hash(&(
        "research-sample-batch-v1",
        source_hash,
        ordinal,
        hashes,
    ))?)
}

impl PreparedResearchSamples {
    pub fn fingerprint(&self, request: &ResearchRunRequest) -> Result<String> {
        bounded_encoding(self, request.rules.maximum_frozen_bytes)?;
        self.root_hash()
    }

    fn root_hash(&self) -> Result<String> {
        Ok(content_hash(&(
            "research-prepared-samples-v1",
            &self.build_fingerprint,
            &self.source.content_hash,
            &self.preparation,
        ))?)
    }

    pub fn validate(&self, request: &ResearchRunRequest) -> Result<()> {
        self.source.validate(request, &self.build_fingerprint)?;
        if self.content_hash != self.fingerprint(request)?
            || self.preparation != derive_samples(request, &self.source)?
        {
            return Err(conflict("research_prepared_samples").into());
        }
        Ok(())
    }

    /// Call validate once after deserializing the frozen preparation, before reading any batches.
    /// Each batch still checks the actual row hashes against its immutable plan.
    pub fn batch(&self, ordinal: usize, rules: &ResearchRules) -> Result<ResearchSampleBatch> {
        rules.validate()?;
        bounded_encoding(self, rules.maximum_frozen_bytes)?;
        if self.content_hash != self.root_hash()? {
            return Err(conflict("research_prepared_samples").into());
        }
        let plan = self
            .preparation
            .batches
            .get(ordinal)
            .filter(|p| p.ordinal == ordinal)
            .ok_or_else(|| conflict("research_batch_ordinal"))?;
        let end = plan
            .first_sample
            .checked_add(plan.samples)
            .ok_or_else(|| conflict("research_batch_range"))?;
        let positions = self
            .preparation
            .samples
            .get(plan.first_sample..end)
            .ok_or_else(|| conflict("research_batch_range"))?;
        if plan.samples == 0
            || plan.samples > rules.batch_size
            || plan.first_sample != ordinal * rules.batch_size
        {
            return Err(conflict("research_batch_range").into());
        }
        let snapshots = snapshot_index(&self.source);
        let mut samples = Vec::with_capacity(positions.len());
        let mut remaining = rules.maximum_batch_bytes;
        for (offset, position) in positions.iter().enumerate() {
            let sample = materialize(
                plan.first_sample + offset,
                position,
                &self.source,
                &self.preparation,
                &snapshots,
                rules,
            )?;
            if sample.content_hash != position.sample_hash {
                return Err(conflict("research_batch_sample").into());
            }
            let bytes = serde_json::to_vec(&sample)
                .map_err(|_| conflict("research_sample_encoding"))?
                .len();
            remaining = remaining
                .checked_sub(bytes)
                .ok_or_else(|| super::history_inputs::capacity("research_batch_bytes"))?;
            samples.push(sample);
        }
        let hashes = samples
            .iter()
            .map(|s| s.content_hash.as_str())
            .collect::<Vec<_>>();
        let hash = batch_hash(&self.source.content_hash, ordinal, &hashes)?;
        if hash != plan.content_hash {
            return Err(conflict("research_batch_plan").into());
        }
        let result = ResearchSampleBatch {
            preparation_hash: self.content_hash.clone(),
            source_index_hash: self.source.content_hash.clone(),
            ordinal,
            samples,
            content_hash: hash,
        };
        bounded_encoding(&result, rules.maximum_batch_bytes)?;
        Ok(result)
    }
}

pub fn prepare_samples(
    request: &ResearchRunRequest,
    source: ResearchSourceIndex,
    build: &str,
) -> Result<PreparedResearchSamples> {
    source.validate(request, build)?;
    let preparation = derive_samples(request, &source)?;
    let mut result = PreparedResearchSamples {
        build_fingerprint: build.into(),
        source,
        preparation,
        content_hash: "0".repeat(64),
    };
    result.content_hash = result.fingerprint(request)?;
    Ok(result)
}

fn snapshot_index(source: &ResearchSourceIndex) -> BTreeMap<&str, &EpisodeSnapshot> {
    source
        .lineage
        .snapshots
        .iter()
        .map(|s| (s.snapshot_id.as_str(), s))
        .collect()
}

fn derive_samples(
    request: &ResearchRunRequest,
    source: &ResearchSourceIndex,
) -> Result<ResearchSamplePreparation> {
    let rules = &request.rules;
    let candidates = source
        .candidates
        .iter()
        .enumerate()
        .flat_map(|(d, day)| {
            day.samples
                .iter()
                .enumerate()
                .map(move |(c, s)| (s.sample_id.as_str(), (d, c)))
        })
        .collect::<BTreeMap<_, _>>();
    let outcomes = source
        .outcomes
        .labels
        .iter()
        .enumerate()
        .map(|(i, l)| {
            (
                (
                    l.coordinate.episode_run_id,
                    l.coordinate.snapshot_id.as_str(),
                ),
                i,
            )
        })
        .collect::<BTreeMap<_, _>>();
    let triggers = candidates
        .iter()
        .map(|(id, (d, _))| ResearchTrigger {
            sample_id: (*id).into(),
            trigger_at: source.candidates[*d].source.as_of,
        })
        .collect::<Vec<_>>();
    let partitions = partition_samples(&request.partitions, &triggers, rules)?;
    let mut intervals = Vec::with_capacity(candidates.len());
    for assignment in &partitions.assignments {
        let &(d, c) = candidates
            .get(assignment.trigger.sample_id.as_str())
            .ok_or_else(|| conflict("research_sample_candidate"))?;
        let day = &source.candidates[d];
        let candidate = &day.samples[c];
        let label = &source.outcomes.labels[*outcomes
            .get(&(day.source.episode_run_id, candidate.snapshot_id.as_str()))
            .ok_or_else(|| conflict("research_sample_outcome"))?];
        intervals.push(ResearchInformationInterval::from_label(
            assignment,
            candidate.population_member,
            label.label.as_ref(),
        )?);
    }
    let isolation = isolate_samples(
        &request.partitions,
        &request.isolation,
        &source.calendar,
        &intervals,
        rules,
    )?;
    let inputs = candidates
        .iter()
        .map(|(id, (d, c))| ResearchDependencyInput {
            sample_id: (*id).into(),
            snapshot_id: source.candidates[*d].samples[*c].snapshot_id.clone(),
        })
        .collect::<Vec<_>>();
    let dependencies = group_dependencies(
        &inputs,
        &source.lineage.snapshots,
        &isolation,
        &source.calendar,
        rules,
    )?;
    let partition_positions = partitions
        .assignments
        .iter()
        .enumerate()
        .map(|(i, p)| (p.trigger.sample_id.clone(), i))
        .collect::<BTreeMap<_, _>>();
    let isolation_positions = isolation
        .samples
        .iter()
        .enumerate()
        .map(|(i, s)| (s.interval.sample_id.clone(), i))
        .collect::<BTreeMap<_, _>>();
    let mut result = ResearchSamplePreparation {
        partitions,
        isolation,
        dependencies,
        samples: vec![],
        batches: vec![],
        counts: ResearchSampleCounts {
            registered: source.counts.registered_samples,
            population: source.counts.population_samples,
            outside_population: source.counts.excluded_samples,
            outside_partitions: 0,
            stages: ResearchStage::ALL
                .into_iter()
                .map(|s| (s, ResearchStageSampleCounts::default()))
                .collect(),
        },
    };
    let snapshots = snapshot_index(source);
    let mut row_bytes = Vec::with_capacity(result.dependencies.samples.len());
    for ordinal in 0..result.dependencies.samples.len() {
        let id = &result.dependencies.samples[ordinal].input.sample_id;
        let &(d, c) = candidates
            .get(id.as_str())
            .ok_or_else(|| conflict("research_sample_candidate"))?;
        let day = &source.candidates[d];
        let candidate = &day.samples[c];
        let mut position = ResearchSamplePosition {
            sample_id: id.clone(),
            day: d,
            candidate: c,
            outcome: *outcomes
                .get(&(day.source.episode_run_id, candidate.snapshot_id.as_str()))
                .ok_or_else(|| conflict("research_sample_outcome"))?,
            partition: *partition_positions
                .get(id)
                .ok_or_else(|| conflict("research_sample_partition"))?,
            isolation: *isolation_positions
                .get(id)
                .ok_or_else(|| conflict("research_sample_isolation"))?,
            sample_hash: "0".repeat(64),
        };
        let row = materialize(ordinal, &position, source, &result, &snapshots, rules)?;
        row_bytes.push(
            serde_json::to_vec(&row)
                .map_err(|_| conflict("research_sample_encoding"))?
                .len(),
        );
        position.sample_hash = row.content_hash;
        if let Some(stage) = row.isolation.stage {
            let counts = result.counts.stages.get_mut(&stage).unwrap();
            counts.registered += 1;
            counts.population += usize::from(row.candidate.population_member);
            if row
                .outcome
                .label
                .as_ref()
                .is_some_and(|l| l.value.is_some())
            {
                counts.known_labels += 1;
            } else {
                counts.unknown_labels += 1;
            }
            counts.partition_eligible += usize::from(row.isolation.partition_eligible);
        } else {
            result.counts.outside_partitions += 1;
        }
        result.samples.push(position);
    }
    if result.samples.len() != source.counts.registered_samples {
        return Err(conflict("research_sample_complete_count").into());
    }
    for (ordinal, chunk) in result.samples.chunks(rules.batch_size).enumerate() {
        let first = ordinal * rules.batch_size;
        // Preflight the exact serialized envelope plus every full row and separator.
        let envelope = ResearchSampleBatch {
            preparation_hash: "0".repeat(64),
            source_index_hash: source.content_hash.clone(),
            ordinal,
            samples: vec![],
            content_hash: "0".repeat(64),
        };
        let size = serde_json::to_vec(&envelope)
            .map_err(|_| conflict("research_batch_encoding"))?
            .len();
        let size = row_bytes[first..first + chunk.len()]
            .iter()
            .try_fold(size + chunk.len() - 1, |n, b| n.checked_add(*b))
            .ok_or_else(|| super::history_inputs::capacity("research_batch_bytes"))?;
        if size > rules.maximum_batch_bytes {
            return Err(super::history_inputs::capacity("research_batch_bytes").into());
        }
        result.batches.push(ResearchSampleBatchPlan {
            ordinal,
            first_sample: ordinal * rules.batch_size,
            samples: chunk.len(),
            content_hash: batch_hash(
                &source.content_hash,
                ordinal,
                &chunk
                    .iter()
                    .map(|p| p.sample_hash.as_str())
                    .collect::<Vec<_>>(),
            )?,
        });
    }
    if result.batches.len() > rules.maximum_batches {
        return Err(super::history_inputs::capacity("research_sample_batches").into());
    }
    bounded_encoding(&result, rules.maximum_frozen_bytes)?;
    Ok(result)
}

fn materialize(
    ordinal: usize,
    position: &ResearchSamplePosition,
    source: &ResearchSourceIndex,
    preparation: &ResearchSamplePreparation,
    snapshots: &BTreeMap<&str, &EpisodeSnapshot>,
    rules: &ResearchRules,
) -> Result<ResearchSample> {
    let day = source
        .candidates
        .get(position.day)
        .ok_or_else(|| conflict("research_sample_day"))?;
    let candidate = day
        .samples
        .get(position.candidate)
        .filter(|c| c.sample_id == position.sample_id)
        .ok_or_else(|| conflict("research_sample_candidate"))?;
    let snapshot = snapshots
        .get(candidate.snapshot_id.as_str())
        .ok_or_else(|| conflict("research_sample_snapshot"))?;
    let partition = preparation
        .partitions
        .assignments
        .get(position.partition)
        .filter(|p| p.trigger.sample_id == position.sample_id)
        .ok_or_else(|| conflict("research_sample_partition"))?;
    let outcome = source
        .outcomes
        .labels
        .get(position.outcome)
        .filter(|l| {
            l.coordinate.episode_run_id == day.source.episode_run_id
                && l.coordinate.snapshot_id == candidate.snapshot_id
        })
        .ok_or_else(|| conflict("research_sample_outcome"))?;
    let isolation = preparation
        .isolation
        .samples
        .get(position.isolation)
        .filter(|s| s.interval.sample_id == position.sample_id)
        .ok_or_else(|| conflict("research_sample_isolation"))?;
    let dependency = preparation
        .dependencies
        .samples
        .get(ordinal)
        .filter(|s| {
            s.input.sample_id == position.sample_id && s.input.snapshot_id == candidate.snapshot_id
        })
        .ok_or_else(|| conflict("research_sample_dependency"))?;
    let mut result = ResearchSample {
        ordinal,
        source_day_ordinal: position.day,
        candidate: ResearchCandidate {
            sample_id: candidate.sample_id.clone(),
            snapshot: (**snapshot).clone(),
            population_member: candidate.population_member,
            discovery_path: candidate.discovery_path,
            exclusions: candidate.exclusions.clone(),
            registration_notes: candidate.registration_notes.clone(),
        },
        partition: partition.clone(),
        outcome: outcome.clone(),
        isolation: isolation.clone(),
        dependency: dependency.clone(),
        content_hash: "0".repeat(64),
    };
    result.content_hash = result.fingerprint(rules)?;
    Ok(result)
}
