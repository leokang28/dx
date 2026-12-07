//! Bounded sample/exclusion pages and streaming completeness checks.
use super::{
    error::Result,
    research_queries::{ResearchReadContext, ResearchView},
    research_samples::{ResearchSampleBatch, ResearchSampleCounts, ResearchStageSampleCounts},
};
use crate::domain::{
    research_dependencies::ResearchDependencySample,
    research_isolation::ResearchIsolatedSample,
    research_labels::ResearchLabel,
    research_partitions::{ResearchPartitionAssignment, ResearchStage},
    state_inputs::{bounded_encoding, conflict},
};
use serde::{Deserialize, Serialize};

/// Transport envelope only; the registered sample/batch limits remain unchanged.
pub const RESEARCH_PAGE_BYTES: usize = 160 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchPageRequest {
    pub context: ResearchReadContext,
    pub batch: usize,
}
impl ResearchPageRequest {
    pub fn validate(&self) -> Result<()> {
        self.context.validate()?;
        if self.batch >= self.context.through_batches {
            return Err(conflict("research_page_ordinal").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchSamplePage {
    pub context: ResearchReadContext,
    pub next_batch: Option<usize>,
    pub batch: ResearchSampleBatch,
}
impl ResearchSamplePage {
    pub fn new(view: &ResearchView, batch: ResearchSampleBatch) -> Result<Self> {
        let next = batch
            .ordinal
            .checked_add(1)
            .filter(|n| *n < view.batches.len());
        let page = Self {
            context: view.context.clone(),
            next_batch: next,
            batch,
        };
        page.validate_against(view)?;
        Ok(page)
    }
    pub fn validate_against(&self, view: &ResearchView) -> Result<()> {
        bounded_encoding(self, RESEARCH_PAGE_BYTES)?;
        view.validate()?;
        let rules = &view.configuration.rules;
        let plan = &view
            .batches
            .get(self.batch.ordinal)
            .ok_or_else(|| conflict("research_page_ordinal"))?
            .plan;
        if self.context != view.context
            || self.next_batch
                != self
                    .batch
                    .ordinal
                    .checked_add(1)
                    .filter(|n| *n < view.batches.len())
            || self.batch.preparation_hash != self.context.preparation_hash
            || self.batch.source_index_hash != self.context.source_index_hash
            || self.batch.samples.len() != plan.samples
            || self.batch.content_hash != plan.content_hash
            || self.batch.content_hash != self.batch.fingerprint(rules)?
        {
            return Err(conflict("research_sample_page").into());
        }
        let mut previous: Option<&str> = None;
        for (offset, row) in self.batch.samples.iter().enumerate() {
            if row.ordinal != plan.first_sample + offset
                || row.content_hash != row.fingerprint(rules)?
                || previous.is_some_and(|id| id >= row.candidate.sample_id.as_str())
            {
                return Err(conflict("research_page_sample").into());
            }
            previous = Some(&row.candidate.sample_id);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchExcludedSample {
    pub ordinal: usize,
    pub sample_id: String,
    pub sample_hash: String,
    pub partition: ResearchPartitionAssignment,
    pub label: Option<ResearchLabel>,
    pub isolation: ResearchIsolatedSample,
    pub dependency: ResearchDependencySample,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchExclusionPage {
    pub context: ResearchReadContext,
    pub batch: usize,
    pub source_batch_hash: String,
    pub scanned_samples: usize,
    pub next_batch: Option<usize>,
    /// Partition eligibility only. Research validity remains a separate field in labels.
    pub excluded: Vec<ResearchExcludedSample>,
}
impl ResearchExclusionPage {
    pub fn from_samples(view: &ResearchView, page: &ResearchSamplePage) -> Result<Self> {
        page.validate_against(view)?;
        let excluded = page
            .batch
            .samples
            .iter()
            .filter(|row| !row.isolation.partition_eligible)
            .map(|row| ResearchExcludedSample {
                ordinal: row.ordinal,
                sample_id: row.candidate.sample_id.clone(),
                sample_hash: row.content_hash.clone(),
                partition: row.partition.clone(),
                label: row.outcome.label.clone(),
                isolation: row.isolation.clone(),
                dependency: row.dependency.clone(),
            })
            .collect();
        let result = Self {
            context: page.context.clone(),
            batch: page.batch.ordinal,
            source_batch_hash: page.batch.content_hash.clone(),
            scanned_samples: page.batch.samples.len(),
            next_batch: page.next_batch,
            excluded,
        };
        bounded_encoding(&result, RESEARCH_PAGE_BYTES)?;
        Ok(result)
    }
    /// A projection alone cannot prove it omitted no exclusion. Complete exports
    /// compare it with the original, hash-verified full sample page.
    pub fn validate_against_samples(
        &self,
        view: &ResearchView,
        page: &ResearchSamplePage,
    ) -> Result<()> {
        bounded_encoding(self, RESEARCH_PAGE_BYTES)?;
        if *self != Self::from_samples(view, page)? {
            return Err(conflict("research_exclusion_page").into());
        }
        Ok(())
    }
}

/// Keeps only counters and the last stable id; callers can stream each verified page to disk.
#[derive(Clone)]
pub struct ResearchPageProgress<'a> {
    view: &'a ResearchView,
    next: usize,
    last_id: Option<String>,
    counts: ResearchSampleCounts,
}

#[derive(Serialize)]
pub(super) struct ResearchPageContinuation {
    context: ResearchReadContext,
    next: usize,
    last_id: Option<String>,
    counts: ResearchSampleCounts,
}
impl ResearchPageContinuation {
    pub(super) fn resume(self, view: &ResearchView) -> Result<ResearchPageProgress<'_>> {
        if self.context != view.context || self.next > view.batches.len() {
            return Err(conflict("research_page_continuation").into());
        }
        view.validate()?;
        Ok(ResearchPageProgress {
            view,
            next: self.next,
            last_id: self.last_id,
            counts: self.counts,
        })
    }
}
impl<'a> ResearchPageProgress<'a> {
    pub(super) fn continuation_bytes(&self, maximum: usize) -> Result<usize> {
        Ok(crate::domain::state_inputs::encoded_size(
            &(&self.view.context, self.next, &self.last_id, &self.counts),
            maximum,
        )?)
    }
    // The evaluation cursor reserves the context copy before calling this move.
    pub(super) fn into_continuation(self) -> ResearchPageContinuation {
        ResearchPageContinuation {
            context: self.view.context.clone(),
            next: self.next,
            last_id: self.last_id,
            counts: self.counts,
        }
    }
    pub(crate) fn retained_bytes(&self, maximum: usize) -> Result<usize> {
        Ok(crate::domain::state_inputs::encoded_size(
            &(&self.next, &self.last_id, &self.counts),
            maximum,
        )?)
    }
    pub fn new(view: &'a ResearchView) -> Result<Self> {
        view.validate()?;
        Ok(Self {
            view,
            next: 0,
            last_id: None,
            counts: ResearchSampleCounts {
                registered: 0,
                population: 0,
                outside_population: 0,
                outside_partitions: 0,
                stages: ResearchStage::ALL
                    .into_iter()
                    .map(|s| (s, ResearchStageSampleCounts::default()))
                    .collect(),
            },
        })
    }
    pub fn accept(&mut self, page: &ResearchSamplePage) -> Result<()> {
        page.validate_against(self.view)?;
        if page.batch.ordinal != self.next {
            return Err(conflict("research_page_sequence").into());
        }
        let mut last = self.last_id.clone();
        let mut counts = self.counts.clone();
        for row in &page.batch.samples {
            if last
                .as_ref()
                .is_some_and(|id| id >= &row.candidate.sample_id)
            {
                return Err(conflict("research_page_sample_order").into());
            }
            last = Some(row.candidate.sample_id.clone());
            counts.registered += 1;
            counts.population += usize::from(row.candidate.population_member);
            counts.outside_population += usize::from(!row.candidate.population_member);
            if let Some(stage) = row.isolation.stage {
                let stage = counts
                    .stages
                    .get_mut(&stage)
                    .expect("all four stages initialized");
                stage.registered += 1;
                stage.population += usize::from(row.candidate.population_member);
                if row
                    .outcome
                    .label
                    .as_ref()
                    .is_some_and(|l| l.value.is_some())
                {
                    stage.known_labels += 1;
                } else {
                    stage.unknown_labels += 1;
                }
                stage.partition_eligible += usize::from(row.isolation.partition_eligible);
            } else {
                counts.outside_partitions += 1;
            }
        }
        self.last_id = last;
        self.counts = counts;
        self.next += 1;
        Ok(())
    }
    pub fn accept_with_exclusions(
        &mut self,
        page: &ResearchSamplePage,
        exclusions: &ResearchExclusionPage,
    ) -> Result<()> {
        exclusions.validate_against_samples(self.view, page)?;
        self.accept(page)
    }
    pub fn finish(self) -> Result<ResearchSampleCounts> {
        if self.next != self.view.batches.len()
            || self.counts.registered != self.view.committed_samples
            || (self.view.batches.len() == self.view.expected_batches
                && self.counts != self.view.counts)
        {
            return Err(conflict("research_pages_incomplete").into());
        }
        Ok(self.counts)
    }
}

pub trait ResearchPageRepository {
    fn research_sample_page(
        &self,
        request: &ResearchPageRequest,
    ) -> impl Future<Output = Result<ResearchSamplePage>> + Send;
    fn research_exclusion_page(
        &self,
        request: &ResearchPageRequest,
    ) -> impl Future<Output = Result<ResearchExclusionPage>> + Send;
}
