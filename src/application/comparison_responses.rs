//! Public read projections, not execution authority or a substitute for source reads.
pub use super::comparison_response_bodies::*;
use super::{
    comparison_body_queries::{ComparisonModelView, ComparisonSummaryView},
    comparison_model::ComparisonModelInput,
    comparison_pages::{ComparisonExclusionPage, ComparisonPredictionPage},
    comparison_queries::{ComparisonReadContext, ComparisonUnitIndex, ComparisonView},
    comparison_samples::size,
    comparison_statistics_restoration::ComparisonPublication,
    comparison_work_plan::ComparisonWorkKind,
    error::Result,
    history_inputs::capacity,
};
use crate::domain::{
    comparison_rules::ComparisonRules, policy::content_hash, state_inputs::conflict,
};
use serde::Serialize;

pub const COMPARISON_RESPONSE_VERSION: &str = "m4-comparison-read-v1";

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonResponseKind {
    View,
    Model,
    Summary,
    Prediction,
    Exclusions,
}

/// A display/transport envelope. It cannot be decoded into a publishable model.
/// ```compile_fail
/// let _: dx::application::comparison_responses::ComparisonDirectoryResponse<'_> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ComparisonResponse<T> {
    version: &'static str,
    kind: ComparisonResponseKind,
    payload: T,
    /// SHA256 of canonical [version, kind, payload], distinct from stored roots.
    response_hash: String,
    #[serde(skip)]
    required_bytes: usize,
    #[serde(skip)]
    encoded_bytes: usize,
}
impl<T> ComparisonResponse<T> {
    pub fn response_hash(&self) -> &str {
        &self.response_hash
    }
    /// Includes the original retained input, caller reservation and encoding workspace.
    pub fn required_bytes(&self) -> usize {
        self.required_bytes
    }
    pub fn encoded_bytes(&self) -> usize {
        self.encoded_bytes
    }
}
pub type ComparisonDirectoryResponse<'a> = ComparisonResponse<ComparisonDirectoryPayload<'a>>;
pub type ComparisonModelResponse<'a> = ComparisonResponse<ComparisonModelPayload<'a>>;
pub type ComparisonSummaryResponse<'a> = ComparisonResponse<ComparisonSummaryPayload<'a>>;
pub type ComparisonPredictionResponse<'a> = ComparisonResponse<ComparisonPredictionPayload<'a>>;
pub type ComparisonExclusionResponse<'a> = ComparisonResponse<ComparisonExclusionPayload<'a>>;

fn maximum() -> usize {
    ComparisonRules::baseline().maximum_frozen_bytes
}
fn charge(parts: &[usize]) -> Result<usize> {
    parts
        .iter()
        .try_fold(0usize, |sum, n| sum.checked_add(*n))
        .filter(|n| *n <= maximum())
        .ok_or_else(|| capacity("comparison_response_workspace").into())
}
fn preflight(original: usize, reserved: usize, publications: usize) -> Result<usize> {
    let metadata = publications
        .checked_mul(1024)
        .ok_or_else(|| capacity("comparison_response_workspace"))?;
    // Each small publication projection only allocates its 64-byte opaque hash.
    // Preflight precedes construction of its vector/map and hash temporaries.
    charge(&[original, reserved, metadata, 2048])
}
fn finish<T: Serialize>(
    kind: ComparisonResponseKind,
    payload: T,
    held: usize,
    check: &dyn Fn() -> Result<()>,
) -> Result<ComparisonResponse<T>> {
    check()?;
    let bytes = size(&(COMPARISON_RESPONSE_VERSION, kind, &payload), maximum())?;
    // Retained source plus canonical Value, hash bytes and final output buffer.
    let required_bytes = charge(&[
        held,
        bytes
            .checked_mul(4)
            .ok_or_else(|| capacity("comparison_response_workspace"))?,
    ])?;
    let response_hash = content_hash(&(COMPARISON_RESPONSE_VERSION, kind, &payload))?;
    let mut response = ComparisonResponse {
        version: COMPARISON_RESPONSE_VERSION,
        kind,
        payload,
        response_hash,
        required_bytes,
        encoded_bytes: 0,
    };
    response.encoded_bytes = size(&response, maximum())?;
    check()?;
    Ok(response)
}
fn binding(
    context: &ComparisonReadContext,
    index: &ComparisonUnitIndex,
    source: &ComparisonPublication,
) -> Result<()> {
    context.validate()?;
    if source.job_id != context.job_id
        || source.header_hash != context.header_hash
        || source.build_fingerprint != context.build_fingerprint
        || source.ordinal != index.unit.ordinal
        || source.content_hash != index.content_hash
        || index.unit.ordinal >= context.through_units
        || source.committed_at.max(source.receipt_committed_at) != index.available_at
        || index.available_at > context.read_as_of
    {
        return Err(conflict("comparison_response_publication").into());
    }
    Ok(())
}
fn page_index(view: &ComparisonView, ordinal: usize) -> Result<&ComparisonUnitIndex> {
    view.units.iter().find(|index| matches!(index.unit.work, ComparisonWorkKind::Prediction { input_page, .. } if input_page == ordinal))
        .ok_or_else(|| conflict("comparison_response_page").into())
}

