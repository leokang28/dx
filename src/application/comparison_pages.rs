//! Internal complete pages. Transport decoding cannot create prediction authority.
use super::{
    comparison_detection::ComparisonBoundTriggerSample,
    comparison_prediction_preparation::PreparedComparisonPrediction,
    comparison_queries::{ComparisonReadContext, ComparisonUnitIndex, ComparisonView},
    comparison_samples::size,
    comparison_summary_preparation::budget,
    comparison_work_plan::ComparisonWorkKind,
    error::Result,
};
use crate::domain::{
    comparison_b0::{ComparisonB0ControlKind, ComparisonB0ControlStatus},
    comparison_linear::ComparisonCandidateScoreStatus,
    comparison_trigger::{
        ComparisonTriggerComponentKind, ComparisonTriggerPolicy, ComparisonTriggerPrediction,
        ComparisonTriggerRow, ComparisonTriggerState,
    },
    episode_contract::digest,
    research_capabilities::ResearchBaseline,
    research_request::ResearchResponse,
    state_inputs::conflict,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonPageRequest {
    pub context: ComparisonReadContext,
    pub input_page: usize,
}

#[cfg(test)]
#[path = "comparison_page_tests.rs"]
mod tests;
impl ComparisonPageRequest {
    pub fn validate(&self) -> Result<()> {
        self.context.validate()?;
        let rules = crate::domain::comparison_rules::ComparisonRules::baseline();
        if self.input_page >= rules.maximum_samples.div_ceil(rules.batch_size) {
            return Err(conflict("comparison_page_ordinal").into());
        }
        Ok(())
    }
}

/// Each axis retains its original meaning; label exclusion is not prediction failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonExclusionAxis {
    PredictionInput,
    LabelUse,
    PredictionOutput,
    OutcomeEvaluation,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonExclusionFilter {
    pub baseline: Option<ResearchBaseline>,
    pub axis: Option<ComparisonExclusionAxis>,
}
impl ComparisonExclusionFilter {
    pub fn includes(&self, row: &ComparisonTriggerRow) -> bool {
        if self.baseline.is_some_and(|b| b != row.baseline()) {
            return false;
        }
        let output = || {
            row.components()
                .iter()
                .any(|c| c.state == ComparisonTriggerState::Unknown)
                || match row.prediction() {
                    ComparisonTriggerPrediction::PreparationFailure { .. } => true,
                    ComparisonTriggerPrediction::Linear { prediction, .. } => {
                        prediction.transform_error.is_some()
                            || prediction
                                .scores
                                .iter()
                                .any(|s| s.status != ComparisonCandidateScoreStatus::Available)
                    }
                    ComparisonTriggerPrediction::B0 { prediction } => {
                        prediction.historical.status != ComparisonB0ControlStatus::Available
                            || prediction.random.status != ComparisonB0ControlStatus::Available
                    }
                }
        };
        match self.axis {
            Some(ComparisonExclusionAxis::PredictionInput) => {
                !row.cohort().prediction_input_eligible
            }
            Some(ComparisonExclusionAxis::LabelUse) => !row.cohort().label_use_eligible,
            Some(ComparisonExclusionAxis::PredictionOutput) => output(),
            Some(ComparisonExclusionAxis::OutcomeEvaluation) => !row.outcome().evaluation_eligible,
            None => {
                !row.cohort().prediction_input_eligible
                    || !row.cohort().label_use_eligible
                    || output()
                    || !row.outcome().evaluation_eligible
            }
        }
    }
}

fn visible_pages(view: &ComparisonView) -> usize {
    view.units
        .iter()
        .filter(|u| matches!(u.unit.work, ComparisonWorkKind::Prediction { .. }))
        .count()
}
fn entry(view: &ComparisonView, input_page: usize) -> Result<&ComparisonUnitIndex> {
    view.units.iter().find(|u| matches!(u.unit.work,ComparisonWorkKind::Prediction { input_page:p,.. } if p==input_page))
        .ok_or_else(|| conflict("comparison_page_not_visible").into())
}
fn workspace(view: &ComparisonView, reserved: usize, parts: &[usize]) -> Result<()> {
    // Bound work before trusting the decoded view's policy declaration.
    let maximum = crate::domain::comparison_rules::ComparisonRules::baseline().maximum_frozen_bytes;
    let view_bytes = size(view, maximum)?;
    let retained = budget(
        maximum,
        &[
            reserved, view_bytes, view_bytes, view_bytes, view_bytes, 1024,
        ],
    )?;
    budget(maximum, &[retained, budget(maximum, parts)?])?;
    Ok(())
}

/// Original private preparation bound to a visible original unit, not a JSON credential.
/// ```compile_fail
/// let _: dx::application::comparison_pages::ComparisonPredictionPage = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ComparisonPredictionPage {
    pub context: ComparisonReadContext,
    pub input_page: usize,
    pub next_input_page: Option<usize>,
    pub prediction: PreparedComparisonPrediction,
}
impl ComparisonPredictionPage {
    pub fn new(
        view: &ComparisonView,
        prediction: PreparedComparisonPrediction,
        reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<Self> {
        let ComparisonWorkKind::Prediction { input_page, .. } = prediction.unit().work else {
            return Err(conflict("comparison_page_unit").into());
        };
        let page = Self {
            context: view.context.clone(),
            input_page,
            next_input_page: (input_page + 1 < visible_pages(view)).then_some(input_page + 1),
            prediction,
        };
        page.validate_against(view, reserved, check)?;
        Ok(page)
    }
    pub fn validate_against(
        &self,
        view: &ComparisonView,
        reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<()> {
        check()?;
        let maximum = view.configuration.rules.maximum_frozen_bytes;
        let bytes = size(self, maximum)?;
        workspace(view, reserved, &[bytes, bytes])?;
        view.validate()?;
        let index = entry(view, self.input_page)?;
        let plan = view
            .plan
            .input_pages()
            .get(self.input_page)
            .ok_or_else(|| conflict("comparison_page_plan"))?;
        let body = &self.prediction;
        let policy = ComparisonTriggerPolicy::new(
            &view.original.configuration.target,
            &view.configuration.score_threshold,
            view.configuration.outcome_event.as_ref(),
            &view.configuration.rules,
        )?;
        if self.context != view.context
            || body.job_id() != view.context.job_id
            || body.header_hash() != view.context.header_hash
            || body.unit() != &index.unit
            || body.content_hash() != index.content_hash
            || self.next_input_page
                != (self.input_page + 1 < visible_pages(view)).then_some(self.input_page + 1)
            || body.first_sample() != plan.first_sample
            || body.samples().len() != plan.samples
            || body.registered_samples() != view.original.counts.registered
            || body.original_page_hash() != view.original.batches[self.input_page].plan.content_hash
            || body.schema_hash() != view.plan.model_schema_hash
            || body.policy() != &policy
            || !digest(body.input_page_hash())
            || !digest(body.model_set_hash())
            || body
                .model_publications()
                .keys()
                .copied()
                .collect::<Vec<_>>()
                != ResearchBaseline::ALL
        {
            return Err(conflict("comparison_prediction_page").into());
        }
        for (baseline, actual) in body.model_publications() {
            let model = view.units.iter().find(|u| matches!(u.unit.work,ComparisonWorkKind::Model {baseline:b,..} if b==*baseline))
                .ok_or_else(|| conflict("comparison_page_model"))?;
            if actual.job_id != view.context.job_id
                || actual.header_hash != view.context.header_hash
                || actual.build_fingerprint != view.context.build_fingerprint
                || actual.ordinal != model.unit.ordinal
                || actual.content_hash != model.content_hash
                || actual.committed_at.max(actual.receipt_committed_at) != model.available_at
            {
                return Err(conflict("comparison_page_model").into());
            }
        }
        let binary = matches!(
            view.original.configuration.target.response,
            ResearchResponse::Binary { .. }
        );
        let b0_kinds = if binary {
            [
                ComparisonB0ControlKind::TrainingRate,
                ComparisonB0ControlKind::SeededUniformScore,
            ]
        } else {
            [
                ComparisonB0ControlKind::TrainingMean,
                ComparisonB0ControlKind::SeededTrainingResponse,
            ]
        };
        let mut previous: Option<&str> = None;
        for (offset, sample) in body.samples().iter().enumerate() {
            check()?;
            if sample.ordinal != plan.first_sample + offset
                || !digest(&sample.original_sample_hash)
                || !digest(&sample.feature_row_hash)
                || sample
                    .triggers
                    .iter()
                    .map(|r| r.baseline())
                    .collect::<Vec<_>>()
                    != ResearchBaseline::ALL
            {
                return Err(conflict("comparison_page_sample").into());
            }
            let first = &sample.triggers[0];
            if previous.is_some_and(|p| p >= first.sample_id()) {
                return Err(conflict("comparison_page_order").into());
            }
            previous = Some(first.sample_id());
            for row in &sample.triggers {
                if row.sample_id() != first.sample_id()
                    || row.context() != first.context()
                    || row.original_isolation() != first.original_isolation()
                    || row.original_label() != first.original_label()
                    || row.track() != view.original.configuration.track
                    || row.policy_hash() != policy.content_hash()
                {
                    return Err(conflict("comparison_page_trigger").into());
                }
                let kinds: Vec<_> = row.components().iter().map(|c| c.kind).collect();
                let expected = if row.baseline() == ResearchBaseline::B0 {
                    b0_kinds
                        .into_iter()
                        .map(ComparisonTriggerComponentKind::B0)
                        .collect()
                } else {
                    vec![ComparisonTriggerComponentKind::SelectedLinear]
                };
                if kinds != expected {
                    return Err(conflict("comparison_page_components").into());
                }
            }
        }
        check()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonExclusionPage {
    pub context: ComparisonReadContext,
    pub input_page: usize,
    pub source_content_hash: String,
    pub scanned_samples: usize,
    pub next_input_page: Option<usize>,
    pub filter: ComparisonExclusionFilter,
    /// Only matching model rows, always retaining their entire original reasons.
    pub samples: Vec<ComparisonBoundTriggerSample>,
}
impl ComparisonExclusionPage {
    pub fn from_predictions(
        view: &ComparisonView,
        page: &ComparisonPredictionPage,
        filter: ComparisonExclusionFilter,
        reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<Self> {
        page.validate_against(view, reserved, check)?;
        let bytes = size(page, view.configuration.rules.maximum_frozen_bytes)?;
        workspace(view, reserved, &[bytes, bytes, bytes])?;
        let mut samples = Vec::new();
        for row in page.prediction.samples() {
            check()?;
            let triggers: Vec<_> = row
                .triggers
                .iter()
                .filter(|r| filter.includes(r))
                .cloned()
                .collect();
            if !triggers.is_empty() {
                samples.push(ComparisonBoundTriggerSample {
                    ordinal: row.ordinal,
                    original_sample_hash: row.original_sample_hash.clone(),
                    feature_row_hash: row.feature_row_hash.clone(),
                    snapshot_id: row.snapshot_id.clone(),
                    episode_id: row.episode_id.clone(),
                    triggers,
                });
            }
        }
        let result = Self {
            context: page.context.clone(),
            input_page: page.input_page,
            source_content_hash: page.prediction.content_hash().into(),
            scanned_samples: page.prediction.samples().len(),
            next_input_page: page.next_input_page,
            filter,
            samples,
        };
        workspace(
            view,
            reserved,
            &[
                bytes,
                size(&result, view.configuration.rules.maximum_frozen_bytes)?,
            ],
        )?;
        Ok(result)
    }
    pub fn validate_against_predictions(
        &self,
        view: &ComparisonView,
        page: &ComparisonPredictionPage,
        reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<()> {
        let held = budget(
            view.configuration.rules.maximum_frozen_bytes,
            &[
                reserved,
                size(self, view.configuration.rules.maximum_frozen_bytes)?,
            ],
        )?;
        if *self != Self::from_predictions(view, page, self.filter, held, check)? {
            return Err(conflict("comparison_exclusion_page").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ComparisonPageCounts {
    pub pages: usize,
    pub scanned_samples: usize,
    pub model_rows: usize,
    pub components: usize,
    pub excluded_samples: usize,
    pub excluded_model_rows: usize,
}
#[derive(Debug, Serialize)]
pub struct ComparisonPageScan {
    pub counts: ComparisonPageCounts,
    pub filter: ComparisonExclusionFilter,
    pub registered_samples: usize,
    pub complete_prediction_population: bool,
    pub partial_comparison: bool,
}
#[derive(Clone)]
pub struct ComparisonPageProgress<'a> {
    view: &'a ComparisonView,
    filter: ComparisonExclusionFilter,
    reserved: usize,
    counts: ComparisonPageCounts,
    last_id: Option<String>,
    model_set_hash: Option<String>,
}

#[derive(Serialize)]
pub(super) struct ComparisonPageContinuation {
    context: ComparisonReadContext,
    filter: ComparisonExclusionFilter,
    counts: ComparisonPageCounts,
    last_id: Option<String>,
    model_set_hash: Option<String>,
}
impl ComparisonPageContinuation {
    pub(super) fn accepted_pages(&self) -> usize {
        self.counts.pages
    }
    pub(super) fn resume(
        self,
        view: &ComparisonView,
        reserved: usize,
        extra: usize,
    ) -> Result<ComparisonPageProgress<'_>> {
        if self.context != view.context || self.counts.pages > visible_pages(view) {
            return Err(conflict("comparison_page_continuation").into());
        }
        workspace(
            view,
            budget(
                view.configuration.rules.maximum_frozen_bytes,
                &[reserved, extra],
            )?,
            &[],
        )?;
        view.validate()?;
        Ok(ComparisonPageProgress {
            view,
            filter: self.filter,
            reserved,
            counts: self.counts,
            last_id: self.last_id,
            model_set_hash: self.model_set_hash,
        })
    }
}
impl<'a> ComparisonPageProgress<'a> {
    pub(super) fn continuation_bytes(&self, maximum: usize) -> Result<usize> {
        size(
            &(
                &self.view.context,
                &self.filter,
                &self.counts,
                &self.last_id,
                &self.model_set_hash,
            ),
            maximum,
        )
    }
    pub(super) fn into_continuation(self) -> ComparisonPageContinuation {
        ComparisonPageContinuation {
            context: self.view.context.clone(),
            filter: self.filter,
            counts: self.counts,
            last_id: self.last_id,
            model_set_hash: self.model_set_hash,
        }
    }
    pub fn new(
        view: &'a ComparisonView,
        filter: ComparisonExclusionFilter,
        reserved: usize,
    ) -> Result<Self> {
        workspace(view, reserved, &[])?;
        view.validate()?;
        Ok(Self {
            view,
            filter,
            reserved,
            counts: ComparisonPageCounts::default(),
            last_id: None,
            model_set_hash: None,
        })
    }
    pub fn counts(&self) -> &ComparisonPageCounts {
        &self.counts
    }
    fn held(&self) -> Result<usize> {
        budget(
            self.view.configuration.rules.maximum_frozen_bytes,
            &[
                self.reserved,
                size(
                    &(&self.counts, &self.last_id, &self.model_set_hash),
                    self.view.configuration.rules.maximum_frozen_bytes,
                )?,
                512,
            ],
        )
    }
    pub fn accept(
        &mut self,
        page: &ComparisonPredictionPage,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<()> {
        self.accept_reserved(page, 0, check)
    }
    pub(crate) fn accept_reserved(
        &mut self,
        page: &ComparisonPredictionPage,
        extra: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<()> {
        let held = budget(
            self.view.configuration.rules.maximum_frozen_bytes,
            &[self.held()?, extra],
        )?;
        page.validate_against(self.view, held, check)?;
        if page.input_page != self.counts.pages
            || self
                .model_set_hash
                .as_ref()
                .is_some_and(|h| h != page.prediction.model_set_hash())
        {
            return Err(conflict("comparison_page_sequence").into());
        }
        let mut counts = self.counts.clone();
        let mut last = self.last_id.clone();
        for row in page.prediction.samples() {
            check()?;
            let id = row.triggers[0].sample_id();
            if last.as_ref().is_some_and(|s| s.as_str() >= id) {
                return Err(conflict("comparison_page_order").into());
            }
            last = Some(id.to_owned());
            counts.scanned_samples += 1;
            counts.model_rows += row.triggers.len();
            counts.components += row
                .triggers
                .iter()
                .map(|r| r.components().len())
                .sum::<usize>();
            let excluded = row
                .triggers
                .iter()
                .filter(|r| self.filter.includes(r))
                .count();
            counts.excluded_model_rows += excluded;
            counts.excluded_samples += usize::from(excluded > 0);
        }
        check()?;
        counts.pages += 1;
        self.counts = counts;
        self.last_id = last;
        self.model_set_hash = Some(page.prediction.model_set_hash().into());
        Ok(())
    }
    pub fn accept_with_exclusions(
        &mut self,
        page: &ComparisonPredictionPage,
        excluded: &ComparisonExclusionPage,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<()> {
        if excluded.filter != self.filter {
            return Err(conflict("comparison_exclusion_filter").into());
        }
        excluded.validate_against_predictions(self.view, page, self.held()?, check)?;
        let bytes = size(excluded, self.view.configuration.rules.maximum_frozen_bytes)?;
        // Exclusions stay held while the full page is checked, under the same allowance.
        self.accept_reserved(page, bytes, check)
    }
    pub fn finish(self) -> Result<ComparisonPageScan> {
        if self.counts.pages != visible_pages(self.view)
            || self.counts.scanned_samples != self.view.published_prediction_samples
            || self.counts.model_rows != self.counts.scanned_samples * 7
            || self.counts.components != self.counts.scanned_samples * 8
        {
            return Err(conflict("comparison_pages_incomplete").into());
        }
        Ok(ComparisonPageScan {
            complete_prediction_population: self.counts.scanned_samples
                == self.view.original.counts.registered
                && self.counts.pages == self.view.plan.input_pages().len(),
            counts: self.counts,
            filter: self.filter,
            registered_samples: self.view.original.counts.registered,
            partial_comparison: self.view.partial,
        })
    }
}
