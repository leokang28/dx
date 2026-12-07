//! A declared threshold over actual original pages. Complete statistics are a separate scan.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    validation_evaluation_pages::ValidationEvaluationPage,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_manifest::{ValidationManifest, ValidationScenarioKind},
    validation_row::{ValidationEvaluationComponent, ValidationEvaluationRow},
};
use crate::domain::{
    comparison_trigger::{ComparisonTriggerPolicy, ComparisonTriggerState},
    policy::content_hash,
    state_inputs::conflict,
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
    validation_threshold::ValidationThresholdRule,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-threshold-page-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_threshold_visits"))?;
    Ok(())
}

/// Only the complete same-protocol original main source can bind a declared threshold.
/// ```compile_fail
/// let _: dx::application::validation_threshold::ValidationThresholdSource<'_, '_> = serde_json::from_str("{}").unwrap();
/// ```
pub struct ValidationThresholdSource<'s, 'a> {
    main: &'s ValidationEvaluationSource<'a>,
    scenario_id: String,
    rule: ValidationThresholdRule,
    content_hash: String,
    retained: usize,
    visits: usize,
}
impl<'s, 'a> ValidationThresholdSource<'s, 'a> {
    pub fn bind(
        manifest: &ValidationManifest,
        scenario_id: &str,
        main: &'s ValidationEvaluationSource<'a>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        let maximum = main.rules.maximum_frozen_bytes;
        let manifest_bytes = size(manifest, maximum)?;
        let held = space(&[
            main.reserved,
            main.retained,
            reserved,
            manifest_bytes,
            manifest_bytes,
            manifest_bytes,
            SCRATCH,
        ])?;
        let manifest = manifest.normalized()?;
        main.verify_dependency_manifest(&manifest, check)?;
        let scenario = manifest
            .scenarios
            .iter()
            .find(|s| s.scenario_id == scenario_id)
            .ok_or_else(|| conflict("validation_threshold_scenario"))?;
        let ValidationScenarioKind::Threshold {
            main_scenario_id,
            score_threshold,
        } = &scenario.evaluation
        else {
            return Err(conflict("validation_threshold_scenario_kind").into());
        };
        if main_scenario_id != main.scenario_id() || main.scenario_id() != main.source_scenario_id()
        {
            return Err(conflict("validation_threshold_main_source").into());
        }
        let original = ComparisonTriggerPolicy::new(
            &main.view().original.configuration.target,
            &main.view().configuration.score_threshold,
            main.view().configuration.outcome_event.as_ref(),
            &main.view().configuration.rules,
        )?;
        let rule = ValidationThresholdRule::new(
            &original,
            score_threshold,
            &main.view().configuration.rules,
        )?;
        let encoded = size(&(scenario_id, &rule), maximum)?;
        space(&[held, encoded, encoded, SCRATCH])?;
        let content_hash = content_hash(&(
            VERSION,
            main.content_hash(),
            scenario_id,
            rule.content_hash(),
        ))?;
        let mut visits = previous_visits;
        tick(&mut visits, check)?;
        check()?;
        Ok(Self {
            main,
            scenario_id: scenario_id.into(),
            rule,
            content_hash,
            retained: space(&[encoded, encoded, SCRATCH])?,
            visits,
        })
    }
    pub fn main(&self) -> &ValidationEvaluationSource<'a> {
        self.main
    }
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }
    pub fn rule(&self) -> &ValidationThresholdRule {
        &self.rule
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    /// Compact derived metadata only; caller also retains the actual main source and original page.
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }

    pub fn project<'p>(
        &self,
        page: &'p ValidationEvaluationPage,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationThresholdPage<'p>> {
        check()?;
        if page.source_hash() != self.main.content_hash() || previous_visits < self.visits {
            return Err(conflict("validation_threshold_original_page").into());
        }
        let held = space(&[
            self.main.reserved,
            self.main.retained,
            self.retained,
            reserved,
            size(page, self.main.rules.maximum_frozen_bytes)?,
            SCRATCH,
        ])?;
        let (rows, visits) = project_rows(page.rows(), &self.rule, previous_visits, held, check)?;
        let mut out = ValidationThresholdPage {
            version: VERSION,
            source_hash: self.content_hash.clone(),
            original_source_hash: self.main.content_hash().into(),
            original_page_hash: page.content_hash().into(),
            original_page_ordinal: page.ordinal(),
            rule_hash: self.rule.content_hash().into(),
            rows,
            content_hash: String::new(),
            starting_visits: previous_visits,
            visits,
            retained: 0,
        };
        let encoded = size(&out, self.main.rules.maximum_frozen_bytes)?;
        space(&[held, encoded, encoded, SCRATCH])?;
        // Hash only immutable original roots and the eight decisions, not a second full JSON tree.
        let decisions: Vec<_> = out
            .rows
            .iter()
            .map(|r| (r.original.content_hash(), &r.states))
            .collect();
        out.content_hash = content_hash(&(
            VERSION,
            &out.source_hash,
            &out.original_page_hash,
            out.original_page_ordinal,
            &out.rule_hash,
            decisions,
        ))?;
        out.retained = space(&[encoded, encoded, SCRATCH])?;
        tick(&mut out.visits, check)?;
        check()?;
        Ok(out)
    }
}

