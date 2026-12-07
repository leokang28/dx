//! Training-only transformation. A ready scaler is not proof of a fitted or valid model.
use super::{
    comparison_cohorts::{
        ComparisonCohortExclusion, ComparisonCohortInput, select_comparison_sample,
    },
    comparison_features::{ComparisonSourceReference, feature_conflict},
    comparison_models::ComparisonModelSchema,
    comparison_rules::ComparisonRules,
    error::{DomainError, Result},
    policy::content_hash,
    research_capabilities::{ResearchBaseline, ResearchCapabilityStatus},
    research_partitions::ResearchStage,
    research_request::ResearchTrack,
    state_inputs::bounded_encoding,
    state_numeric::{difference, divide, sum},
};
use rust_decimal::Decimal;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const COMPARISON_SCALING_VERSION: &str = "m4-baseline-training-scale-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonScaleStatus {
    Ready,
    NoTrainingData,
    Unsupported,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonScaleBounds {
    pub minimum: String,
    pub maximum: String,
    pub center: String,
    pub range: String,
    pub constant: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonScaleColumn {
    pub key: String,
    pub bounds: Option<ComparisonScaleBounds>,
}

/// Private construction prevents a serialized claim from authorizing a transform.
/// Rebuild from the original frozen rows when reading persisted material.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonScaler {
    version: String,
    schema_hash: String,
    training_contract_hash: String,
    parameter_hash: String,
    baseline: ResearchBaseline,
    track: ResearchTrack,
    training_samples: usize,
    training_input_hash: String,
    status: ComparisonScaleStatus,
    columns: Vec<ComparisonScaleColumn>,
    content_hash: String,
}
impl ComparisonScaler {
    pub fn status(&self) -> ComparisonScaleStatus {
        self.status
    }
    pub fn training_samples(&self) -> usize {
        self.training_samples
    }
    pub fn columns(&self) -> &[ComparisonScaleColumn] {
        &self.columns
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    /// Pure training identity, separate from the full original capability/context audit.
    pub fn parameter_hash(&self) -> &str {
        &self.parameter_hash
    }
    pub fn baseline(&self) -> ResearchBaseline {
        self.baseline
    }
    pub fn track(&self) -> ResearchTrack {
        self.track
    }

    pub(super) fn validate_schema(&self, schema: &ComparisonModelSchema) -> Result<()> {
        if self.schema_hash != schema.content_hash() {
            return Err(feature_conflict("comparison_scaler_schema"));
        }
        Ok(())
    }

    /// This transforms features only; actual predictions require a selected fitted model.
    pub fn transform(
        &self,
        schema: &ComparisonModelSchema,
        input: ComparisonCohortInput<'_>,
        sources: &BTreeMap<String, ComparisonSourceReference>,
        rules: &ComparisonRules,
    ) -> Result<ComparisonScaledRow> {
        self.validate_schema(schema)?;
        let cells = input.cells;
        let selection = select_comparison_sample(schema, self.track, input, sources, rules)?;
        let model = &selection.models[&self.baseline];
        let mut out_of_range = vec![];
        let values =
            if self.status == ComparisonScaleStatus::Ready && model.prediction_input_eligible {
                let mut values = Vec::with_capacity(self.columns.len());
                for (&column, scale) in schema
                    .model(self.baseline)
                    .columns()
                    .iter()
                    .zip(&self.columns)
                {
                    let raw = cells[column]
                        .encoded_value(&schema.definitions()[column])?
                        .ok_or_else(|| feature_conflict("comparison_scaler_missing_cell"))?;
                    let bounds = scale.bounds.as_ref().expect("ready scaler has bounds");
                    let minimum = exact(&bounds.minimum)?;
                    let maximum = exact(&bounds.maximum)?;
                    if raw < minimum || raw > maximum {
                        out_of_range.push(scale.key.clone());
                    }
                    let scaled = if bounds.constant {
                        Decimal::ZERO
                    } else {
                        let centered = numeric(difference(raw, exact(&bounds.center)?))?;
                        numeric(divide(centered, exact(&bounds.range)?))?
                    };
                    values.push(canonical(scaled));
                }
                Some(values)
            } else {
                None
            };
        let mut row = ComparisonScaledRow {
            sample_id: selection.sample_id,
            scaler_hash: self.content_hash.clone(),
            feature_selection_hash: selection.feature_selection_hash,
            scaler_status: self.status,
            input_exclusions: model.prediction_exclusions.clone(),
            in_sample: model.in_sample,
            label_use_eligible: model.label_use_eligible,
            values,
            out_of_range,
            content_hash: String::new(),
        };
        row.content_hash = content_hash(&(COMPARISON_SCALING_VERSION, &row))?;
        Ok(row)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonScaledRow {
    pub sample_id: String,
    pub scaler_hash: String,
    pub feature_selection_hash: String,
    pub scaler_status: ComparisonScaleStatus,
    pub input_exclusions: Vec<ComparisonCohortExclusion>,
    pub in_sample: bool,
    pub label_use_eligible: bool,
    pub values: Option<Vec<String>>,
    pub out_of_range: Vec<String>,
    pub content_hash: String,
}

pub struct ComparisonScalingInput<'a> {
    pub ordinal: usize,
    pub row: ComparisonCohortInput<'a>,
}

fn canonical(value: Decimal) -> String {
    value.normalize().to_string()
}
fn exact(value: &str) -> Result<Decimal> {
    super::state_numeric::number(value)
}
fn numeric<T>(result: Result<T>) -> Result<T> {
    result.map_err(|e| {
        DomainError::new(
            "numerical_failure",
            "comparison_scaling_arithmetic",
            &e.reason,
        )
    })
}
fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "comparison_scaling_rows",
        "registered scaling row or batch budget exceeded",
    )
}

