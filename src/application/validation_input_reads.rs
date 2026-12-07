//! Actual original protocol/comparison inputs. Reading grants no execution or publication authority.
use super::{
    comparison_body_queries::check_publication,
    comparison_link_sources::ComparisonLinkDay,
    comparison_market_sources::ComparisonMarketSourceDay,
    comparison_member_sources::ComparisonMemberDay,
    comparison_pages::ComparisonPredictionPage,
    comparison_prediction_preparation::PreparedComparisonPrediction,
    comparison_price_sources::ComparisonPriceDay,
    comparison_queries::ComparisonReadContext,
    comparison_runs::ComparisonInputPage,
    comparison_samples::size,
    comparison_statistics_restoration::ComparisonPublication,
    comparison_summary_preparation::budget,
    comparison_work_plan::ComparisonWorkKind,
    error::Result,
    validation_comparison_original::ValidationComparisonOriginal,
    validation_dependencies::ValidationDependencySource,
    validation_dependency_inventory::{
        ValidationDependencyScenario, ValidationDependencyScenarioBinding,
    },
    validation_evaluation_source::ValidationEvaluationSource,
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration::ValidationRegistration,
};
use crate::domain::{state_inputs::conflict, validation_rules::ValidationRules};
use uuid::Uuid;

pub struct ValidationInputQuery<'a> {
    pub protocol_id: Uuid,
    pub scenario_id: &'a str,
    /// Original published context, checked against the complete registered selection.
    pub comparison: &'a ComparisonReadContext,
    pub reserved_bytes: usize,
    pub previous_source_bytes: usize,
    pub previous_visits: usize,
    pub timeout_seconds: u32,
}

/// An invocation owns one original read snapshot. Ordinary application callers never receive SQL.
pub trait ValidationInputRepository: Sync {
    type Reader<'a>: ValidationInputReader + Send + Sync
    where
        Self: 'a;

    fn validation_inputs<'a>(
        &'a self,
        query: ValidationInputQuery<'_>,
        check: RegistrationSourceCheck<'a>,
    ) -> impl Future<Output = Result<Self::Reader<'a>>> + Send;
}

/// Per-page reads share the opening deadline and cumulative physical-read budget.
/// The caller reserves all other live output pages. Continuous conversion belongs to the
/// existing evaluation progress; closing a session does not certify that every page was frozen.
pub trait ValidationInputReader {
    fn inputs(&self) -> &VerifiedValidationInputs;
    fn usage(&self) -> Result<ValidationInputUsage>;
    fn check(&self) -> Result<()>;
    /// Complete association and member ancestry for one original day, in this same snapshot.
    /// This precedes evaluation publication and grants no day/unit completion authority.
    /// Reserve other live output material on every call, including prior returned pairs.
    fn attribution_day(
        &self,
        ordinal: usize,
        reserved_bytes: usize,
    ) -> impl Future<Output = Result<Box<(ComparisonLinkDay, ComparisonMemberDay)>>> + Send;
    /// Visit every original day, in order, within this same snapshot and cumulative budget.
    /// `reserved_bytes` includes the caller's other live data. The visitor receives additional
    /// reader workspace (excluding the borrowed day/originals) and returns its new reservation.
    /// A failed visit does not constitute a complete range; no day cache survives this call.
    fn market_days(
        &self,
        reserved_bytes: usize,
        visitor: &mut ValidationMarketDayVisitor<'_>,
    ) -> impl Future<Output = Result<()>> + Send;
    fn page(
        &self,
        ordinal: usize,
        reserved_bytes: usize,
    ) -> impl Future<Output = Result<VerifiedValidationInputPage>> + Send;
    fn close(self) -> impl Future<Output = Result<ValidationInputUsage>> + Send;
}

pub type ValidationMarketDayVisitor<'a> =
    dyn FnMut(&ComparisonPriceDay, &ComparisonMarketSourceDay, usize) -> Result<usize> + Send + 'a;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValidationInputUsage {
    pub source_bytes: usize,
    pub reference_visits: usize,
}

