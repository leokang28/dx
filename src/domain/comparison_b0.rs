//! Independent B0 controls from the complete, original-eligible training pool.
use super::{
    comparison_cohorts::{
        ComparisonCohortExclusion, ComparisonCohortInput, select_comparison_sample,
    },
    comparison_features::{ComparisonSourceReference, feature_conflict},
    comparison_models::{ComparisonModelSchema, comparison_model_schema},
    comparison_rules::{ComparisonRules, normalized_target},
    comparison_statistics::response,
    error::{DomainError, Result},
    policy::content_hash,
    research_capabilities::{
        ResearchBaseline, ResearchBaselineCapability, ResearchCapabilities,
        ResearchCapabilityStatus,
    },
    research_partitions::ResearchStage,
    research_request::{ResearchResponse, ResearchTarget, ResearchTrack},
    state_inputs::bounded_encoding,
    state_numeric::{divide, number, sum},
};
use rust_decimal::Decimal;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const COMPARISON_B0_VERSION: &str = "m4-baseline-b0-controls-v1";
const RANDOM_VERSION: &str = "m4-baseline-b0-random-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonB0TrainingState {
    NoTrainingData,
    SingleClass,
    Available,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonB0ControlKind {
    TrainingRate,
    TrainingMean,
    SeededUniformScore,
    SeededTrainingResponse,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonB0ControlStatus {
    Available,
    NoTrainingData,
    NumericalFailure,
    InputExcluded,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonB0Control {
    pub kind: ComparisonB0ControlKind,
    pub status: ComparisonB0ControlStatus,
    pub value: Option<String>,
    pub error: Option<DomainError>,
}
impl ComparisonB0Control {
    fn missing(kind: ComparisonB0ControlKind) -> Self {
        Self {
            kind,
            status: ComparisonB0ControlStatus::NoTrainingData,
            value: None,
            error: None,
        }
    }
    fn available(kind: ComparisonB0ControlKind, value: String) -> Self {
        Self {
            kind,
            status: ComparisonB0ControlStatus::Available,
            value: Some(value),
            error: None,
        }
    }
    fn restrict(mut self, eligible: bool) -> Self {
        if !eligible && self.status == ComparisonB0ControlStatus::Available {
            self.status = ComparisonB0ControlStatus::InputExcluded;
            self.value = None;
        }
        self
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonB0TrainingResponse {
    pub sample_id: String,
    pub original_label_hash: String,
    pub value: String,
}

/// Source adapters bind the full original pages. This private construction proves the
/// registered control calculation, not the physical existence of source data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonB0Model {
    version: String,
    rules_hash: String,
    schema_hash: String,
    original_capability: ResearchBaselineCapability,
    target: ResearchTarget,
    track: ResearchTrack,
    random_seed: String,
    common_models: Vec<ResearchBaseline>,
    registered_samples: usize,
    original_input_hash: String,
    training_pool: Vec<ComparisonB0TrainingResponse>,
    positive_samples: Option<usize>,
    training_state: ComparisonB0TrainingState,
    historical: ComparisonB0Control,
    parameter_hash: String,
    content_hash: String,
}
impl ComparisonB0Model {
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
    pub(super) fn schema_hash(&self) -> &str {
        &self.schema_hash
    }
    pub fn target(&self) -> &ResearchTarget {
        &self.target
    }
    pub fn track(&self) -> ResearchTrack {
        self.track
    }

    pub fn training_samples(&self) -> usize {
        self.training_pool.len()
    }
    pub fn training_state(&self) -> ComparisonB0TrainingState {
        self.training_state
    }
    pub fn training_pool(&self) -> &[ComparisonB0TrainingResponse] {
        &self.training_pool
    }
    pub fn historical(&self) -> &ComparisonB0Control {
        &self.historical
    }
    pub fn original_capability(&self) -> &ResearchBaselineCapability {
        &self.original_capability
    }
    pub fn parameter_hash(&self) -> &str {
        &self.parameter_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn random_seed(&self) -> &str {
        &self.random_seed
    }

    pub fn predict(
        &self,
        schema: &ComparisonModelSchema,
        input: ComparisonCohortInput<'_>,
        sources: &BTreeMap<String, ComparisonSourceReference>,
        rules: &ComparisonRules,
    ) -> Result<ComparisonB0Prediction> {
        rules.validate()?;
        if self.schema_hash != schema.content_hash()
            || self.rules_hash != rules.content_hash()?
            || input.label.is_some_and(|label| label.target != self.target)
        {
            return Err(conflict("comparison_b0_prediction_context"));
        }
        let selection = select_comparison_sample(schema, self.track, input, sources, rules)?;
        let cohort = &selection.models[&ResearchBaseline::B0];
        let eligible = cohort.prediction_input_eligible;
        let binary = matches!(self.target.response, ResearchResponse::Binary { .. });
        let kind = if binary {
            ComparisonB0ControlKind::SeededUniformScore
        } else {
            ComparisonB0ControlKind::SeededTrainingResponse
        };
        let (random, draw) = if self.training_pool.is_empty() {
            (ComparisonB0Control::missing(kind), None)
        } else if !eligible {
            (
                ComparisonB0Control {
                    kind,
                    status: ComparisonB0ControlStatus::InputExcluded,
                    value: None,
                    error: None,
                },
                None,
            )
        } else {
            let (hash, word) = random_word(&self.random_seed, &selection.sample_id)?;
            let (value, index, training_id) = if binary {
                (binary_score(word)?, None, None)
            } else {
                let index = sample_index(word, self.training_pool.len())?;
                let sampled = &self.training_pool[index];
                (
                    sampled.value.clone(),
                    Some(index),
                    Some(sampled.sample_id.clone()),
                )
            };
            (
                ComparisonB0Control::available(kind, value),
                Some(ComparisonB0Draw {
                    hash,
                    training_index: index,
                    training_sample_id: training_id,
                }),
            )
        };
        let mut result = ComparisonB0Prediction {
            sample_id: selection.sample_id,
            model_hash: self.content_hash.clone(),
            selection_hash: selection.content_hash,
            training_state: self.training_state,
            in_sample: cohort.in_sample,
            label_use_eligible: cohort.label_use_eligible,
            input_exclusions: cohort.prediction_exclusions.clone(),
            historical: self.historical.clone().restrict(eligible),
            random,
            draw,
            content_hash: String::new(),
        };
        result.content_hash = content_hash(&(COMPARISON_B0_VERSION, &result))?;
        bounded_encoding(&result, rules.maximum_sample_bytes)?;
        Ok(result)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonB0Draw {
    pub hash: String,
    pub training_index: Option<usize>,
    pub training_sample_id: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonB0Prediction {
    pub sample_id: String,
    pub model_hash: String,
    pub selection_hash: String,
    pub training_state: ComparisonB0TrainingState,
    pub in_sample: bool,
    pub label_use_eligible: bool,
    pub input_exclusions: Vec<ComparisonCohortExclusion>,
    pub historical: ComparisonB0Control,
    pub random: ComparisonB0Control,
    pub draw: Option<ComparisonB0Draw>,
    pub content_hash: String,
}

pub struct ComparisonB0Input<'a> {
    pub ordinal: usize,
    pub row: ComparisonCohortInput<'a>,
}
fn conflict(field: &str) -> DomainError {
    feature_conflict(field)
}
fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "comparison_b0_rows",
        "registered B0 row or batch capacity exceeded",
    )
}
fn random_word(seed: &str, sample: &str) -> Result<(String, u64)> {
    let hash = content_hash(&(RANDOM_VERSION, seed, sample))?;
    let word =
        u64::from_str_radix(&hash[..16], 16).map_err(|_| conflict("comparison_b0_random_hash"))?;
    Ok((hash, word))
}
fn binary_score(word: u64) -> Result<String> {
    Ok(
        divide(Decimal::from(word), number("18446744073709551616")?)?
            .normalize()
            .to_string(),
    )
}
fn sample_index(word: u64, length: usize) -> Result<usize> {
    if length == 0 || length > ComparisonRules::baseline().maximum_samples {
        return Err(capacity());
    }
    // length <= 2^16, so the exact product is below 2^80 and cannot overflow u128.
    Ok(((u128::from(word) * length as u128) >> 64) as usize)
}

pub struct ComparisonB0Builder<'a> {
    schema: ComparisonModelSchema,
    rules: &'a ComparisonRules,
    target: &'a ResearchTarget,
    track: ResearchTrack,
    seed: String,
    expected: usize,
    processed: usize,
    seen: BTreeSet<String>,
    pool: BTreeMap<String, ComparisonB0TrainingResponse>,
    positive: Option<usize>,
    input_hash: String,
}
impl<'a> ComparisonB0Builder<'a> {
    /// Owned schema, identities and exact training responses share the caller's budget.
    pub(crate) fn retained_bytes(&self, maximum: usize) -> Result<usize> {
        super::state_inputs::encoded_size(
            &(
                &self.schema,
                self.track,
                &self.seed,
                self.expected,
                self.processed,
                &self.seen,
                &self.pool,
                self.positive,
                &self.input_hash,
            ),
            maximum,
        )
    }

    /// Seed and response come only from the verified original capability matrix.
    pub fn new(
        original: &ResearchCapabilities,
        target: &'a ResearchTarget,
        track: ResearchTrack,
        expected: usize,
        rules: &'a ComparisonRules,
    ) -> Result<Self> {
        rules.validate()?;
        if expected > rules.maximum_samples {
            return Err(capacity());
        }
        let schema = comparison_model_schema(original, rules)?;
        if normalized_target(target)?.response != original.response {
            return Err(conflict("comparison_b0_original_target"));
        }
        Ok(Self {
            input_hash: content_hash(&(
                COMPARISON_B0_VERSION,
                schema.content_hash(),
                target,
                track,
                expected,
            ))?,
            schema,
            rules,
            target,
            track,
            seed: original.random_seed.clone(),
            expected,
            processed: 0,
            seen: BTreeSet::new(),
            pool: BTreeMap::new(),
            positive: matches!(target.response, ResearchResponse::Binary { .. }).then_some(0),
        })
    }
    /// A failed batch changes neither the accepted original prefix nor the eligible training pool.
    pub fn accept(
        &mut self,
        rows: &[ComparisonB0Input<'_>],
        sources: &BTreeMap<String, ComparisonSourceReference>,
    ) -> Result<()> {
        if rows.len() > self.rules.statistics_batch_size
            || self.processed + rows.len() > self.expected
        {
            return Err(capacity());
        }
        let encoded: Vec<_> = rows
            .iter()
            .map(|i| {
                (
                    i.ordinal,
                    i.row.context,
                    i.row.cells,
                    i.row.isolation,
                    i.row.label,
                )
            })
            .collect();
        bounded_encoding(&encoded, self.rules.maximum_batch_bytes)?;
        let mut ids = BTreeSet::new();
        let mut pool = BTreeMap::new();
        let mut positive = self.positive;
        let mut input_hash = self.input_hash.clone();
        for (offset, item) in rows.iter().enumerate() {
            let row = &item.row;
            let id = &row.isolation.interval.sample_id;
            if item.ordinal != self.processed + offset
                || self.seen.contains(id)
                || ids.contains(id)
                || row.label.is_some_and(|label| label.target != *self.target)
            {
                return Err(conflict("comparison_b0_original_rows"));
            }
            bounded_encoding(&encoded[offset], self.rules.maximum_sample_bytes)?;
            let selection = select_comparison_sample(
                &self.schema,
                self.track,
                ComparisonCohortInput {
                    context: row.context,
                    cells: row.cells,
                    isolation: row.isolation,
                    label: row.label,
                },
                sources,
                self.rules,
            )?;
            ids.insert(id.clone());
            input_hash = content_hash(&(
                COMPARISON_B0_VERSION,
                &input_hash,
                content_hash(&encoded[offset])?,
            ))?;
            if row.isolation.stage != Some(ResearchStage::Train)
                || !selection.models[&ResearchBaseline::B0].label_use_eligible
            {
                continue;
            }
            let label = row
                .label
                .ok_or_else(|| conflict("comparison_b0_training_label"))?;
            let (value, is_positive) = response(
                label
                    .value
                    .as_ref()
                    .ok_or_else(|| conflict("comparison_b0_training_label"))?,
                self.target,
            )?;
            if let Some(count) = &mut positive {
                *count += usize::from(is_positive);
            }
            pool.insert(
                id.clone(),
                ComparisonB0TrainingResponse {
                    sample_id: id.clone(),
                    original_label_hash: label.content_hash.clone(),
                    value: value.normalize().to_string(),
                },
            );
        }
        self.processed += rows.len();
        self.seen.extend(ids);
        self.pool.extend(pool);
        self.positive = positive;
        self.input_hash = input_hash;
        Ok(())
    }
    pub fn finish(self) -> Result<ComparisonB0Model> {
        if self.processed != self.expected {
            return Err(conflict("comparison_b0_incomplete"));
        }
        let pool: Vec<_> = self.pool.into_values().collect();
        let kind = if self.positive.is_some() {
            ComparisonB0ControlKind::TrainingRate
        } else {
            ComparisonB0ControlKind::TrainingMean
        };
        let historical = if pool.is_empty() {
            ComparisonB0Control::missing(kind)
        } else {
            let mean = (|| {
                let numbers = pool
                    .iter()
                    .map(|row| number(&row.value))
                    .collect::<Result<Vec<_>>>()?;
                divide(sum(numbers)?, Decimal::from(pool.len()))
            })();
            match mean {
                Ok(mean) => ComparisonB0Control::available(kind, mean.normalize().to_string()),
                Err(error) => ComparisonB0Control {
                    kind,
                    status: ComparisonB0ControlStatus::NumericalFailure,
                    value: None,
                    error: Some(DomainError::new(
                        "numerical_failure",
                        "comparison_b0_history",
                        &error.reason,
                    )),
                },
            }
        };
        let training_state = if pool.is_empty() {
            ComparisonB0TrainingState::NoTrainingData
        } else if self.positive.is_some_and(|p| p == 0 || p == pool.len()) {
            ComparisonB0TrainingState::SingleClass
        } else {
            ComparisonB0TrainingState::Available
        };
        let common_models: Vec<_> = ResearchBaseline::ALL
            .into_iter()
            .filter(|&b| {
                self.schema.model(b).capability().status != ResearchCapabilityStatus::Unsupported
            })
            .collect();
        let pure_pool: Vec<_> = pool
            .iter()
            .map(|row| (&row.sample_id, &row.value))
            .collect();
        let parameter_hash = content_hash(&(
            COMPARISON_B0_VERSION,
            self.rules.content_hash()?,
            normalized_target(self.target)?,
            self.track,
            &self.seed,
            (self.track == ResearchTrack::Common).then_some(&common_models),
            pure_pool,
            &historical,
        ))?;
        let mut model = ComparisonB0Model {
            version: COMPARISON_B0_VERSION.into(),
            rules_hash: self.rules.content_hash()?,
            schema_hash: self.schema.content_hash().into(),
            original_capability: self.schema.model(ResearchBaseline::B0).capability().clone(),
            target: self.target.clone(),
            track: self.track,
            random_seed: self.seed,
            common_models,
            registered_samples: self.expected,
            original_input_hash: self.input_hash,
            training_pool: pool,
            positive_samples: self.positive,
            training_state,
            historical,
            parameter_hash,
            content_hash: String::new(),
        };
        bounded_encoding(&model, self.rules.maximum_frozen_bytes)?;
        model.content_hash = content_hash(&(COMPARISON_B0_VERSION, &model))?;
        bounded_encoding(&model, self.rules.maximum_frozen_bytes)?;
        Ok(model)
    }
}

#[cfg(test)]
#[path = "comparison_b0_tests.rs"]
pub(crate) mod tests;
