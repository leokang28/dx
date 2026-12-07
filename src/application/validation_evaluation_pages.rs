//! Stream every original row in order. Failure never advances the paired scan.
use super::{
    comparison_pages::{
        ComparisonExclusionFilter, ComparisonPageContinuation, ComparisonPageProgress,
        ComparisonPredictionPage,
    },
    comparison_runs::ComparisonInputPage,
    comparison_samples::size,
    comparison_statistics_restoration::ComparisonPublication,
    comparison_summary_preparation::budget,
    error::Result,
    research_pages::{ResearchPageContinuation, ResearchPageProgress},
    research_samples::ResearchSampleCounts,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_row::{ValidationEvaluationRow, ValidationRowInput},
};
use crate::domain::{policy::content_hash, state_inputs::conflict};
use serde::Serialize;

pub const VALIDATION_PAGE_VERSION: &str = "m4-validation-evaluation-page-v1";

/// Immutable complete page, including the actual opaque prediction-publication proof.
/// ```compile_fail
/// let _: dx::application::validation_evaluation_pages::ValidationEvaluationPage = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationEvaluationPage {
    version: String,
    source_hash: String,
    ordinal: usize,
    input_page_hash: String,
    prediction_hash: String,
    prediction_publication: ComparisonPublication,
    rows: Vec<ValidationEvaluationRow>,
    content_hash: String,
}
impl ValidationEvaluationPage {
    pub fn rows(&self) -> &[ValidationEvaluationRow] {
        &self.rows
    }
    pub fn ordinal(&self) -> usize {
        self.ordinal
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
    pub fn publication(&self) -> &ComparisonPublication {
        &self.prediction_publication
    }
}

/// Only a finished, unfiltered scan can construct this complete denominator.
/// ```compile_fail
/// let _: dx::application::validation_evaluation_pages::ValidationEvaluationScan = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Clone, Debug, Serialize)]
pub struct ValidationEvaluationScan {
    source_hash: String,
    pages: usize,
    original_counts: ResearchSampleCounts,
    model_rows: usize,
    components: usize,
    page_chain_hash: String,
}
impl ValidationEvaluationScan {
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
    pub fn original_counts(&self) -> &ResearchSampleCounts {
        &self.original_counts
    }
    pub fn pages(&self) -> usize {
        self.pages
    }
    pub fn model_rows(&self) -> usize {
        self.model_rows
    }
    pub fn components(&self) -> usize {
        self.components
    }
    pub fn page_chain_hash(&self) -> &str {
        &self.page_chain_hash
    }
}

pub(super) fn initial_evaluation_chain(source: &str) -> Result<String> {
    Ok(content_hash(&(VALIDATION_PAGE_VERSION, source))?)
}

pub(super) fn extend_evaluation_chain(previous: &str, page: &str) -> Result<String> {
    Ok(content_hash(&(VALIDATION_PAGE_VERSION, previous, page))?)
}

pub struct ValidationEvaluationProgress<'s, 'a> {
    source: &'s ValidationEvaluationSource<'a>,
    original: ResearchPageProgress<'s>,
    predictions: ComparisonPageProgress<'s>,
    page_chain_hash: String,
}

/// Owned original counters and page chain; no published-input or durable-unit authority.
/// ```compile_fail
/// let _: dx::application::validation_evaluation_pages::ValidationEvaluationContinuation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Serialize)]
pub struct ValidationEvaluationContinuation {
    version: &'static str,
    source_hash: String,
    original: ResearchPageContinuation,
    predictions: ComparisonPageContinuation,
    page_chain_hash: String,
}
impl ValidationEvaluationContinuation {
    pub fn accepted_pages(&self) -> usize {
        self.predictions.accepted_pages()
    }
    pub fn retained_bytes(&self) -> Result<usize> {
        let maximum =
            crate::domain::validation_rules::ValidationRules::baseline().maximum_frozen_bytes;
        let bytes = size(self, maximum)?;
        budget(maximum, &[bytes, bytes, bytes, 8192])
    }
    pub fn resume<'s, 'a>(
        self,
        source: &'s ValidationEvaluationSource<'a>,
        extra_reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<ValidationEvaluationProgress<'s, 'a>> {
        check()?;
        if self.source_hash != source.content_hash() {
            return Err(conflict("validation_evaluation_continuation_source").into());
        }
        let maximum = source.rules.maximum_frozen_bytes;
        let reserved = budget(maximum, &[source.reserved, source.retained, 4096])?;
        let extra = budget(maximum, &[extra_reserved, self.retained_bytes()?])?;
        budget(maximum, &[reserved, extra])?;
        let original = self.original.resume(&source.view().original)?;
        let predictions = self.predictions.resume(source.view(), reserved, extra)?;
        check()?;
        Ok(ValidationEvaluationProgress {
            source,
            original,
            predictions,
            page_chain_hash: self.page_chain_hash,
        })
    }
}
impl<'s, 'a> ValidationEvaluationProgress<'s, 'a> {
    /// Preserve the original counters and last IDs; never replay previously accepted pages.
    pub fn into_continuation(
        self,
        extra_reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<ValidationEvaluationContinuation> {
        check()?;
        let maximum = self.source.rules.maximum_frozen_bytes;
        let metadata = budget(
            maximum,
            &[
                self.original.continuation_bytes(maximum)?,
                self.predictions.continuation_bytes(maximum)?,
                8192,
            ],
        )?;
        budget(
            maximum,
            &[
                self.source.reserved,
                self.source.retained,
                extra_reserved,
                metadata,
                metadata,
                metadata,
            ],
        )?;
        check()?;
        Ok(ValidationEvaluationContinuation {
            version: "m4-validation-evaluation-continuation-v1",
            source_hash: self.source.content_hash().into(),
            original: self.original.into_continuation(),
            predictions: self.predictions.into_continuation(),
            page_chain_hash: self.page_chain_hash,
        })
    }
    pub fn new(source: &'s ValidationEvaluationSource<'a>) -> Result<Self> {
        let reserved = budget(
            source.rules.maximum_frozen_bytes,
            &[source.reserved, source.retained, 4096],
        )?;
        Ok(Self {
            source,
            original: ResearchPageProgress::new(&source.view().original)?,
            predictions: ComparisonPageProgress::new(
                source.view(),
                ComparisonExclusionFilter::default(),
                reserved,
            )?,
            page_chain_hash: initial_evaluation_chain(source.content_hash())?,
        })
    }
    pub fn accepted_pages(&self) -> usize {
        self.predictions.counts().pages
    }

    pub fn accept(
        &mut self,
        input: &ComparisonInputPage,
        prediction: &ComparisonPredictionPage,
        publication: &ComparisonPublication,
        extra_reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<ValidationEvaluationPage> {
        self.accept_with(
            input,
            prediction,
            publication,
            extra_reserved,
            check,
            |page, _| Ok(page),
        )
    }

    // A consumer may verify dependencies and bind an immutable envelope before the
    // paired counters commit. Failure must leave exactly the original accepted prefix.
    pub(super) fn accept_with<T>(
        &mut self,
        input: &ComparisonInputPage,
        prediction: &ComparisonPredictionPage,
        publication: &ComparisonPublication,
        extra_reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
        finalize: impl FnOnce(ValidationEvaluationPage, usize) -> Result<T>,
    ) -> Result<T> {
        check()?;
        let source = self.source;
        let maximum = source.rules.maximum_frozen_bytes;
        let input_bytes = size(input, maximum)?;
        let prediction_bytes = size(&(prediction, publication), maximum)?;
        let scan_bytes = self.original.retained_bytes(maximum)?;
        let held = budget(
            maximum,
            &[
                source.reserved,
                source.retained,
                extra_reserved,
                input_bytes,
                prediction_bytes,
                scan_bytes,
                scan_bytes,
                8192,
            ],
        )?;
        publication.validate_binding(
            source.origin.registration(),
            prediction.prediction.unit().ordinal,
            prediction.prediction.content_hash(),
        )?;
        let index = source
            .view()
            .units
            .get(prediction.prediction.unit().ordinal)
            .ok_or_else(|| conflict("validation_prediction_publication"))?;
        if publication
            .committed_at
            .max(publication.receipt_committed_at)
            != index.available_at
        {
            return Err(conflict("validation_prediction_publication").into());
        }
        // Charge the other live values before the original page verifier creates temporaries.
        let page = source.header.validate_page_reserved(
            input.frozen(),
            input.original(),
            budget(
                maximum,
                &[
                    source.reserved,
                    source.retained,
                    extra_reserved,
                    prediction_bytes,
                    scan_bytes,
                    scan_bytes,
                    8192,
                ],
            )?,
            check,
        )?;
        if page.ordinal() != self.accepted_pages()
            || prediction.input_page != page.ordinal()
            || prediction.prediction.input_page_hash() != page.content_hash()
            || prediction.prediction.model_set_hash() != source.models.content_hash()
            || prediction.prediction.samples().len() != page.features().len()
        {
            return Err(conflict("validation_evaluation_page_binding").into());
        }
        // Counters are tiny copies; original rows and restored models are not cloned here.
        let mut original = self.original.clone();
        original.accept(input.original())?;
        let mut predictions = self.predictions.clone();
        predictions.accept_reserved(
            prediction,
            budget(
                maximum,
                &[extra_reserved, input_bytes, scan_bytes, scan_bytes, 4096],
            )?,
            check,
        )?;
        let mut rows = Vec::with_capacity(page.features().len());
        let mut row_bytes = 2usize;
        for ((feature, cohort), prediction_row) in page
            .features()
            .iter()
            .zip(page.cohorts())
            .zip(prediction.prediction.samples())
        {
            let row = ValidationEvaluationRow::bind(
                ValidationRowInput {
                    original: &feature.original,
                    cohort,
                    prediction: prediction_row,
                },
                prediction.prediction.policy(),
                source.view().original.configuration.track,
                &source.rules,
                budget(maximum, &[held, row_bytes, 4096])?,
                check,
            )?;
            row_bytes = budget(maximum, &[row_bytes, size(&row, maximum)?, 1])?;
            budget(maximum, &[held, row_bytes, row_bytes, 4096])?;
            rows.push(row);
        }
        let hash = content_hash(&(
            VALIDATION_PAGE_VERSION,
            source.content_hash(),
            page.ordinal(),
            page.content_hash(),
            prediction.prediction.content_hash(),
            publication,
            &rows,
        ))?;
        let chain = extend_evaluation_chain(&self.page_chain_hash, &hash)?;
        let result = ValidationEvaluationPage {
            version: VALIDATION_PAGE_VERSION.into(),
            source_hash: source.content_hash().into(),
            ordinal: page.ordinal(),
            input_page_hash: page.content_hash().into(),
            prediction_hash: prediction.prediction.content_hash().into(),
            prediction_publication: publication.clone(),
            rows,
            content_hash: hash,
        };
        let result = finalize(result, held)?;
        check()?;
        self.original = original;
        self.predictions = predictions;
        self.page_chain_hash = chain;
        Ok(result)
    }

    pub fn finish(
        self,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<ValidationEvaluationScan> {
        check()?;
        let original_counts = self.original.finish()?;
        let predictions = self.predictions.finish()?;
        if !predictions.complete_prediction_population
            || predictions.partial_comparison
            || original_counts != self.source.view().original.counts
        {
            return Err(conflict("validation_evaluation_incomplete").into());
        }
        check()?;
        Ok(ValidationEvaluationScan {
            source_hash: self.source.content_hash().into(),
            pages: predictions.counts.pages,
            original_counts,
            model_rows: predictions.counts.model_rows,
            components: predictions.counts.components,
            page_chain_hash: self.page_chain_hash,
        })
    }
}