#[derive(Debug, Serialize)]
pub struct ValidationThresholdRow<'a> {
    original: &'a ValidationEvaluationRow,
    states: [ComparisonTriggerState; 8],
}
impl<'a> ValidationThresholdRow<'a> {
    pub fn original(&self) -> &'a ValidationEvaluationRow {
        self.original
    }
    pub fn component(&self, component: ValidationComponent) -> ValidationThresholdComponent<'a> {
        let i = ValidationComponent::ALL
            .iter()
            .position(|c| *c == component)
            .expect("fixed eight components");
        ValidationThresholdComponent {
            original: self.original.component(component),
            state: self.states[i],
        }
    }
}
pub struct ValidationThresholdComponent<'a> {
    original: ValidationEvaluationComponent<'a>,
    state: ComparisonTriggerState,
}
impl<'a> ValidationThresholdComponent<'a> {
    pub fn original(&self) -> &ValidationEvaluationComponent<'a> {
        &self.original
    }
    pub fn state(&self) -> ComparisonTriggerState {
        self.state
    }
}

/// Original full row bodies are borrowed unchanged. This proves one page, not a complete scan.
/// ```compile_fail
/// let _: dx::application::validation_threshold::ValidationThresholdPage<'_> = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(page: &mut dx::application::validation_threshold::ValidationThresholdPage<'_>) {
///     page.rows().clear();
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationThresholdPage<'a> {
    version: &'static str,
    source_hash: String,
    original_source_hash: String,
    original_page_hash: String,
    original_page_ordinal: usize,
    rule_hash: String,
    rows: Vec<ValidationThresholdRow<'a>>,
    content_hash: String,
    #[serde(skip)]
    starting_visits: usize,
    #[serde(skip)]
    visits: usize,
    #[serde(skip)]
    retained: usize,
}
impl<'a> ValidationThresholdPage<'a> {
    pub fn rows(&self) -> &[ValidationThresholdRow<'a>] {
        &self.rows
    }
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
    pub fn original_source_hash(&self) -> &str {
        &self.original_source_hash
    }
    pub fn original_page_hash(&self) -> &str {
        &self.original_page_hash
    }
    pub fn ordinal(&self) -> usize {
        self.original_page_ordinal
    }
    pub fn rule_hash(&self) -> &str {
        &self.rule_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn starting_reference_visits(&self) -> usize {
        self.starting_visits
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}

fn project_rows<'a>(
    rows: &'a [ValidationEvaluationRow],
    rule: &ValidationThresholdRule,
    previous_visits: usize,
    reserved: usize,
    check: Check<'_>,
) -> Result<(Vec<ValidationThresholdRow<'a>>, usize)> {
    check()?;
    if rows.is_empty() || rows.len() > ValidationRules::baseline().batch_size {
        return Err(conflict("validation_threshold_page_rows").into());
    }
    space(&[reserved, rows.len() * 128, SCRATCH])?;
    let mut visits = previous_visits;
    let mut output = Vec::with_capacity(rows.len());
    let mut previous = None;
    for original in rows {
        tick(&mut visits, check)?;
        if original.policy() != rule.original_policy()
            || previous.is_some_and(|i| original.original().ordinal != i + 1)
        {
            return Err(conflict("validation_threshold_original_order_policy").into());
        }
        let mut states = [ComparisonTriggerState::Unknown; 8];
        let mut index = 0;
        for model in original.model_rows() {
            tick(&mut visits, check)?;
            for state in rule.evaluate(model)? {
                *states
                    .get_mut(index)
                    .ok_or_else(|| conflict("validation_threshold_original_components"))? = state;
                index += 1;
            }
        }
        if index != states.len() {
            return Err(conflict("validation_threshold_original_components").into());
        }
        previous = Some(original.original().ordinal);
        output.push(ValidationThresholdRow { original, states });
    }
    check()?;
    Ok((output, visits))
}

#[cfg(test)]
#[path = "validation_threshold_tests.rs"]
pub(crate) mod tests;