pub struct ComparisonScalingBuilder<'a> {
    schema: &'a ComparisonModelSchema,
    rules: &'a ComparisonRules,
    baseline: ResearchBaseline,
    track: ResearchTrack,
    expected: usize,
    processed: usize,
    seen: BTreeSet<String>,
    training_samples: usize,
    training_contract_hash: String,
    training_input_hash: String,
    extrema: Vec<Option<(Decimal, Decimal)>>,
}
impl<'a> ComparisonScalingBuilder<'a> {
    /// Owned state only; callers separately retain the shared schema and rules.
    pub(crate) fn retained_bytes(&self, maximum: usize) -> Result<usize> {
        let bytes = super::state_inputs::encoded_size(
            &(
                self.baseline,
                self.track,
                self.expected,
                self.processed,
                &self.seen,
                self.training_samples,
                &self.training_contract_hash,
                &self.training_input_hash,
            ),
            maximum,
        )?;
        // Each optional pair needs at most two signed 29-digit decimal strings
        // and JSON delimiters. Reserve 128 bytes without allocating strings.
        bytes
            .checked_add(self.extrema.len() * 128 + 2)
            .filter(|n| *n <= maximum)
            .ok_or_else(capacity)
    }

    /// Application callers must bind expected count and each row to the complete original ledger.
    pub fn new(
        schema: &'a ComparisonModelSchema,
        track: ResearchTrack,
        baseline: ResearchBaseline,
        expected: usize,
        rules: &'a ComparisonRules,
    ) -> Result<Self> {
        rules.validate()?;
        if expected > rules.maximum_samples {
            return Err(capacity());
        }
        let common_models: Vec<_> = ResearchBaseline::ALL
            .into_iter()
            .filter(|&b| {
                schema.model(b).capability().status != ResearchCapabilityStatus::Unsupported
            })
            .collect();
        let training_contract_hash = content_hash(&(
            COMPARISON_SCALING_VERSION,
            rules.content_hash()?,
            baseline,
            track,
            schema.model(baseline).definitions(),
            schema.model(baseline).capability().status != ResearchCapabilityStatus::Unsupported,
            (track == ResearchTrack::Common).then_some(common_models),
        ))?;
        Ok(Self {
            schema,
            rules,
            baseline,
            track,
            expected,
            processed: 0,
            seen: BTreeSet::new(),
            training_samples: 0,
            training_input_hash: content_hash(&(
                COMPARISON_SCALING_VERSION,
                &training_contract_hash,
            ))?,
            training_contract_hash,
            extrema: vec![None; schema.model(baseline).columns().len()],
        })
    }