/// Complete originals, including all original dependencies, failures and seven model publications.
/// ```compile_fail
/// let _: dx::application::validation_input_reads::VerifiedValidationInputs = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct VerifiedValidationInputs {
    registration: Box<ValidationRegistration>,
    original: Box<ValidationComparisonOriginal>,
    scenario_id: String,
    source_index: usize,
    source_hash: String,
    dependency_hash: String,
    retained: usize,
}

pub(crate) fn scenario_source(
    scenarios: &[ValidationDependencyScenario],
    id: &str,
) -> Result<usize> {
    let selected = scenarios
        .iter()
        .find(|s| s.scenario_id == id)
        .ok_or_else(|| conflict("validation_input_scenario"))?;
    match selected.binding {
        ValidationDependencyScenarioBinding::Actual { source_index }
        | ValidationDependencyScenarioBinding::ReusedMain { source_index } => Ok(source_index),
        ValidationDependencyScenarioBinding::NoAlternativeSelected => {
            Err(conflict("validation_input_unselected").into())
        }
    }
}

impl VerifiedValidationInputs {
    pub fn registration(&self) -> &ValidationRegistration {
        &self.registration
    }
    pub fn original(&self) -> &ValidationComparisonOriginal {
        &self.original
    }
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
    pub fn dependency_hash(&self) -> &str {
        &self.dependency_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }

    /// Includes this owner's remaining complete bodies in the existing binding's shared budget.
    pub fn source(
        &self,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationEvaluationSource<'_>> {
        source(
            &self.registration,
            &self.original,
            &self.scenario_id,
            reserved,
            check,
        )
    }

    pub(crate) fn from_actual(
        registration: ValidationRegistration,
        original: ValidationComparisonOriginal,
        scenario_id: &str,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let source_index =
            scenario_source(registration.document().parent().scenarios(), scenario_id)?;
        let stored = registration.document().content()["sources"]
            .as_array()
            .and_then(|a| a.get(source_index))
            .ok_or_else(|| conflict("validation_input_registered_source"))?;
        let research = original.research();
        let first = research
            .prepared
            .source
            .day_sources
            .first()
            .ok_or_else(|| conflict("validation_input_original_days"))?;
        let first_manifest_id = first.input_manifest_id.to_string();
        if stored["source_index_hash"].as_str()
            != Some(research.prepared.source.content_hash.as_str())
            || stored["first_manifest_id"].as_str() != Some(first_manifest_id.as_str())
        {
            return Err(conflict("validation_input_original_source").into());
        }
        let retained = budget(
            maximum,
            &[
                registration.retained_bytes(),
                original.retained_bytes(),
                scenario_id.len(),
                8192,
            ],
        )?;
        budget(maximum, &[reserved, retained])?;
        let (source_hash, dependency_hash) = {
            let source = source(&registration, &original, scenario_id, reserved, check)?;
            let dependencies = ValidationDependencySource::bind(&source, research, 0, check)?;
            (
                source.content_hash().to_owned(),
                dependencies.content_hash().to_owned(),
            )
        };
        check()?;
        Ok(Self {
            registration: Box::new(registration),
            original: Box::new(original),
            scenario_id: scenario_id.into(),
            source_index,
            source_hash,
            dependency_hash,
            retained,
        })
    }
}

fn source<'a>(
    registration: &'a ValidationRegistration,
    original: &'a ValidationComparisonOriginal,
    scenario_id: &str,
    reserved: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationEvaluationSource<'a>> {
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let other_live = budget(
        maximum,
        &[
            reserved,
            registration.retained_bytes(),
            size(original.research(), maximum)?,
            size(original.summary(), maximum)?,
            8192,
        ],
    )?;
    ValidationEvaluationSource::bind(
        &registration.document().request().manifest,
        scenario_id,
        original.origin(),
        original.summary().summary.models(),
        &registration.document().request().rules,
        other_live,
        check,
    )
}

