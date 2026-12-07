//! Actual published model evidence and original eligible rows; not complete holdout history.
use super::{
    comparison_body_queries::{ComparisonModelView, check_publication},
    comparison_linear_preparation::ComparisonCandidateResult,
    comparison_model::ComparisonModelInput,
    comparison_model_restoration::{RestoredComparisonModel, RestoredComparisonModels},
    comparison_queries::{ComparisonReadContext, ComparisonReadOrigin, ComparisonUnitIndex},
    comparison_runs::ComparisonInputPage,
    comparison_samples::size,
    comparison_statistics_restoration::{ComparisonPublication, RestoredComparisonTraining},
    comparison_tuning_preparation::ComparisonTuningResult,
    error::Result,
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration_scope::{ValidationRegistrationScopes, tick},
    validation_research_input_history::{ValidationPriorResearchInput, space},
};
use crate::domain::{
    comparison_b0::{ComparisonB0Control, ComparisonB0TrainingResponse, ComparisonB0TrainingState},
    comparison_linear::{
        ComparisonCandidateFailure, ComparisonCandidateFit, ComparisonCandidateFitStatus,
        ComparisonTrainingEligibility,
    },
    comparison_tuning::ComparisonTuningSelection,
    error::DomainError,
    research_capabilities::ResearchBaseline,
    research_partitions::ResearchStage,
    state_inputs::conflict,
    validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::BTreeMap;
use uuid::Uuid;

pub struct ValidationComparisonModelHistoryQuery<'a> {
    pub scopes: &'a ValidationRegistrationScopes,
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
    pub timeout_seconds: u32,
}
pub trait ValidationComparisonModelHistoryRepository {
    fn validation_comparison_model_history(
        &self,
        query: ValidationComparisonModelHistoryQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<ValidationComparisonModelHistory>> + Send;
}

#[derive(Debug, Serialize)]
pub struct ValidationCandidateFitEvidence {
    pub penalty: String,
    pub status: ComparisonCandidateFitStatus,
    pub error: Option<DomainError>,
    pub parameter_hash: Option<String>,
}
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ValidationCandidateEvidence {
    Calculated {
        training: ComparisonTrainingEligibility,
        statistics_hash: String,
        fits: Vec<ValidationCandidateFitEvidence>,
    },
    NumericalFailure {
        failure: ComparisonCandidateFailure,
    },
}
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ValidationTuningEvidence {
    Calculated {
        selection: Box<ComparisonTuningSelection>,
    },
    CandidateNumericalFailure {
        failure: ComparisonCandidateFailure,
    },
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationPublishedModelEvidence {
    B0 {
        training_state: ComparisonB0TrainingState,
        training_pool: Vec<ComparisonB0TrainingResponse>,
        historical: ComparisonB0Control,
    },
    Linear {
        candidates_hash: String,
        tuning_hash: String,
        candidates: Box<ValidationCandidateEvidence>,
        tuning: Box<ValidationTuningEvidence>,
    },
}
#[derive(Debug, Serialize)]
#[serde(tag = "publication", rename_all = "snake_case")]
pub enum ValidationPriorModel {
    Unpublished {
        planned_ordinal: usize,
    },
    Published {
        receipt: Box<ComparisonPublication>,
        training_receipt: Box<ComparisonPublication>,
        content_hash: String,
        evidence: Box<ValidationPublishedModelEvidence>,
    },
}

#[derive(Debug, Serialize)]
pub struct ValidationPriorComparisonModels {
    pub(crate) context: ComparisonReadContext,
    pub(crate) request: Box<super::comparison_request::ComparisonRequest>,
    pub(crate) state_at_snapshot: String,
    pub(crate) original: Box<ValidationPriorResearchInput>,
    /// Original complete physical directory; each body is restored in this same snapshot.
    pub(crate) directory: Vec<ComparisonUnitIndex>,
    pub(crate) page_hashes: Vec<String>,
    /// One seven-bit mask per original physical row. Eligibility is distinct from use/fit success.
    pub(crate) label_eligibility: Vec<u8>,
    pub(crate) models: BTreeMap<ResearchBaseline, ValidationPriorModel>,
    pub(crate) publications:
        super::validation_comparison_publications::ValidationComparisonPublications,
}
impl ValidationPriorComparisonModels {
    pub fn request(&self) -> &super::comparison_request::ComparisonRequest {
        &self.request
    }
    pub fn context(&self) -> &ComparisonReadContext {
        &self.context
    }
    pub fn state_at_snapshot(&self) -> &str {
        &self.state_at_snapshot
    }
    pub fn original(&self) -> &ValidationPriorResearchInput {
        &self.original
    }
    pub fn directory(&self) -> &[ComparisonUnitIndex] {
        &self.directory
    }
    pub fn label_eligibility(&self) -> &[u8] {
        &self.label_eligibility
    }
    pub fn models(&self) -> &BTreeMap<ResearchBaseline, ValidationPriorModel> {
        &self.models
    }
    pub fn publications(
        &self,
    ) -> &super::validation_comparison_publications::ValidationComparisonPublications {
        &self.publications
    }
}

/// Physical models from all original comparison states; not first-use or complete-history authority.
/// ```compile_fail
/// let _: dx::application::validation_comparison_model_history::ValidationComparisonModelHistory = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn alter(h: &mut dx::application::validation_comparison_model_history::ValidationComparisonModelHistory) { h.sources().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationComparisonModelHistory {
    pub(crate) version: &'static str,
    pub(crate) protocol_id: Uuid,
    pub(crate) protocol_hash: String,
    pub(crate) inventory_hash: String,
    pub(crate) snapshot_revision: i64,
    pub(crate) snapshot_read_at: DateTime<Utc>,
    pub(crate) sources: Vec<ValidationPriorComparisonModels>,
    pub(crate) content_hash: String,
    #[serde(skip)]
    pub(crate) retained: usize,
    #[serde(skip)]
    pub(crate) source_bytes: usize,
    #[serde(skip)]
    pub(crate) visits: usize,
}
impl ValidationComparisonModelHistory {
    pub fn sources(&self) -> &[ValidationPriorComparisonModels] {
        &self.sources
    }
    pub fn snapshot_revision(&self) -> i64 {
        self.snapshot_revision
    }
    pub fn snapshot_read_at(&self) -> DateTime<Utc> {
        self.snapshot_read_at
    }
    pub fn source_bytes_used(&self) -> usize {
        self.source_bytes
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

pub(crate) fn accept_page(
    source: &mut ValidationPriorComparisonModels,
    page: &ComparisonInputPage,
    held: usize,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    check()?;
    let frozen = page.frozen();
    if frozen.ordinal() != source.page_hashes.len() {
        return Err(conflict("validation_model_history_page").into());
    }
    // The actual repository has already revalidated complete features, cohort selection and original rows.
    let mut masks = Vec::with_capacity(frozen.features.len());
    for (feature, cohort) in frozen.features.iter().zip(&frozen.cohorts) {
        tick(visits, 1, check)?;
        let index = source.label_eligibility.len() + masks.len();
        let original = source
            .original
            .rows()
            .get(index)
            .ok_or_else(|| conflict("validation_model_history_row"))?;
        if original.ordinal() != feature.original.ordinal
            || original.sample_id() != feature.original.sample_id
            || original.stage() != feature.original.isolation.stage
            || cohort.ordinal != index
        {
            return Err(conflict("validation_model_history_row").into());
        }
        let mut mask = 0;
        for (bit, b) in ResearchBaseline::ALL.iter().enumerate() {
            tick(visits, 1, check)?;
            if cohort
                .selection
                .models
                .get(b)
                .ok_or_else(|| conflict("validation_model_history_models"))?
                .label_use_eligible
            {
                mask |= 1 << bit;
            }
        }
        masks.push(mask);
    }
    space(&[
        held,
        size(source, ValidationRules::baseline().maximum_frozen_bytes)?,
        masks.len() * 3,
        256,
    ])?;
    check()?;
    source.label_eligibility.extend(masks);
    source.page_hashes.push(frozen.content_hash().to_owned());
    Ok(())
}

fn fits(values: &[ComparisonCandidateFit]) -> Vec<ValidationCandidateFitEvidence> {
    values
        .iter()
        .map(|v| ValidationCandidateFitEvidence {
            penalty: v.penalty.clone(),
            status: v.status,
            error: v.error.clone(),
            parameter_hash: v.solution.as_ref().map(|s| s.parameter_hash().to_owned()),
        })
        .collect()
}
fn eligible_ids(
    source: &ValidationPriorComparisonModels,
    baseline: ResearchBaseline,
    stage: ResearchStage,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<Vec<String>> {
    if source.original.rows().len() != source.label_eligibility.len() {
        return Err(conflict("validation_model_history_complete_rows").into());
    }
    collect_ids(
        source
            .original
            .rows()
            .iter()
            .zip(&source.label_eligibility)
            .map(|(r, m)| (r.stage(), r.sample_id(), *m)),
        baseline,
        stage,
        visits,
        check,
    )
}
fn collect_ids<'a>(
    rows: impl IntoIterator<Item = (Option<ResearchStage>, &'a str, u8)>,
    baseline: ResearchBaseline,
    stage: ResearchStage,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<Vec<String>> {
    let bit = ResearchBaseline::ALL
        .iter()
        .position(|b| *b == baseline)
        .expect("fixed baseline");
    let mut ids = Vec::new();
    for (purpose, id, mask) in rows {
        tick(visits, 1, check)?;
        if mask & 0x80 != 0 {
            return Err(conflict("validation_model_history_mask").into());
        }
        if purpose == Some(stage) && mask & (1 << bit) != 0 {
            ids.push(id.to_owned());
        }
    }
    ids.sort();
    check()?;
    Ok(ids)
}

#[derive(Serialize)]
struct ModelProjection<'a> {
    context: &'a ComparisonReadContext,
    index: &'a ComparisonUnitIndex,
    training: &'a RestoredComparisonTraining,
    model: &'a RestoredComparisonModel,
}

pub(crate) fn project_restored_model(
    source: &ValidationPriorComparisonModels,
    origin: &ComparisonReadOrigin,
    models: &RestoredComparisonModels,
    baseline: ResearchBaseline,
    held: usize,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationPriorModel> {
    tick(visits, ResearchBaseline::ALL.len(), check)?;
    models.validate_registration(origin.registration())?;
    let model = models
        .models()
        .get(&baseline)
        .ok_or_else(|| conflict("validation_model_history_complete_model"))?;
    let index = origin
        .view()
        .units
        .iter()
        .find(|index| index.unit == *model.model().unit())
        .ok_or_else(|| conflict("validation_model_history_complete_model"))?;
    check_publication(
        origin.registration(),
        &origin.view().context,
        index,
        model.publication(),
        model.content_hash(),
    )?;
    project_model_view(
        source,
        ModelProjection {
            context: &origin.view().context,
            index,
            training: models.training(),
            model,
        },
        baseline,
        held,
        visits,
        check,
    )
}

pub(crate) fn project_model(
    source: &ValidationPriorComparisonModels,
    view: &ComparisonModelView,
    baseline: ResearchBaseline,
    held: usize,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationPriorModel> {
    project_model_view(
        source,
        ModelProjection {
            context: &view.context,
            index: &view.index,
            training: &view.training,
            model: &view.model,
        },
        baseline,
        held,
        visits,
        check,
    )
}

fn project_model_view(
    source: &ValidationPriorComparisonModels,
    view: ModelProjection<'_>,
    baseline: ResearchBaseline,
    held: usize,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationPriorModel> {
    check()?;
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    // Diagnostic copies, original model, original source and hash workspace share the request allowance.
    space(&[
        held,
        size(&view, maximum)?,
        size(&view, maximum)?,
        size(&view, maximum)?,
        source.original.rows().len() * 256,
    ])?;
    if view.context != &source.context || !source.directory.contains(view.index) {
        return Err(conflict("validation_model_history_context").into());
    }
    let train = eligible_ids(source, baseline, ResearchStage::Train, visits, check)?;
    let tune = eligible_ids(source, baseline, ResearchStage::Tune, visits, check)?;
    let evidence = match view.model.model() {
        ComparisonModelInput::B0 { prepared } => {
            let model = prepared.model();
            if baseline != ResearchBaseline::B0
                || model
                    .training_pool()
                    .iter()
                    .map(|r| r.sample_id.as_str())
                    .collect::<Vec<_>>()
                    != train.iter().map(String::as_str).collect::<Vec<_>>()
            {
                return Err(conflict("validation_model_history_b0_pool").into());
            }
            ValidationPublishedModelEvidence::B0 {
                training_state: model.training_state(),
                training_pool: model.training_pool().to_vec(),
                historical: model.historical().clone(),
            }
        }
        ComparisonModelInput::Linear { candidates, tuning } => {
            let candidate = match candidates.result() {
                ComparisonCandidateResult::Calculated {
                    statistics,
                    candidates,
                } => {
                    if candidates.training().eligible_samples != train.len()
                        || statistics.training().eligible_samples != train.len()
                        || statistics.tuning().eligible_samples != tune.len()
                    {
                        return Err(conflict("validation_model_history_training_count").into());
                    }
                    ValidationCandidateEvidence::Calculated {
                        training: candidates.training().clone(),
                        statistics_hash: statistics.content_hash().to_owned(),
                        fits: fits(candidates.candidates()),
                    }
                }
                ComparisonCandidateResult::NumericalFailure { failure } => {
                    ValidationCandidateEvidence::NumericalFailure {
                        failure: failure.clone(),
                    }
                }
            };
            let tuning_evidence = match tuning.result() {
                ComparisonTuningResult::Calculated { selection } => {
                    if selection.eligible_samples() != tune.len() {
                        return Err(conflict("validation_model_history_tuning_count").into());
                    }
                    ValidationTuningEvidence::Calculated {
                        selection: selection.clone(),
                    }
                }
                ComparisonTuningResult::CandidateNumericalFailure { failure } => {
                    ValidationTuningEvidence::CandidateNumericalFailure {
                        failure: failure.clone(),
                    }
                }
            };
            ValidationPublishedModelEvidence::Linear {
                candidates_hash: candidates.content_hash().to_owned(),
                tuning_hash: tuning.content_hash().to_owned(),
                candidates: Box::new(candidate),
                tuning: Box::new(tuning_evidence),
            }
        }
    };
    check()?;
    Ok(ValidationPriorModel::Published {
        receipt: Box::new(view.model.publication().clone()),
        training_receipt: Box::new(view.training.publication().clone()),
        content_hash: view.model.content_hash().to_owned(),
        evidence: Box::new(evidence),
    })
}

#[cfg(test)]
#[path = "validation_comparison_model_history_tests.rs"]
mod tests;
