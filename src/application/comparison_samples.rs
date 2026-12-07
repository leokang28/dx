//! Complete feature ledger assembled one verified original page at a time.
use super::{
    comparison_request::ComparisonRequest,
    error::Result,
    research_outcomes::ResearchOutcomeLabel,
    research_pages::{ResearchPageProgress, ResearchSamplePage},
    research_queries::{ResearchReadContext, ResearchView},
    research_samples::{ResearchSample, ResearchSampleCounts},
};
use crate::domain::{
    comparison_features::{
        COMPARISON_FEATURE_VERSION, ComparisonFeatureCell, ComparisonFeatureContext,
        ComparisonFeatureDefinition, ComparisonSourceReference, validate_feature_definitions,
    },
    comparison_rules::ComparisonRules,
    error::DomainError,
    policy::content_hash,
    research_dependencies::ResearchDependencySample,
    research_isolation::ResearchIsolatedSample,
    research_partitions::ResearchPartitionAssignment,
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::Write};

fn conflict(field: &str) -> DomainError {
    DomainError::new(
        "context_conflict",
        field,
        "comparison ledger differs from complete original samples",
    )
}

#[track_caller]
pub(crate) fn size(value: &impl Serialize, maximum: usize) -> Result<usize> {
    struct Counter {
        bytes: usize,
        maximum: usize,
    }
    impl Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.bytes = self
                .bytes
                .checked_add(bytes.len())
                .filter(|n| *n <= self.maximum)
                .ok_or_else(|| std::io::Error::other("comparison capacity"))?;
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter { bytes: 0, maximum };
    let caller = std::panic::Location::caller();
    serde_json::to_writer(&mut counter, value).map_err(|_| {
        tracing::debug!(target: "dx::comparison", phase="retained_budget_exceeded", maximum_bytes=maximum, encoded_prefix_bytes=counter.bytes, caller=%caller);
        DomainError::new(
            "capacity_exceeded",
            "comparison_ledger_bytes",
            "complete ledger exceeds registered byte budget",
        )
    })?;
    Ok(counter.bytes)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonFeatureInput {
    pub sample_id: String,
    pub cells: Vec<ComparisonFeatureCell>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonSampleBinding {
    pub ordinal: usize,
    pub sample_id: String,
    pub original_sample_hash: String,
    pub snapshot_id: String,
    pub episode_id: String,
    pub context: ComparisonFeatureContext,
    pub member_count: usize,
    pub members_hash: String,
    pub population_member: bool,
    pub partition: ResearchPartitionAssignment,
    pub outcome: ResearchOutcomeLabel,
    pub isolation: ResearchIsolatedSample,
    pub dependency: ResearchDependencySample,
}
impl ComparisonSampleBinding {
    /// The caller binds this body to a verified original publication page.
    pub fn from_sample(sample: &ResearchSample) -> Result<Self> {
        if sample.content_hash != sample.fingerprint(&ResearchRules::baseline())? {
            return Err(conflict("comparison_original_sample").into());
        }
        let snapshot = &sample.candidate.snapshot;
        let context = ComparisonFeatureContext {
            trigger_at: snapshot.context.as_of,
            mode: snapshot.context.mode,
            provenance: snapshot.observation.provenance,
        };
        context.validate()?;
        Ok(Self {
            ordinal: sample.ordinal,
            sample_id: sample.candidate.sample_id.clone(),
            original_sample_hash: sample.content_hash.clone(),
            snapshot_id: snapshot.snapshot_id.clone(),
            episode_id: snapshot.episode_id.clone(),
            context,
            member_count: snapshot.observation.members.len(),
            members_hash: content_hash(&snapshot.observation.members)?,
            population_member: sample.candidate.population_member,
            partition: sample.partition.clone(),
            outcome: sample.outcome.clone(),
            isolation: sample.isolation.clone(),
            dependency: sample.dependency.clone(),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonSampleFeatures {
    pub original: ComparisonSampleBinding,
    pub schema_hash: String,
    pub cells: Vec<ComparisonFeatureCell>,
    /// Does not include labels, partition eligibility or later dependence evidence.
    pub feature_hash: String,
    pub content_hash: String,
}
impl ComparisonSampleFeatures {
    pub fn feature_fingerprint(&self) -> Result<String> {
        bounded_encoding(self, ComparisonRules::baseline().maximum_sample_bytes)?;
        let original = &self.original;
        Ok(content_hash(&(
            "comparison-sample-features-v1",
            &self.schema_hash,
            &original.sample_id,
            &original.snapshot_id,
            &original.episode_id,
            &original.context,
            original.member_count,
            &original.members_hash,
            &self.cells,
        ))?)
    }

    pub fn fingerprint(&self) -> Result<String> {
        bounded_encoding(self, ComparisonRules::baseline().maximum_sample_bytes)?;
        Ok(content_hash(&(
            "comparison-bound-sample-v1",
            &self.original,
            &self.feature_hash,
        ))?)
    }

    pub fn validate_against(
        &self,
        original: &ResearchSample,
        schema_hash: &str,
        definitions: &[ComparisonFeatureDefinition],
        sources: &BTreeMap<String, ComparisonSourceReference>,
        rules: &ComparisonRules,
    ) -> Result<()> {
        rules.validate()?;
        validate_feature_definitions(definitions, rules)?;
        if self.original != ComparisonSampleBinding::from_sample(original)?
            || self.schema_hash != schema_hash
            || schema_hash != content_hash(&(COMPARISON_FEATURE_VERSION, definitions))?
            || self.cells.len() != definitions.len()
            || self.feature_hash != self.feature_fingerprint()?
            || self.content_hash != self.fingerprint()?
        {
            return Err(conflict("comparison_sample_binding").into());
        }
        for (cell, definition) in self.cells.iter().zip(definitions) {
            cell.validate(definition, sources, &self.original.context, rules)?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonFeatureLedger {
    pub original: ResearchReadContext,
    pub request_hash: String,
    pub schema_version: String,
    pub schema_hash: String,
    pub definitions: Vec<ComparisonFeatureDefinition>,
    pub sources: BTreeMap<String, ComparisonSourceReference>,
    pub counts: ResearchSampleCounts,
    pub samples: Vec<ComparisonSampleFeatures>,
    pub content_hash: String,
}
impl ComparisonFeatureLedger {
    pub fn fingerprint(&self) -> Result<String> {
        size(self, ComparisonRules::baseline().maximum_frozen_bytes)?;
        Ok(content_hash(&(
            "comparison-feature-ledger-v1",
            &self.original,
            &self.request_hash,
            &self.schema_version,
            &self.schema_hash,
            &self.definitions,
            &self.sources,
            &self.counts,
            &self.samples,
        ))?)
    }
}

pub struct ComparisonLedgerBuilder<'a> {
    request: &'a ComparisonRequest,
    progress: ResearchPageProgress<'a>,
    ledger: ComparisonFeatureLedger,
    remaining: usize,
}
impl<'a> ComparisonLedgerBuilder<'a> {
    /// Source adapters must construct registered definitions and verify every actual source body.
    pub fn new(
        request: &'a ComparisonRequest,
        view: &'a ResearchView,
        build: &str,
        definitions: Vec<ComparisonFeatureDefinition>,
        sources: BTreeMap<String, ComparisonSourceReference>,
    ) -> Result<Self> {
        request.validate_original(view)?;
        validate_feature_definitions(&definitions, &request.rules)?;
        size(&sources, request.rules.maximum_frozen_bytes)?;
        let origin = view
            .capabilities
            .sources
            .first()
            .ok_or_else(|| conflict("comparison_original_provenance"))?;
        for (identity, source) in &sources {
            source.validate_for(&ComparisonFeatureContext {
                trigger_at: view.context.read_as_of,
                mode: origin.mode,
                provenance: origin.provenance,
            })?;
            if source.fingerprint()? != *identity {
                return Err(conflict("comparison_source_inventory").into());
            }
        }
        let ledger = ComparisonFeatureLedger {
            original: view.context.clone(),
            request_hash: request.business_hash(build)?,
            schema_version: COMPARISON_FEATURE_VERSION.into(),
            schema_hash: content_hash(&(COMPARISON_FEATURE_VERSION, &definitions))?,
            definitions,
            sources,
            counts: view.counts.clone(),
            samples: Vec::new(),
            content_hash: "0".repeat(64),
        };
        let remaining =
            request.rules.maximum_frozen_bytes - size(&ledger, request.rules.maximum_frozen_bytes)?;
        Ok(Self {
            request,
            progress: ResearchPageProgress::new(view)?,
            ledger,
            remaining,
        })
    }

    /// Each call consumes exactly one original page, including all excluded/unknown rows.
    /// Rejection leaves progress and the accepted prefix unchanged.
    pub fn accept(
        &mut self,
        page: &ResearchSamplePage,
        inputs: Vec<ComparisonFeatureInput>,
    ) -> Result<()> {
        self.accept_reserved(page, inputs, 0)
    }

    pub(crate) fn retained_bytes(&self) -> usize {
        self.request.rules.maximum_frozen_bytes - self.remaining
    }

    /// The enclosing source reader also retains its pending values and original page.
    pub(crate) fn accept_reserved(
        &mut self,
        page: &ResearchSamplePage,
        inputs: Vec<ComparisonFeatureInput>,
        reserved: usize,
    ) -> Result<()> {
        let rules = &self.request.rules;
        let mut remaining = self
            .remaining
            .checked_sub(reserved)
            .ok_or_else(|| super::history_inputs::capacity("comparison_ledger_workspace"))?;
        let mut pending = size(&inputs, rules.maximum_batch_bytes.min(remaining))?;
        if inputs.len() != page.batch.samples.len() || inputs.len() > rules.batch_size {
            return Err(conflict("comparison_page_population").into());
        }
        let mut rows = Vec::with_capacity(inputs.len());
        for (offset, (sample, input)) in page.batch.samples.iter().zip(inputs).enumerate() {
            pending -= size(&input, rules.maximum_sample_bytes)? + usize::from(offset > 0);
            if input.sample_id != sample.candidate.sample_id {
                return Err(conflict("comparison_page_sample_order").into());
            }
            let ComparisonFeatureInput { sample_id, cells } = input;
            drop(sample_id);
            let mut row = ComparisonSampleFeatures {
                original: ComparisonSampleBinding::from_sample(sample)?,
                schema_hash: self.ledger.schema_hash.clone(),
                cells,
                feature_hash: "0".repeat(64),
                content_hash: "0".repeat(64),
            };
            row.feature_hash = row.feature_fingerprint()?;
            row.content_hash = row.fingerprint()?;
            row.validate_against(
                sample,
                &self.ledger.schema_hash,
                &self.ledger.definitions,
                &self.ledger.sources,
                rules,
            )?;
            let bytes = size(&row, rules.maximum_sample_bytes.min(remaining))?;
            let separator = usize::from(!self.ledger.samples.is_empty() || !rows.is_empty());
            remaining = remaining.checked_sub(bytes + separator).ok_or_else(|| {
                DomainError::new(
                    "capacity_exceeded",
                    "comparison_ledger_bytes",
                    "complete feature ledger exceeds frozen budget",
                )
            })?;
            if pending > remaining {
                return Err(super::history_inputs::capacity("comparison_ledger_workspace").into());
            }
            rows.push(row);
        }
        // Original page verification is atomic and happens before publishing this prefix.
        self.progress.accept(page)?;
        self.remaining = remaining + reserved;
        self.ledger.samples.extend(rows);
        Ok(())
    }

    pub fn finish(mut self) -> Result<ComparisonFeatureLedger> {
        let counts = self.progress.finish()?;
        if counts != self.ledger.counts || self.ledger.samples.len() != counts.registered {
            return Err(conflict("comparison_complete_population").into());
        }
        self.ledger.content_hash = self.ledger.fingerprint()?;
        Ok(self.ledger)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparison_ledger_streaming_budget_counts_utf8_and_exact_json_boundaries() {
        assert_eq!(size(&"é", 4).unwrap(), 4);
        assert_eq!(size(&"é", 3).unwrap_err().code(), "capacity_exceeded");
        assert_eq!(size(&u64::MAX, 20).unwrap(), 20);
        let values = ["first", "第二"];
        let expected = serde_json::to_vec(&values).unwrap().len();
        assert_eq!(size(&values, expected).unwrap(), expected);
        assert!(size(&values, expected - 1).is_err());
    }
}
