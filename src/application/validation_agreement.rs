//! Complete per-page component diagnostics, with original scopes and both missing sides.
use super::{
    comparison_samples::{ComparisonSampleBinding, size},
    comparison_summary_preparation::budget,
    error::Result,
    validation_cohorts::{
        ValidationEvaluationPurpose, ValidationEvaluationScope, ValidationPairBatch,
        ValidationPairObservation, ValidationPairPredictionGap, summarize_validation_pair_batch,
    },
    validation_evaluation_pages::ValidationEvaluationPage,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_row::{ValidationEvaluationComponent, ValidationEvaluationRow},
};
use crate::domain::{
    comparison_cohorts::ComparisonModelCohort, comparison_trigger::ComparisonTriggerComponent,
    policy::content_hash, research_request::ResearchTrack, state_inputs::conflict,
    validation_agreement::ValidationAgreement, validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::collections::BTreeMap;

const VERSION: &str = "m4-validation-component-agreement-v1";
type Pair = (ValidationComponent, ValidationComponent);
type Counts = BTreeMap<ValidationEvaluationPurpose, BTreeMap<ValidationAgreement, usize>>;

#[derive(Debug, Serialize)]
pub struct ValidationAgreementSide {
    pub component: ValidationComponent,
    pub original_model_row_hash: String,
    pub cohort: ComparisonModelCohort,
    pub decision: ComparisonTriggerComponent,
}
impl ValidationAgreementSide {
    fn from_original(value: &ValidationEvaluationComponent<'_>) -> Self {
        Self {
            component: value.component(),
            original_model_row_hash: value.model().content_hash().into(),
            cohort: value.model().cohort().clone(),
            decision: value.score().clone(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ValidationAgreementRow<'a> {
    original: &'a ComparisonSampleBinding,
    original_row_hash: &'a str,
    purpose: ValidationEvaluationPurpose,
    scope: ValidationEvaluationScope,
    candidate: ValidationAgreementSide,
    baseline: ValidationAgreementSide,
    prediction_gap: ValidationPairPredictionGap,
    agreement: ValidationAgreement,
    common_response_eligible: bool,
    common_event_eligible: bool,
}
impl<'a> ValidationAgreementRow<'a> {
    fn from_original(row: &'a ValidationEvaluationRow, pair: Pair) -> Result<Self> {
        let pair = ValidationPairObservation::new(row, pair.0, pair.1)?;
        Ok(Self {
            original: row.original(),
            original_row_hash: row.content_hash(),
            purpose: pair.purpose(),
            scope: pair.scope(),
            agreement: ValidationAgreement::from_decisions(
                pair.candidate().component().score().state,
                pair.baseline().component().score().state,
            ),
            candidate: ValidationAgreementSide::from_original(pair.candidate().component()),
            baseline: ValidationAgreementSide::from_original(pair.baseline().component()),
            prediction_gap: pair.prediction_gap(),
            common_response_eligible: pair.common_response_eligible(),
            common_event_eligible: pair.common_event_eligible(),
        })
    }
    pub fn original(&self) -> &ComparisonSampleBinding {
        self.original
    }
    pub fn purpose(&self) -> ValidationEvaluationPurpose {
        self.purpose
    }
    pub fn scope(&self) -> ValidationEvaluationScope {
        self.scope
    }
    pub fn candidate(&self) -> &ValidationAgreementSide {
        &self.candidate
    }
    pub fn baseline(&self) -> &ValidationAgreementSide {
        &self.baseline
    }
    pub fn prediction_gap(&self) -> ValidationPairPredictionGap {
        self.prediction_gap
    }
    pub fn agreement(&self) -> ValidationAgreement {
        self.agreement
    }
    pub fn common_response_eligible(&self) -> bool {
        self.common_response_eligible
    }
    pub fn common_event_eligible(&self) -> bool {
        self.common_event_eligible
    }
}

#[derive(Debug, Serialize)]
struct AgreementBatch<'a> {
    version: &'static str,
    cohorts: ValidationPairBatch,
    purposes: Counts,
    rows: Vec<ValidationAgreementRow<'a>>,
    content_hash: String,
}

fn build_batch<'a>(
    rows: &'a [ValidationEvaluationRow],
    track: ResearchTrack,
    pair: Pair,
    rules: &ValidationRules,
    reserved: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<AgreementBatch<'a>> {
    // Reuse original seven-model/policy/order checks and every side's original denominator.
    let cohorts = summarize_validation_pair_batch(rows, track, pair, rules, reserved, check)?;
    let maximum = rules.maximum_frozen_bytes;
    let input_bytes = size(&rows, maximum)?;
    let held = budget(
        maximum,
        &[reserved, input_bytes, size(&cohorts, maximum)?, 65536],
    )?;
    let mut result = AgreementBatch {
        version: VERSION,
        cohorts,
        purposes: ValidationEvaluationPurpose::ALL
            .into_iter()
            .map(|p| {
                (
                    p,
                    ValidationAgreement::ALL
                        .into_iter()
                        .map(|a| (a, 0))
                        .collect(),
                )
            })
            .collect(),
        rows: Vec::with_capacity(rows.len()),
        content_hash: String::new(),
    };
    let mut output_bytes = 2;
    for row in rows {
        check()?;
        // Small side projections are cloned only after charging their full original row workspace.
        let temporary = size(row, maximum)?;
        budget(maximum, &[held, output_bytes, temporary, temporary])?;
        let diagnostic = ValidationAgreementRow::from_original(row, pair)?;
        output_bytes = budget(maximum, &[output_bytes, size(&diagnostic, maximum)?, 1])?;
        budget(maximum, &[held, output_bytes, output_bytes])?;
        *result
            .purposes
            .get_mut(&diagnostic.purpose)
            .expect("all purposes")
            .get_mut(&diagnostic.agreement)
            .expect("all decisions") += 1;
        result.rows.push(diagnostic);
    }
    for (purpose, counts) in &result.purposes {
        if counts.values().sum::<usize>() != result.cohorts.purposes()[purpose].candidate.registered
        {
            return Err(conflict("validation_agreement_denominator").into());
        }
    }
    let output_bytes = size(&result, maximum)?;
    budget(
        maximum,
        &[reserved, input_bytes, output_bytes, output_bytes, 65536],
    )?;
    result.content_hash = content_hash(&(VERSION, &result))?;
    check()?;
    Ok(result)
}

/// Only an actual complete original page grants source authority. This is not a full-source scan.
/// ```compile_fail
/// let _: dx::application::validation_agreement::ValidationAgreementPage<'_> = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationAgreementPage<'a> {
    version: &'static str,
    source_hash: &'a str,
    original_page_hash: &'a str,
    original_page_ordinal: usize,
    diagnostics: AgreementBatch<'a>,
    content_hash: String,
}
impl<'a> ValidationAgreementPage<'a> {
    pub fn bind(
        source: &'a ValidationEvaluationSource<'_>,
        page: &'a ValidationEvaluationPage,
        pair: Pair,
        reserved: usize,
        check: &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<Self> {
        check()?;
        if page.source_hash() != source.content_hash() {
            return Err(conflict("validation_agreement_page_source").into());
        }
        let maximum = source.rules.maximum_frozen_bytes;
        // build_batch charges the original rows; charge only the remaining page envelope here.
        let overhead = size(page, maximum)?
            .checked_sub(size(&page.rows(), maximum)?)
            .ok_or_else(|| conflict("validation_agreement_page_encoding"))?;
        let held = budget(
            maximum,
            &[source.reserved, source.retained, reserved, overhead, 4096],
        )?;
        let diagnostics = build_batch(
            page.rows(),
            source.view().original.configuration.track,
            pair,
            &source.rules,
            held,
            check,
        )?;
        let content_hash = content_hash(&(
            VERSION,
            source.content_hash(),
            page.content_hash(),
            page.ordinal(),
            &diagnostics.content_hash,
        ))?;
        check()?;
        Ok(Self {
            version: VERSION,
            source_hash: source.content_hash(),
            original_page_hash: page.content_hash(),
            original_page_ordinal: page.ordinal(),
            diagnostics,
            content_hash,
        })
    }
    pub fn rows(&self) -> &[ValidationAgreementRow<'a>] {
        &self.diagnostics.rows
    }
    pub fn cohorts(&self) -> &ValidationPairBatch {
        &self.diagnostics.cohorts
    }
    pub fn purposes(&self) -> &Counts {
        &self.diagnostics.purposes
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
}

#[cfg(test)]
#[path = "validation_agreement_tests.rs"]
mod tests;