pub fn directory_response<'a>(
    source: &'a ComparisonView,
    reserved: usize,
    check: &dyn Fn() -> Result<()>,
) -> Result<ComparisonDirectoryResponse<'a>> {
    check()?;
    let held = preflight(size(source, maximum())?, reserved, 0)?;
    source.validate()?;
    finish(
        ComparisonResponseKind::View,
        ComparisonDirectoryPayload { view: source },
        held,
        check,
    )
}

pub fn model_response<'a>(
    source: &'a ComparisonModelView,
    reserved: usize,
    check: &dyn Fn() -> Result<()>,
) -> Result<ComparisonModelResponse<'a>> {
    check()?;
    let model = source.model.model();
    let publications = match model {
        ComparisonModelInput::B0 { .. } => 2,
        ComparisonModelInput::Linear { candidates, .. } => candidates.batches().len() + 3,
    };
    let held = preflight(size(source, maximum())?, reserved, publications)?;
    binding(&source.context, &source.index, source.model.publication())?;
    if model.unit() != &source.index.unit
        || source.model.content_hash() != source.index.content_hash
    {
        return Err(conflict("comparison_response_model").into());
    }
    let model = match model {
        ComparisonModelInput::B0 { prepared } => ComparisonModelPayloadBody::B0 { prepared },
        ComparisonModelInput::Linear { candidates, tuning } => {
            let mut batches = Vec::with_capacity(candidates.batches().len());
            for batch in candidates.batches() {
                check()?;
                batches.push(ComparisonCandidateBatchPayload {
                    samples: batch.samples,
                    publication: ComparisonPublicationResponse::new(&batch.publication)?,
                    model: &batch.model,
                });
            }
            ComparisonModelPayloadBody::Linear {
                candidates: Box::new(ComparisonCandidatePayload {
                    version: candidates.version(),
                    job_id: candidates.job_id(),
                    header_hash: candidates.header_hash(),
                    unit: candidates.unit(),
                    registered_samples: candidates.registered_samples(),
                    training_hash: candidates.training_hash(),
                    training_publication: candidates
                        .training_publication()
                        .map(ComparisonPublicationResponse::new)
                        .transpose()?,
                    batches,
                    result: candidates.result(),
                    source_content_hash: candidates.content_hash(),
                }),
                tuning,
            }
        }
    };
    finish(
        ComparisonResponseKind::Model,
        ComparisonModelPayload {
            context: &source.context,
            index: &source.index,
            training: ComparisonTrainingPayload {
                training: source.training.training(),
                publication: ComparisonPublicationResponse::new(source.training.publication())?,
            },
            model: ComparisonPublishedModelPayload {
                model,
                publication: ComparisonPublicationResponse::new(source.model.publication())?,
                source_content_hash: source.model.content_hash(),
            },
        },
        held,
        check,
    )
}

