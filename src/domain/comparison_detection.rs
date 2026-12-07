//! Complete declared-union detection accounting; physical original-page binding is separate.
pub use super::comparison_detection_counts::{
    ComparisonCoverage, ComparisonCoverageStatus, ComparisonDetectionCounts,
    ComparisonDetectionMetrics, ComparisonDetectionScopes,
};
use super::{
    comparison_b0::{ComparisonB0ControlKind, ComparisonB0ControlStatus},
    comparison_detection_counts::ScopeCounts,
    comparison_features::feature_conflict,
    comparison_models::ComparisonModelSchema,
    comparison_rules::ComparisonRules,
    comparison_trigger::{
        ComparisonTriggerComponentKind, ComparisonTriggerModel, ComparisonTriggerPolicy,
        ComparisonTriggerPrediction, ComparisonTriggerRow,
    },
    episode_contract::digest,
    error::{DomainError, Result},
    policy::content_hash,
    research_capabilities::{
        ResearchBaseline, ResearchBaselineCapability, ResearchCapabilityStatus,
    },
    research_request::{ResearchResponse, ResearchTrack},
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
    time::validate_timestamp,
    validation_threshold::ValidationThresholdRule,
    validation_threshold_detection::{threshold_input_hash, threshold_plan_hash},
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const COMPARISON_DETECTION_VERSION: &str = "m4-baseline-detection-counts-v1";

/// Declaration, not proof of an original experiment. Application binding verifies the original pages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonDetectionSample {
    pub sample_id: String,
    pub trigger_at: DateTime<Utc>,
}
#[derive(Clone, Copy)]
pub struct ComparisonDetectionContext<'a> {
    pub policy: &'a ComparisonTriggerPolicy,
    pub schema: &'a ComparisonModelSchema,
    pub track: ResearchTrack,
    pub samples: &'a [ComparisonDetectionSample],
    pub source_dates: &'a [NaiveDate],
    pub rules: &'a ComparisonRules,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonDetectorIdentity {
    pub baseline: ResearchBaseline,
    pub component: ComparisonTriggerComponentKind,
    pub model_hash: String,
    pub tuning_hash: Option<String>,
    pub original_capability: ResearchBaselineCapability,
    pub predictor_available: bool,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonDetectorSummary {
    pub identity: ComparisonDetectorIdentity,
    pub total: ComparisonDetectionScopes,
    pub days: BTreeMap<NaiveDate, ComparisonDetectionScopes>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonDetectionSummary {
    version: String,
    policy_hash: String,
    schema_hash: String,
    track: ResearchTrack,
    declared_sample_count: usize,
    source_dates: Vec<NaiveDate>,
    plan_hash: String,
    input_hash: String,
    research_eligible: bool,
    limitations: Vec<String>,
    detectors: Vec<ComparisonDetectorSummary>,
    content_hash: String,
}
impl ComparisonDetectionSummary {
    pub fn detectors(&self) -> &[ComparisonDetectorSummary] {
        &self.detectors
    }
    pub fn source_dates(&self) -> &[NaiveDate] {
        &self.source_dates
    }
    pub fn declared_sample_count(&self) -> usize {
        self.declared_sample_count
    }
    pub fn track(&self) -> ResearchTrack {
        self.track
    }
    pub fn plan_hash(&self) -> &str {
        &self.plan_hash
    }
    pub fn input_hash(&self) -> &str {
        &self.input_hash
    }
    pub fn limitations(&self) -> &[String] {
        &self.limitations
    }
    pub fn research_eligible(&self) -> bool {
        self.research_eligible
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

fn conflict() -> DomainError {
    feature_conflict("comparison_detection_context")
}
fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "comparison_detection_budget",
        "complete detection inputs exceed registered sample, date or byte budget",
    )
}
fn date(at: DateTime<Utc>) -> NaiveDate {
    at.with_timezone(&chrono_tz::Asia::Shanghai).date_naive()
}

fn identities(
    context: ComparisonDetectionContext<'_>,
    models: &[ComparisonTriggerModel<'_>],
) -> Result<Vec<ComparisonDetectorIdentity>> {
    if models.len() != ResearchBaseline::ALL.len() {
        return Err(conflict());
    }
    let mut identities = vec![];
    for (&baseline, model) in ResearchBaseline::ALL.iter().zip(models) {
        let (target, track, count, model_hash, capability, tuning_hash, components) = match model {
            ComparisonTriggerModel::B0(model) => {
                if baseline != ResearchBaseline::B0
                    || model.schema_hash() != context.schema.content_hash()
                {
                    return Err(conflict());
                }
                let random = if matches!(model.target().response, ResearchResponse::Binary { .. }) {
                    ComparisonB0ControlKind::SeededUniformScore
                } else {
                    ComparisonB0ControlKind::SeededTrainingResponse
                };
                (
                    model.target(),
                    model.track(),
                    model.registered_samples(),
                    model.content_hash(),
                    model.original_capability(),
                    None,
                    vec![
                        (
                            ComparisonTriggerComponentKind::B0(model.historical().kind),
                            model.historical().status == ComparisonB0ControlStatus::Available,
                        ),
                        (
                            ComparisonTriggerComponentKind::B0(random),
                            model.training_samples() > 0,
                        ),
                    ],
                )
            }
            ComparisonTriggerModel::PreparationFailure(failed) => {
                failed.validate(context.schema, context.rules)?;
                if failed.baseline != baseline {
                    return Err(conflict());
                }
                (
                    failed.target,
                    failed.track,
                    failed.registered_samples,
                    failed.model_hash,
                    context.schema.model(baseline).capability(),
                    Some(failed.tuning_hash.to_owned()),
                    vec![(ComparisonTriggerComponentKind::SelectedLinear, false)],
                )
            }
            ComparisonTriggerModel::Linear { model, selection } => {
                if model.scaler().baseline() != baseline {
                    return Err(conflict());
                }
                model.scaler().validate_schema(context.schema)?;
                let available = selection.selected_candidate(model)?.is_some();
                (
                    model.target(),
                    model.scaler().track(),
                    model.registered_samples(),
                    model.content_hash(),
                    model.original_capability(),
                    Some(selection.content_hash().to_owned()),
                    vec![(ComparisonTriggerComponentKind::SelectedLinear, available)],
                )
            }
        };
        if target != context.policy.target()
            || track != context.track
            || count != context.samples.len()
            || capability != context.schema.model(baseline).capability()
        {
            return Err(conflict());
        }
        for (component, predictor_available) in components {
            identities.push(ComparisonDetectorIdentity {
                baseline,
                component,
                model_hash: model_hash.into(),
                tuning_hash: tuning_hash.clone(),
                original_capability: capability.clone(),
                predictor_available,
            });
        }
    }
    Ok(identities)
}

/// Shared audit chain; relative-delay interpretation must consume exactly these immutable rows.
pub(super) fn detection_input_hash(
    previous: &str,
    ordinal: usize,
    rows: &[ComparisonTriggerRow],
) -> Result<String> {
    content_hash(&(
        COMPARISON_DETECTION_VERSION,
        previous,
        ordinal,
        rows.iter()
            .map(ComparisonTriggerRow::content_hash)
            .collect::<Vec<_>>(),
    ))
}

#[derive(Clone, Serialize)]
struct Accumulator {
    identity: ComparisonDetectorIdentity,
    total: ScopeCounts,
    days: BTreeMap<NaiveDate, ScopeCounts>,
}
#[derive(Clone, Serialize)]
pub struct ComparisonDetectionBuilder {
    policy: ComparisonTriggerPolicy,
    schema_hash: String,
    track: ResearchTrack,
    samples: Vec<ComparisonDetectionSample>,
    source_dates: Vec<NaiveDate>,
    rules: ComparisonRules,
    processed: usize,
    plan_hash: String,
    input_hash: String,
    accumulators: Vec<Accumulator>,
}
impl ComparisonDetectionBuilder {
    pub(super) fn prefix_hash(&self) -> &str {
        &self.input_hash
    }
    pub(crate) fn retained_bytes(&self, maximum: usize) -> Result<usize> {
        super::state_inputs::encoded_size(
            &(
                &self.policy,
                &self.schema_hash,
                self.track,
                &self.samples,
                &self.source_dates,
                &self.rules,
                self.processed,
                &self.plan_hash,
                &self.input_hash,
                &self.accumulators,
            ),
            maximum,
        )
    }
    pub fn new(
        context: ComparisonDetectionContext<'_>,
        models: &[ComparisonTriggerModel<'_>],
    ) -> Result<Self> {
        Self::new_reserved(context, models, 0)
    }

    /// Reserve caller-owned originals before cloning metadata or allocating daily counters.
    pub(crate) fn new_reserved(
        context: ComparisonDetectionContext<'_>,
        models: &[ComparisonTriggerModel<'_>],
        reserved: usize,
    ) -> Result<Self> {
        Self::new_with_workspace(context, models, reserved, 1)
    }

    pub(super) fn new_threshold_reserved(
        context: ComparisonDetectionContext<'_>,
        models: &[ComparisonTriggerModel<'_>],
        rule: &ValidationThresholdRule,
        reserved: usize,
    ) -> Result<Self> {
        if context.policy != rule.original_policy() {
            return Err(conflict());
        }
        let mut out = Self::new_with_workspace(
            ComparisonDetectionContext {
                policy: rule.policy(),
                ..context
            },
            models,
            reserved,
            3,
        )?;
        out.plan_hash = threshold_plan_hash(rule, &out.plan_hash)?;
        out.input_hash = out.plan_hash.clone();
        Ok(out)
    }

    fn new_with_workspace(
        context: ComparisonDetectionContext<'_>,
        models: &[ComparisonTriggerModel<'_>],
        reserved: usize,
        copies: usize,
    ) -> Result<Self> {
        context.rules.validate()?;
        if context.samples.len() > context.rules.maximum_samples
            || context.source_dates.len() > ResearchRules::baseline().maximum_sessions
        {
            return Err(capacity());
        }
        if context.source_dates.is_empty() || context.source_dates.windows(2).any(|w| w[0] >= w[1])
        {
            return Err(conflict());
        }
        let policy = ComparisonTriggerPolicy::new(
            context.policy.target(),
            context.policy.score_threshold(),
            context.policy.outcome_event(),
            context.rules,
        )?;
        if &policy != context.policy {
            return Err(conflict());
        }
        let mut ids = BTreeSet::new();
        for sample in context.samples {
            validate_timestamp(sample.trigger_at, "comparison_detection_trigger")?;
            if !digest(&sample.sample_id)
                || !ids.insert(&sample.sample_id)
                || context
                    .source_dates
                    .binary_search(&date(sample.trigger_at))
                    .is_err()
            {
                return Err(conflict());
            }
        }
        bounded_encoding(
            &(context.samples, context.source_dates),
            context.rules.maximum_frozen_bytes,
        )?;
        let identities = identities(context, models)?;
        let maximum = context.rules.maximum_frozen_bytes;
        let metadata = super::state_inputs::encoded_size(
            &(
                context.samples,
                context.source_dates,
                &policy,
                context.rules,
                &identities,
            ),
            maximum,
        )?;
        let scope = super::state_inputs::encoded_size(&ScopeCounts::default(), maximum)?;
        // Eight identities, each with an aggregate and every original source day.
        // The fixed allowance covers map keys, hashes and scalar metadata.
        let counters = (scope + 32)
            .checked_mul(identities.len())
            .and_then(|n| n.checked_mul(context.source_dates.len() + 1))
            .ok_or_else(capacity)?;
        if metadata
            .checked_add(counters)
            .and_then(|n| n.checked_add(4096))
            .and_then(|n| n.checked_mul(copies))
            .and_then(|n| n.checked_add(reserved))
            .is_none_or(|n| n > maximum)
        {
            return Err(capacity());
        }
        let plan_hash = content_hash(&(
            COMPARISON_DETECTION_VERSION,
            context.policy.content_hash(),
            context.schema.content_hash(),
            context.track,
            context.samples,
            context.source_dates,
            &identities,
        ))?;
        let accumulators = identities
            .into_iter()
            .map(|identity| Accumulator {
                identity,
                total: ScopeCounts::default(),
                days: context
                    .source_dates
                    .iter()
                    .map(|&d| (d, ScopeCounts::default()))
                    .collect(),
            })
            .collect();
        Ok(Self {
            policy: context.policy.clone(),
            schema_hash: context.schema.content_hash().into(),
            track: context.track,
            samples: context.samples.to_vec(),
            source_dates: context.source_dates.to_vec(),
            rules: context.rules.clone(),
            processed: 0,
            input_hash: plan_hash.clone(),
            plan_hash,
            accumulators,
        })
    }

    /// Seven immutable baseline rows per original sample; exact original 128-row batching.
    /// All checks and hashing precede mutation. Counters cannot exceed the registered sample bound.
    pub fn accept(&mut self, batch: &[Vec<ComparisonTriggerRow>]) -> Result<()> {
        self.accept_rows(&batch.iter().map(Vec::as_slice).collect::<Vec<_>>())
    }

    /// Borrow page-owned rows so binding does not duplicate a full prediction batch.
    pub fn accept_rows(&mut self, batch: &[&[ComparisonTriggerRow]]) -> Result<()> {
        self.accept_decisions(batch, None, &|| Ok(()))
    }

    pub(super) fn accept_threshold_rows<E: From<DomainError>>(
        &mut self,
        batch: &[&[ComparisonTriggerRow]],
        rule: &ValidationThresholdRule,
        check: &dyn Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        if &self.policy != rule.policy() {
            return Err(conflict().into());
        }
        self.accept_decisions(batch, Some(rule), check)
    }

    fn accept_decisions<E: From<DomainError>>(
        &mut self,
        batch: &[&[ComparisonTriggerRow]],
        threshold: Option<&ValidationThresholdRule>,
        check: &dyn Fn() -> std::result::Result<(), E>,
    ) -> std::result::Result<(), E> {
        check()?;
        let remaining = self.samples.len() - self.processed;
        if batch.len() > self.rules.batch_size {
            return Err(capacity().into());
        }
        if remaining == 0 || batch.len() != remaining.min(self.rules.batch_size) {
            return Err(conflict().into());
        }
        bounded_encoding(&batch, self.rules.maximum_batch_bytes)?;
        let mut input_hash = self.input_hash.clone();
        let mut decisions = Vec::new();
        let input_policy = threshold.map_or(&self.policy, ValidationThresholdRule::original_policy);
        for (offset, rows) in batch.iter().enumerate() {
            check()?;
            bounded_encoding(rows, self.rules.maximum_sample_bytes)?;
            if rows.len() != ResearchBaseline::ALL.len() {
                return Err(conflict().into());
            }
            let expected = &self.samples[self.processed + offset];
            let first = &rows[0];
            let mut component_index = 0;
            let mut states = Vec::new();
            for (baseline, row) in ResearchBaseline::ALL.iter().zip(rows.iter()) {
                check()?;
                if row.baseline() != *baseline
                    || row.sample_id() != expected.sample_id
                    || row.context().trigger_at != expected.trigger_at
                    || row.policy_hash() != input_policy.content_hash()
                    || row.track() != self.track
                    || row.context() != first.context()
                    || row.original_isolation() != first.original_isolation()
                    || row.original_label() != first.original_label()
                    || row.outcome() != first.outcome()
                {
                    return Err(conflict().into());
                }
                let (model_hash, tuning_hash) = match row.prediction() {
                    ComparisonTriggerPrediction::PreparationFailure {
                        model_hash,
                        tuning_hash,
                        ..
                    } => (model_hash.as_str(), Some(tuning_hash.as_str())),
                    ComparisonTriggerPrediction::Linear {
                        prediction,
                        tuning_hash,
                        ..
                    } => (prediction.model_hash.as_str(), Some(tuning_hash.as_str())),
                    ComparisonTriggerPrediction::B0 { prediction } => {
                        (prediction.model_hash.as_str(), None)
                    }
                };
                let count = if *baseline == ResearchBaseline::B0 {
                    2
                } else {
                    1
                };
                if row.components().len() != count {
                    return Err(conflict().into());
                }
                for component in row.components() {
                    check()?;
                    let identity = &self.accumulators[component_index].identity;
                    if identity.baseline != *baseline
                        || identity.component != component.kind
                        || identity.model_hash != model_hash
                        || identity.tuning_hash.as_deref() != tuning_hash
                    {
                        return Err(conflict().into());
                    }
                    component_index += 1;
                }
                if let Some(rule) = threshold {
                    states.push(rule.evaluate(row)?);
                }
            }
            input_hash = if let Some(rule) = threshold {
                threshold_input_hash(&input_hash, self.processed + offset, rows, rule, &states)?
            } else {
                detection_input_hash(&input_hash, self.processed + offset, rows)?
            };
            if threshold.is_some() {
                decisions.push(states);
            }
        }
        check()?;
        // Infallible after complete validation: no partial counters on a rejected batch.
        for (offset, rows) in batch.iter().enumerate() {
            let mut component_index = 0;
            for (model, row) in rows.iter().enumerate() {
                for (component_ordinal, component) in row.components().iter().enumerate() {
                    let accumulator = &mut self.accumulators[component_index];
                    let day = accumulator
                        .days
                        .get_mut(&date(row.context().trigger_at))
                        .expect("declared source date validated");
                    if threshold.is_some() {
                        let state = decisions[offset][model][component_ordinal];
                        accumulator.total.observe_state(row, component, state);
                        day.observe_state(row, component, state);
                    } else {
                        accumulator.total.observe(row, component);
                        day.observe(row, component);
                    }
                    component_index += 1;
                }
            }
        }
        self.processed += batch.len();
        self.input_hash = input_hash;
        Ok(())
    }

    pub fn finish(self) -> Result<ComparisonDetectionSummary> {
        if self.processed != self.samples.len() {
            return Err(conflict());
        }
        let event_defined = matches!(
            self.policy.target().response,
            ResearchResponse::Binary { .. }
        ) || self.policy.outcome_event().is_some();
        let mut detectors = vec![];
        for accumulator in self.accumulators {
            let supported = accumulator.identity.original_capability.status
                != ResearchCapabilityStatus::Unsupported;
            let predictor = accumulator.identity.predictor_available;
            detectors.push(ComparisonDetectorSummary {
                identity: accumulator.identity,
                total: accumulator
                    .total
                    .finish(event_defined, supported, predictor)?,
                days: accumulator
                    .days
                    .into_iter()
                    .map(|(d, c)| Ok((d, c.finish(event_defined, supported, predictor)?)))
                    .collect::<Result<_>>()?,
            });
        }
        let mut limitations = vec![
            "registered_candidate_union_not_whole_market".into(),
            "exploratory_counts_not_oos_validity".into(),
        ];
        if self.track == ResearchTrack::Detector {
            limitations
                .push("model_specific_predictable_subsets_not_incremental_comparison".into());
        }
        let mut result = ComparisonDetectionSummary {
            version: COMPARISON_DETECTION_VERSION.into(),
            policy_hash: self.policy.content_hash().into(),
            schema_hash: self.schema_hash,
            track: self.track,
            declared_sample_count: self.processed,
            source_dates: self.source_dates.to_vec(),
            plan_hash: self.plan_hash,
            input_hash: self.input_hash,
            research_eligible: false,
            limitations,
            detectors,
            content_hash: String::new(),
        };
        result.content_hash = content_hash(&(COMPARISON_DETECTION_VERSION, &result))?;
        bounded_encoding(&result, self.rules.maximum_frozen_bytes)?;
        Ok(result)
    }
}

#[cfg(test)]
#[path = "comparison_detection_tests.rs"]
pub(crate) mod tests;