    /// Commit all counters, extrema and identities together, only after the entire batch passes.
    pub fn accept(
        &mut self,
        rows: &[ComparisonScalingInput<'_>],
        sources: &BTreeMap<String, ComparisonSourceReference>,
    ) -> Result<()> {
        if rows.len() > self.rules.statistics_batch_size
            || self.processed + rows.len() > self.expected
        {
            return Err(capacity());
        }
        let encoded_rows: Vec<_> = rows
            .iter()
            .map(|item| {
                (
                    item.ordinal,
                    item.row.context,
                    item.row.cells,
                    item.row.isolation,
                    item.row.label,
                )
            })
            .collect();
        bounded_encoding(&encoded_rows, self.rules.maximum_batch_bytes)?;
        let mut local_ids = BTreeSet::new();
        let mut extrema = self.extrema.clone();
        let mut training_samples = self.training_samples;
        let mut training_input_hash = self.training_input_hash.clone();
        for (offset, item) in rows.iter().enumerate() {
            let id = &item.row.isolation.interval.sample_id;
            if item.ordinal != self.processed + offset
                || self.seen.contains(id)
                || local_ids.contains(id)
            {
                return Err(feature_conflict("comparison_scaling_order"));
            }
            let row = &item.row;
            let selection = select_comparison_sample(
                self.schema,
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
            local_ids.insert(id.clone());
            if row.isolation.stage != Some(ResearchStage::Train)
                || !selection.models[&self.baseline].label_use_eligible
            {
                continue;
            }
            let mut values = Vec::with_capacity(extrema.len());
            for (&column, bounds) in self
                .schema
                .model(self.baseline)
                .columns()
                .iter()
                .zip(&mut extrema)
            {
                let value = row.cells[column]
                    .encoded_value(&self.schema.definitions()[column])?
                    .ok_or_else(|| feature_conflict("comparison_scaling_missing_cell"))?;
                *bounds = Some(match *bounds {
                    Some((minimum, maximum)) => (minimum.min(value), maximum.max(value)),
                    None => (value, value),
                });
                values.push(canonical(value));
            }
            training_input_hash =
                content_hash(&(COMPARISON_SCALING_VERSION, &training_input_hash, id, values))?;
            training_samples += 1;
        }
        self.processed += rows.len();
        self.seen.extend(local_ids);
        self.extrema = extrema;
        self.training_samples = training_samples;
        self.training_input_hash = training_input_hash;
        Ok(())
    }

    pub fn finish(self) -> Result<ComparisonScaler> {
        if self.processed != self.expected {
            return Err(feature_conflict("comparison_scaling_incomplete"));
        }
        let status = if self.schema.model(self.baseline).capability().status
            == ResearchCapabilityStatus::Unsupported
        {
            ComparisonScaleStatus::Unsupported
        } else if self.training_samples == 0 {
            ComparisonScaleStatus::NoTrainingData
        } else {
            ComparisonScaleStatus::Ready
        };
        let columns = self
            .schema
            .model(self.baseline)
            .definitions()
            .iter()
            .zip(self.extrema)
            .map(|(definition, extrema)| {
                let bounds = extrema
                    .map(|(minimum, maximum)| -> Result<_> {
                        let range = numeric(difference(maximum, minimum))?;
                        let center =
                            numeric(sum([minimum, numeric(divide(range, Decimal::TWO))?]))?;
                        Ok(ComparisonScaleBounds {
                            minimum: canonical(minimum),
                            maximum: canonical(maximum),
                            center: canonical(center),
                            range: canonical(range),
                            constant: range.is_zero(),
                        })
                    })
                    .transpose()?;
                Ok(ComparisonScaleColumn {
                    key: definition.key.clone(),
                    bounds,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let mut scaler = ComparisonScaler {
            version: COMPARISON_SCALING_VERSION.into(),
            schema_hash: self.schema.content_hash().into(),
            training_contract_hash: self.training_contract_hash,
            parameter_hash: String::new(),
            baseline: self.baseline,
            track: self.track,
            training_samples: self.training_samples,
            training_input_hash: self.training_input_hash,
            status,
            columns,
            content_hash: String::new(),
        };
        scaler.parameter_hash = content_hash(&(
            COMPARISON_SCALING_VERSION,
            &scaler.training_contract_hash,
            scaler.training_samples,
            &scaler.training_input_hash,
            scaler.status,
            &scaler.columns,
        ))?;
        scaler.content_hash = content_hash(&(COMPARISON_SCALING_VERSION, &scaler))?;
        Ok(scaler)
    }
}

#[cfg(test)]
#[path = "comparison_scaling_tests.rs"]
pub(crate) mod tests;