/// One physically checked raw page. It is not a frozen evaluation publication.
/// ```compile_fail
/// let _: dx::application::validation_input_reads::VerifiedValidationInputPage = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(page: &mut dx::application::validation_input_reads::VerifiedValidationInputPage) {
///     page.prediction().next_input_page = None;
/// }
/// ```
#[derive(Debug)]
pub struct VerifiedValidationInputPage {
    protocol_id: Uuid,
    protocol_hash: String,
    scenario_id: String,
    source_index: usize,
    source_hash: String,
    input: ComparisonInputPage,
    prediction: ComparisonPredictionPage,
    publication: ComparisonPublication,
    retained: usize,
}
impl VerifiedValidationInputPage {
    pub(crate) fn from_actual(
        inputs: &VerifiedValidationInputs,
        input: ComparisonInputPage,
        prediction: PreparedComparisonPrediction,
        publication: ComparisonPublication,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        check()?;
        let maximum = ValidationRules::baseline().maximum_frozen_bytes;
        let original = inputs.original();
        let reg = original.origin().registration();
        let view = original.origin().view();
        let ComparisonWorkKind::Prediction { input_page, .. } = prediction.unit().work else {
            return Err(conflict("validation_input_page").into());
        };
        let index = view
            .units
            .get(prediction.unit().ordinal)
            .ok_or_else(|| conflict("validation_input_page"))?;
        let expected = original
            .summary()
            .summary
            .prediction_publications()
            .get(input_page)
            .ok_or_else(|| conflict("validation_input_page"))?;
        check_publication(
            reg,
            &view.context,
            index,
            &publication,
            prediction.content_hash(),
        )?;
        if &publication != expected || input.frozen().content_hash() != prediction.input_page_hash()
        {
            return Err(conflict("validation_input_page_publication").into());
        }
        let input_bytes = size(&input, maximum)?;
        let prediction = ComparisonPredictionPage::new(
            view,
            prediction,
            budget(
                maximum,
                &[reserved, input_bytes, size(&publication, maximum)?],
            )?,
            check,
        )?;
        let retained = budget(
            maximum,
            &[
                input_bytes,
                size(&(&prediction, &publication), maximum)?,
                size(
                    &(
                        inputs.registration().job().id,
                        inputs.registration().document().parent().protocol_hash(),
                        inputs.scenario_id(),
                        inputs.source_index(),
                        inputs.source_hash(),
                    ),
                    maximum,
                )?,
                4096,
            ],
        )?;
        budget(maximum, &[reserved, retained])?;
        check()?;
        Ok(Self {
            protocol_id: inputs.registration().job().id,
            protocol_hash: inputs
                .registration()
                .document()
                .parent()
                .protocol_hash()
                .into(),
            scenario_id: inputs.scenario_id().into(),
            source_index: inputs.source_index(),
            source_hash: inputs.source_hash().into(),
            input,
            prediction,
            publication,
            retained,
        })
    }

    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn protocol_hash(&self) -> &str {
        &self.protocol_hash
    }
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
    pub fn input(&self) -> &ComparisonInputPage {
        &self.input
    }
    pub fn prediction(&self) -> &ComparisonPredictionPage {
        &self.prediction
    }
    pub fn publication(&self) -> &ComparisonPublication {
        &self.publication
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actual_and_threshold_select_original_source_without_filling_selection_gaps() {
        use ValidationDependencyScenarioBinding::*;
        let scenarios: Vec<_> = [
            ("main", Actual { source_index: 0 }),
            ("window", Actual { source_index: 1 }),
            ("threshold", ReusedMain { source_index: 0 }),
            ("unselected", NoAlternativeSelected),
        ]
        .into_iter()
        .map(|(id, binding)| ValidationDependencyScenario {
            scenario_id: id.into(),
            fold_id: "fold".into(),
            binding,
        })
        .collect();
        for (id, expected) in [("main", 0), ("window", 1), ("threshold", 0)] {
            assert_eq!(scenario_source(&scenarios, id).unwrap(), expected);
        }
        for id in ["unselected", "missing"] {
            assert_eq!(
                scenario_source(&scenarios, id).unwrap_err().code(),
                "context_conflict"
            );
        }
    }
}