pub fn summary_response<'a>(
    source: &'a ComparisonSummaryView,
    reserved: usize,
    check: &dyn Fn() -> Result<()>,
) -> Result<ComparisonSummaryResponse<'a>> {
    check()?;
    let body = &source.summary;
    let original = charge(&[
        size(&(&source.context, &source.index), maximum())?,
        body.retained_bytes(maximum())?,
    ])?;
    let held = preflight(
        original,
        reserved,
        1 + body.model_publications().len() + body.prediction_publications().len(),
    )?;
    source.context.validate()?;
    if body.job_id() != source.context.job_id
        || body.header_hash() != source.context.header_hash
        || body.unit() != &source.index.unit
        || body.content_hash() != source.index.content_hash
        || body.unit().work != ComparisonWorkKind::Summary
        || source.index.unit.ordinal >= source.context.through_units
        || source.index.available_at > source.context.read_as_of
    {
        return Err(conflict("comparison_response_summary").into());
    }
    let mut model_publications = std::collections::BTreeMap::new();
    for (baseline, publication) in body.model_publications() {
        check()?;
        model_publications.insert(*baseline, ComparisonPublicationResponse::new(publication)?);
    }
    let mut prediction_publications = Vec::with_capacity(body.prediction_publications().len());
    for publication in body.prediction_publications() {
        check()?;
        prediction_publications.push(ComparisonPublicationResponse::new(publication)?);
    }
    finish(
        ComparisonResponseKind::Summary,
        ComparisonSummaryPayload {
            context: &source.context,
            index: &source.index,
            summary: ComparisonSummaryBody {
                version: body.version(),
                job_id: body.job_id(),
                header_hash: body.header_hash(),
                unit: body.unit(),
                model_set_hash: body.model_set_hash(),
                training_publication: ComparisonPublicationResponse::new(
                    body.training_publication(),
                )?,
                model_publications,
                original_counts: body.original_counts(),
                prediction_publications,
                detection: body.detection(),
                delay: body.delay(),
                source_content_hash: body.content_hash(),
            },
        },
        held,
        check,
    )
}

pub fn prediction_response<'a>(
    view: &'a ComparisonView,
    source: &'a ComparisonPredictionPage,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<ComparisonPredictionResponse<'a>> {
    check()?;
    let body = &source.prediction;
    let held = preflight(
        charge(&[size(view, maximum())?, size(source, maximum())?])?,
        reserved,
        body.model_publications().len(),
    )?;
    source.validate_against(view, reserved, check)?;
    let index = page_index(view, source.input_page)?;
    let mut model_publications = std::collections::BTreeMap::new();
    for (baseline, publication) in body.model_publications() {
        check()?;
        model_publications.insert(*baseline, ComparisonPublicationResponse::new(publication)?);
    }
    finish(
        ComparisonResponseKind::Prediction,
        ComparisonPredictionPayload {
            context: &source.context,
            index,
            input_page: source.input_page,
            next_input_page: source.next_input_page,
            prediction: ComparisonPredictionBody {
                version: body.version(),
                job_id: body.job_id(),
                header_hash: body.header_hash(),
                model_set_hash: body.model_set_hash(),
                unit: body.unit(),
                input_page_hash: body.input_page_hash(),
                original_page_hash: body.original_page_hash(),
                first_sample: body.first_sample(),
                registered_samples: body.registered_samples(),
                schema_hash: body.schema_hash(),
                policy: body.policy(),
                model_publications,
                samples: body.samples(),
                source_content_hash: body.content_hash(),
            },
        },
        held,
        check,
    )
}

pub fn exclusion_response<'a>(
    view: &'a ComparisonView,
    source: &'a ComparisonExclusionPage,
    reserved: usize,
    check: &dyn Fn() -> Result<()>,
) -> Result<ComparisonExclusionResponse<'a>> {
    check()?;
    let held = preflight(
        charge(&[size(view, maximum())?, size(source, maximum())?])?,
        reserved,
        0,
    )?;
    view.validate()?;
    let index = page_index(view, source.input_page)?;
    let plan = view
        .plan
        .input_pages()
        .get(source.input_page)
        .ok_or_else(|| conflict("comparison_response_page"))?;
    let visible = view
        .units
        .iter()
        .filter(|u| matches!(u.unit.work, ComparisonWorkKind::Prediction { .. }))
        .count();
    if source.context != view.context
        || source.source_content_hash != index.content_hash
        || source.scanned_samples != plan.samples
        || source.samples.len() > plan.samples
        || source.next_input_page
            != (source.input_page + 1 < visible).then_some(source.input_page + 1)
    {
        return Err(conflict("comparison_response_exclusions").into());
    }
    let mut previous = None;
    for row in &source.samples {
        check()?;
        if row.ordinal < plan.first_sample
            || row.ordinal >= plan.first_sample + plan.samples
            || previous.is_some_and(|n| n >= row.ordinal)
            || row.triggers.is_empty()
            || row
                .triggers
                .iter()
                .any(|trigger| !source.filter.includes(trigger))
        {
            return Err(conflict("comparison_response_exclusions").into());
        }
        previous = Some(row.ordinal);
    }
    finish(
        ComparisonResponseKind::Exclusions,
        ComparisonExclusionPayload {
            context: &source.context,
            index,
            input_page: source.input_page,
            source_content_hash: &source.source_content_hash,
            scanned_samples: source.scanned_samples,
            next_input_page: source.next_input_page,
            filter: source.filter,
            samples: &source.samples,
        },
        held,
        check,
    )
}
