//! Complete original bodies for a retrospective source, without protocol or registration authority.
use super::{
    comparison_body_queries::ComparisonSummaryView,
    comparison_queries::{ComparisonReadContext, ComparisonReadOrigin},
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    research_queries::ResearchView,
    research_runs::ResearchRegistration,
    validation_registered_sources::RegistrationSourceCheck,
};
use crate::domain::{state_inputs::conflict, validation_rules::ValidationRules};

pub struct ValidationComparisonOriginalQuery<'a> {
    pub context: &'a ComparisonReadContext,
    /// Other still-live caller data, excluding the borrowed context.
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
    /// The actual parent unit's remaining limit, never a fresh deadline per nested reader.
    pub timeout_seconds: u32,
}
pub trait ValidationComparisonOriginalRepository {
    fn validation_comparison_original(
        &self,
        query: ValidationComparisonOriginalQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> impl Future<Output = Result<ValidationComparisonOriginal>> + Send;
}

/// Complete physical restoration; it does not prove protocol preregistration or statistical quality.
/// ```compile_fail
/// let _: dx::application::validation_comparison_original::ValidationComparisonOriginal = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(v: &mut dx::application::validation_comparison_original::ValidationComparisonOriginal) {
///     v.research().prepared.source.capabilities.matrix.research_eligible = true;
/// }
/// ```
#[derive(Debug)]
pub struct ValidationComparisonOriginal {
    // The complete bodies remain owned. Keep the async/select result small so
    // repeated return-value temporaries do not consume the caller's thread stack.
    origin: Box<ComparisonReadOrigin>,
    research: Box<ResearchRegistration>,
    summary: Box<ComparisonSummaryView>,
    source_bytes_used: usize,
    reference_visits: usize,
    retained: usize,
}
impl ValidationComparisonOriginal {
    pub fn origin(&self) -> &ComparisonReadOrigin {
        &self.origin
    }
    pub fn research(&self) -> &ResearchRegistration {
        &self.research
    }
    pub fn summary(&self) -> &ComparisonSummaryView {
        &self.summary
    }
    pub fn source_bytes_used(&self) -> usize {
        self.source_bytes_used
    }
    pub fn reference_visits(&self) -> usize {
        self.reference_visits
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub(crate) fn from_actual(
        origin: ComparisonReadOrigin,
        research: ResearchRegistration,
        summary: ComparisonSummaryView,
        counters: (usize, usize),
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let retained = budget(
            maximum,
            &[
                size(&(origin.registration(), origin.view()), maximum)?,
                size(&research, maximum)?,
                summary.summary.retained_bytes(maximum)?,
                size(&(&summary.context, &summary.index), maximum)?,
                8192,
            ],
        )?;
        // The reconstructed view copies its bounded metadata while all original bodies remain live.
        budget(
            maximum,
            &[
                reserved,
                retained,
                4 * size(&origin.view().original, maximum)?,
            ],
        )?;
        let view = origin.view();
        let original = ResearchView::from_registration(
            &research,
            view.original.context.read_as_of,
            view.original.batches.clone(),
            view.original.result.clone(),
        )?;
        if view.partial
            || view.original.partial
            || original != view.original
            || summary.context != view.context
            || view.units.last() != Some(&summary.index)
            || view.published_prediction_samples != research.prepared.preparation.samples.len()
        {
            return Err(conflict("validation_complete_original").into());
        }
        summary
            .summary
            .models()
            .validate_registration(origin.registration())?;
        check()?;
        Ok(Self {
            origin: Box::new(origin),
            research: Box::new(research),
            summary: Box::new(summary),
            source_bytes_used: counters.0,
            reference_visits: counters.1,
            retained,
        })
    }
}
