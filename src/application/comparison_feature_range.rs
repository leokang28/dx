//! Complete actual numeric inputs and cohorts in the original publication order.
use super::{
    comparison_cohorts::ComparisonCohortLedger,
    comparison_feature_sources::{ComparisonFeatureDay, ComparisonMaterialKind},
    comparison_request::ComparisonRequest,
    comparison_samples::{ComparisonFeatureInput, ComparisonFeatureLedger, size},
    error::Result,
    research_pages::ResearchSamplePage,
    research_queries::{ResearchReadContext, ResearchView},
    research_runs::ResearchRegistration,
};
use crate::domain::{
    comparison_features::{ComparisonFeatureContext, ComparisonSourceReference},
    comparison_models::{ComparisonModelSchema, comparison_model_schema},
    comparison_rules::ComparisonRules,
    policy::content_hash,
    state_inputs::conflict,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub trait ComparisonFeatureRangeRepository {
    fn comparison_feature_range(
        &self,
        request: &ComparisonRequest,
    ) -> impl Future<Output = Result<ComparisonFeatureRange>> + Send;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonFeatureDayReceipt {
    pub ordinal: usize,
    pub candidate_day_hash: String,
    pub context: ComparisonFeatureContext,
    pub candidates: usize,
    pub source_material_hashes: BTreeMap<ComparisonMaterialKind, String>,
    /// Binds the complete actual day, including its original ordered candidates.
    pub content_hash: String,
}
pub(super) struct DayParts {
    pub receipt: ComparisonFeatureDayReceipt,
    pub sources: BTreeMap<String, ComparisonSourceReference>,
    pub samples: Vec<ComparisonFeatureInput>,
}

/// No Deserialize or public constructor: a serialized hash cannot authorize source bodies.
#[derive(Debug, Serialize)]
pub struct ComparisonFeatureRange {
    version: String,
    schema: ComparisonModelSchema,
    days: Vec<ComparisonFeatureDayReceipt>,
    features: ComparisonFeatureLedger,
    cohorts: ComparisonCohortLedger,
    content_hash: String,
}
impl ComparisonFeatureRange {
    pub(crate) fn into_frozen_parts(self) -> FrozenRangeParts {
        FrozenRangeParts {
            days: self.days,
            features: self.features,
            cohorts: self.cohorts,
        }
    }
    pub fn schema(&self) -> &ComparisonModelSchema {
        &self.schema
    }
    pub fn days(&self) -> &[ComparisonFeatureDayReceipt] {
        &self.days
    }
    pub fn features(&self) -> &ComparisonFeatureLedger {
        &self.features
    }
    pub fn cohorts(&self) -> &ComparisonCohortLedger {
        &self.cohorts
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

pub(crate) struct FrozenRangeParts {
    pub(crate) days: Vec<ComparisonFeatureDayReceipt>,
    pub(crate) features: ComparisonFeatureLedger,
    pub(crate) cohorts: ComparisonCohortLedger,
}

#[derive(Serialize)]
pub(crate) struct RangeInputs {
    original: ResearchReadContext,
    expected_days: usize,
    expected_samples: usize,
    pub(crate) schema: ComparisonModelSchema,
    days: Vec<ComparisonFeatureDayReceipt>,
    pub(crate) sources: BTreeMap<String, ComparisonSourceReference>,
    pending: BTreeMap<String, ComparisonFeatureInput>,
}
impl RangeInputs {
    pub(crate) fn new(view: &ResearchView) -> Result<Self> {
        Ok(Self {
            original: view.context.clone(),
            expected_days: view.capabilities.sources.len(),
            expected_samples: view.counts.registered,
            schema: comparison_model_schema(&view.capabilities, &ComparisonRules::baseline())?,
            days: vec![],
            sources: BTreeMap::new(),
            pending: BTreeMap::new(),
        })
    }
    pub(crate) fn remaining(&self, maximum: usize) -> Result<usize> {
        Ok(maximum - size(self, maximum)?)
    }
    pub(crate) fn accept(
        mut self,
        day: ComparisonFeatureDay,
        original: &ResearchRegistration,
        maximum: usize,
    ) -> Result<Self> {
        size(&(&self, &day), maximum)?;
        let ordinal = self.days.len();
        let expected = original
            .prepared
            .source
            .candidates
            .get(ordinal)
            .ok_or_else(|| conflict("comparison_range_day"))?;
        if ordinal >= self.expected_days
            || day.ordinal() != ordinal
            || day.original() != &self.original
            || day.candidate_day_hash() != expected.original_content_hash
            || day.schema() != &self.schema
            || day.candidates().len() != expected.samples.len()
            || day.samples().len() != expected.samples.len()
        {
            return Err(conflict("comparison_range_day").into());
        }
        let parts = day.into_range_parts();
        for (id, reference) in parts.sources {
            if let Some(previous) = self.sources.get(&id) {
                if content_hash(previous)? != content_hash(&reference)? {
                    return Err(conflict("comparison_range_source_collision").into());
                }
            } else {
                self.sources.insert(id, reference);
            }
        }
        for input in parts.samples {
            if self
                .pending
                .insert(input.sample_id.clone(), input)
                .is_some()
            {
                return Err(conflict("comparison_range_duplicate_sample").into());
            }
        }
        self.days.push(parts.receipt);
        size(&self, maximum)?;
        Ok(self)
    }
    pub(crate) fn validate_complete(&self) -> Result<()> {
        if self.days.len() != self.expected_days || self.pending.len() != self.expected_samples {
            return Err(conflict("comparison_range_complete_population").into());
        }
        Ok(())
    }
    /// Consume values in the physical original page order, which may interleave dates.
    pub(crate) fn take_page(
        &mut self,
        page: &ResearchSamplePage,
    ) -> Result<Vec<ComparisonFeatureInput>> {
        if self.days.len() != self.expected_days || page.context != self.original {
            return Err(conflict("comparison_range_original_page").into());
        }
        take_original_inputs(
            &mut self.pending,
            page.batch
                .samples
                .iter()
                .map(|s| s.candidate.sample_id.as_str()),
        )
    }
    pub(crate) fn finish(
        self,
        features: ComparisonFeatureLedger,
        cohorts: ComparisonCohortLedger,
        maximum: usize,
    ) -> Result<ComparisonFeatureRange> {
        if !self.pending.is_empty()
            || !self.sources.is_empty()
            || self.days.len() != self.expected_days
            || features.samples.len() != self.expected_samples
            || features.original != self.original
            || cohorts.summary.feature_ledger_hash != features.content_hash
            || cohorts.samples.len() != self.expected_samples
        {
            return Err(conflict("comparison_range_complete_ledger").into());
        }
        let mut result = ComparisonFeatureRange {
            version: "comparison-actual-feature-range-v1".into(),
            schema: self.schema,
            days: self.days,
            features,
            cohorts,
            content_hash: "0".repeat(64),
        };
        size(&result, maximum)?;
        result.content_hash = content_hash(&result)?;
        size(&result, maximum)?;
        Ok(result)
    }
}

fn take_original_inputs<'a>(
    pending: &mut BTreeMap<String, ComparisonFeatureInput>,
    original_ids: impl Iterator<Item = &'a str>,
) -> Result<Vec<ComparisonFeatureInput>> {
    original_ids
        .map(|id| {
            pending
                .remove(id)
                .ok_or_else(|| conflict("comparison_range_missing_sample").into())
        })
        .collect()
}

#[cfg(test)]
#[path = "comparison_feature_range_tests.rs"]
mod tests;
