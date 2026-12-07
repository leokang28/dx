//! Bind a Calibration-only numeric fit to complete original, physically published evaluation pages.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    validation_cohorts::{
        ValidationComponentObservation, ValidationEvaluationPurpose, ValidationSideCounts,
        model_set_hash,
    },
    validation_evaluation_pages::{
        ValidationEvaluationPage, ValidationEvaluationScan, extend_evaluation_chain,
        initial_evaluation_chain,
    },
    validation_evaluation_source::ValidationEvaluationSource,
    validation_row::ValidationEvaluationRow,
};
use crate::domain::{
    comparison_trigger::{ComparisonOutcomeEventState, ComparisonTriggerPolicy},
    policy::content_hash,
    research_request::ResearchTrack,
    state_inputs::conflict,
    validation_pav::{
        ValidationPavFit, ValidationPavObservation, fit_validation_pav,
        restoration::verify_validation_pav_observations,
    },
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::collections::BTreeMap;

const VERSION: &str = "m4-validation-calibration-population-v1";
const SCRATCH: usize = 128 * 1024;
type Purpose = ValidationEvaluationPurpose;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct ValidationCalibrationGroupCounts {
    pub samples: usize,
    pub positive: usize,
}

/// Actual Calibration provenance, not support qualification or probability publication.
/// ```compile_fail
/// let _: dx::application::validation_calibration::ValidationCalibrationPopulation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationCalibrationPopulation {
    version: &'static str,
    scan: ValidationEvaluationScan,
    original_models_hash: String,
    track: ResearchTrack,
    component: ValidationComponent,
    purposes: BTreeMap<Purpose, ValidationSideCounts>,
    fitting: CalibrationFit,
    content_hash: String,
}
impl ValidationCalibrationPopulation {
    pub fn scan(&self) -> &ValidationEvaluationScan {
        &self.scan
    }
    pub fn original_models_hash(&self) -> &str {
        &self.original_models_hash
    }
    pub fn track(&self) -> ResearchTrack {
        self.track
    }
    pub fn component(&self) -> ValidationComponent {
        self.component
    }
    pub fn purposes(&self) -> &BTreeMap<Purpose, ValidationSideCounts> {
        &self.purposes
    }
    pub fn fit(&self) -> &ValidationPavFit {
        &self.fitting.numeric
    }
    pub fn combined_groups(&self) -> &BTreeMap<String, ValidationCalibrationGroupCounts> {
        &self.fitting.combined_groups
    }
    pub fn calibration_input_hash(&self) -> &str {
        &self.fitting.input_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.fitting.retained_bytes()
    }
}

pub struct ValidationCalibrationCollector<'s, 'a> {
    source: &'s ValidationEvaluationSource<'a>,
    state: CalibrationState,
}
impl<'s, 'a> ValidationCalibrationCollector<'s, 'a> {
    pub fn new(
        source: &'s ValidationEvaluationSource<'a>,
        component: ValidationComponent,
    ) -> Result<Self> {
        let view = source.view();
        let policy = ComparisonTriggerPolicy::new(
            &view.original.configuration.target,
            &view.configuration.score_threshold,
            view.configuration.outcome_event.as_ref(),
            &view.configuration.rules,
        )?;
        let state = CalibrationState::new(
            source.content_hash(),
            policy,
            view.original.configuration.track,
            component,
            view.original.counts.registered,
            &source.rules,
        )?;
        budget(
            source.rules.maximum_frozen_bytes,
            &[source.reserved, source.retained, state.retained],
        )?;
        Ok(Self { source, state })
    }
    /// Reserve alongside the source and current input page, including other active collectors.
    pub fn retained_bytes(&self) -> usize {
        self.state.retained
    }
    pub fn accepted_pages(&self) -> usize {
        self.state.chunks.len()
    }
    fn reserved(&self, extra: usize) -> Result<usize> {
        budget(
            self.source.rules.maximum_frozen_bytes,
            &[self.source.reserved, self.source.retained, extra],
        )
    }
    pub fn accept(
        &mut self,
        page: &ValidationEvaluationPage,
        extra_reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        check()?;
        if page.source_hash() != self.source.content_hash()
            || page.ordinal() != self.accepted_pages()
        {
            return Err(conflict("validation_calibration_source_page").into());
        }
        let reserved = budget(
            self.source.rules.maximum_frozen_bytes,
            &[
                self.reserved(extra_reserved)?,
                size(page, self.source.rules.maximum_frozen_bytes)?,
            ],
        )?;
        self.state
            .accept(page.rows(), page.content_hash(), reserved, check)
    }
    pub fn finish(
        &self,
        scan: &ValidationEvaluationScan,
        extra_reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationCalibrationPopulation> {
        self.finish_with(scan, None, extra_reserved, check)
    }
    pub(crate) fn restore_frozen(
        &self,
        scan: &ValidationEvaluationScan,
        numeric: ValidationPavFit,
        expected: &serde_json::Value,
        extra_reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationCalibrationPopulation> {
        let result = self.finish_with(scan, Some(numeric), extra_reserved, check)?;
        verify_saved_population(&result, expected, check)?;
        check()?;
        Ok(result)
    }
    fn finish_with(
        &self,
        scan: &ValidationEvaluationScan,
        frozen: Option<ValidationPavFit>,
        extra_reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationCalibrationPopulation> {
        check()?;
        let view = self.source.view();
        let total = view.original.counts.registered;
        if scan.source_hash() != self.source.content_hash()
            || scan.original_counts() != &view.original.counts
            || scan.pages() != view.plan.input_pages().len()
            || scan.pages() != self.accepted_pages()
            || scan.page_chain_hash() != self.state.chain
            || scan.model_rows() != total * 7
            || scan.components() != total * 8
        {
            return Err(conflict("validation_calibration_complete_scan").into());
        }
        let fitting = match frozen {
            Some(numeric) => {
                self.state
                    .finish_with(self.reserved(extra_reserved)?, Some(numeric), check)?
            }
            None => self.state.finish(self.reserved(extra_reserved)?, check)?,
        };
        let mut result = ValidationCalibrationPopulation {
            version: VERSION,
            scan: scan.clone(),
            original_models_hash: self.source.models.content_hash().into(),
            track: self.state.track,
            component: self.state.component,
            purposes: self.state.counts.clone(),
            fitting,
            content_hash: String::new(),
        };
        // Only fixed metadata and already complete roots; never duplicate the large fit in JSON.
        result.content_hash = content_hash(&(
            VERSION,
            &result.scan,
            &result.original_models_hash,
            result.track,
            result.component,
            &result.purposes,
            &result.fitting.input_hash,
            result.fitting.numeric.content_hash(),
        ))?;
        check()?;
        Ok(result)
    }
}

fn verify_saved_population(
    actual: &ValidationCalibrationPopulation,
    expected: &serde_json::Value,
    check: Check<'_>,
) -> Result<()> {
    check()?;
    let equal = |value: serde_json::Value, field: &str| -> Result<()> {
        if value != expected[field] {
            return Err(conflict("validation_calibration_original_population").into());
        }
        Ok(())
    };
    // These are bounded metadata; the large numeric groups/blocks were verified and moved.
    equal(
        serde_json::to_value(&actual.scan)
            .map_err(|_| conflict("validation_calibration_original_population"))?,
        "scan",
    )?;
    equal(
        serde_json::to_value(&actual.purposes)
            .map_err(|_| conflict("validation_calibration_original_population"))?,
        "purposes",
    )?;
    equal(
        serde_json::to_value(actual.track)
            .map_err(|_| conflict("validation_calibration_original_population"))?,
        "track",
    )?;
    equal(
        serde_json::to_value(actual.component)
            .map_err(|_| conflict("validation_calibration_original_population"))?,
        "component",
    )?;
    if expected["version"] != actual.version
        || expected["original_models_hash"] != actual.original_models_hash
        || expected["content_hash"] != actual.content_hash
    {
        return Err(conflict("validation_calibration_original_population").into());
    }
    verify_frozen_fitting(&actual.fitting, &expected["fitting"], check)
}
fn verify_frozen_fitting(
    actual: &CalibrationFit,
    expected: &serde_json::Value,
    check: Check<'_>,
) -> Result<()> {
    check()?;
    if expected["input_hash"] != actual.input_hash
        || expected["numeric"]["content_hash"] != actual.numeric.content_hash()
    {
        return Err(conflict("validation_calibration_original_fitting").into());
    }
    let saved = expected["combined_groups"]
        .as_object()
        .ok_or_else(|| conflict("validation_calibration_original_groups"))?;
    if saved.len() != actual.combined_groups.len() {
        return Err(conflict("validation_calibration_original_groups").into());
    }
    for (id, counts) in &actual.combined_groups {
        check()?;
        let original = saved
            .get(id)
            .ok_or_else(|| conflict("validation_calibration_original_groups"))?;
        if original["samples"].as_u64() != Some(counts.samples as u64)
            || original["positive"].as_u64() != Some(counts.positive as u64)
        {
            return Err(conflict("validation_calibration_original_groups").into());
        }
    }
    check()?;
    Ok(())
}

#[derive(Serialize)]
struct CompactObservation {
    ordinal: usize,
    sample_id: String,
    score: String,
    positive: bool,
    combined_group_id: String,
}
#[derive(Debug, Serialize)]
struct CalibrationFit {
    input_hash: String,
    combined_groups: BTreeMap<String, ValidationCalibrationGroupCounts>,
    numeric: ValidationPavFit,
}
impl CalibrationFit {
    fn retained_bytes(&self) -> usize {
        // Includes group tree nodes/keys, fixed result metadata and its hash workspace.
        SCRATCH + self.combined_groups.len() * 256 + self.numeric.retained_bytes()
    }
}
struct CalibrationState {
    policy: ComparisonTriggerPolicy,
    track: ResearchTrack,
    component: ValidationComponent,
    expected: usize,
    accepted: usize,
    last_sample: Option<String>,
    model_set: Option<String>,
    chain: String,
    counts: BTreeMap<Purpose, ValidationSideCounts>,
    chunks: Vec<Vec<CompactObservation>>,
    retained: usize,
    rules: ValidationRules,
}
impl CalibrationState {
    fn new(
        source: &str,
        policy: ComparisonTriggerPolicy,
        track: ResearchTrack,
        component: ValidationComponent,
        expected: usize,
        rules: &ValidationRules,
    ) -> Result<Self> {
        rules.validate()?;
        if expected > rules.maximum_samples {
            return Err(conflict("validation_calibration_population").into());
        }
        let pages = expected.div_ceil(rules.batch_size);
        let retained = budget(
            rules.maximum_frozen_bytes,
            &[
                SCRATCH,
                2 * size(&policy, rules.maximum_frozen_bytes)?,
                pages * std::mem::size_of::<Vec<CompactObservation>>(),
            ],
        )?;
        Ok(Self {
            policy,
            track,
            component,
            expected,
            accepted: 0,
            last_sample: None,
            model_set: None,
            chain: initial_evaluation_chain(source)?,
            counts: Purpose::ALL
                .into_iter()
                .map(|p| (p, ValidationSideCounts::default()))
                .collect(),
            chunks: Vec::with_capacity(pages),
            retained,
            rules: rules.clone(),
        })
    }
    fn accept(
        &mut self,
        rows: &[ValidationEvaluationRow],
        page_hash: &str,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        check()?;
        if rows.is_empty()
            || rows.len() != (self.expected - self.accepted).min(self.rules.batch_size)
        {
            return Err(conflict("validation_calibration_original_page").into());
        }
        let maximum = self.rules.maximum_frozen_bytes;
        let held = budget(
            maximum,
            &[reserved, self.retained, SCRATCH, size(&rows, maximum)?],
        )?;
        let mut bytes = rows.len() * std::mem::size_of::<CompactObservation>();
        budget(maximum, &[held, bytes])?;
        let mut chunk = Vec::with_capacity(rows.len());
        let mut counts = self.counts.clone();
        let mut model_set = self.model_set.clone();
        let mut previous = self.last_sample.as_deref();
        for (index, row) in rows.iter().enumerate() {
            check()?;
            let original = row.original();
            let models = model_set_hash(row)?;
            if original.ordinal != self.accepted + index
                || previous.is_some_and(|p| p >= original.sample_id.as_str())
                || row.selection().track != self.track
                || row.policy().content_hash() != self.policy.content_hash()
                || model_set.as_ref().is_some_and(|m| m != &models)
            {
                return Err(conflict("validation_calibration_original_binding").into());
            }
            model_set = Some(models);
            previous = Some(&original.sample_id);
            let observation = ValidationComponentObservation::new(row, self.component);
            counts
                .get_mut(&observation.purpose())
                .expect("all purposes initialized")
                .observe(&observation);
            if observation.purpose() != Purpose::CalibrationFit || !observation.event_eligible() {
                continue;
            }
            let score = observation
                .component()
                .score()
                .score
                .as_deref()
                .ok_or_else(|| conflict("validation_calibration_original_score"))?;
            let positive = match observation.component().model().outcome().state {
                ComparisonOutcomeEventState::Positive => true,
                ComparisonOutcomeEventState::Negative => false,
                _ => return Err(conflict("validation_calibration_original_event").into()),
            };
            let group = &original.dependency.combined_group_id;
            bytes = budget(
                maximum,
                &[bytes, original.sample_id.len(), score.len(), group.len()],
            )?;
            budget(maximum, &[held, bytes])?;
            chunk.push(CompactObservation {
                ordinal: original.ordinal,
                sample_id: original.sample_id.clone(),
                score: score.into(),
                positive,
                combined_group_id: group.clone(),
            });
        }
        let retained = budget(maximum, &[self.retained, bytes])?;
        let chain = extend_evaluation_chain(&self.chain, page_hash)?;
        let last_sample = previous.map(str::to_owned);
        check()?;
        self.counts = counts;
        self.chunks.push(chunk);
        self.accepted += rows.len();
        self.last_sample = last_sample;
        self.model_set = model_set;
        self.chain = chain;
        self.retained = retained;
        Ok(())
    }
    fn finish(&self, reserved: usize, check: Check<'_>) -> Result<CalibrationFit> {
        self.finish_with(reserved, None, check)
    }
    fn finish_with(
        &self,
        reserved: usize,
        frozen: Option<ValidationPavFit>,
        check: Check<'_>,
    ) -> Result<CalibrationFit> {
        check()?;
        if self.accepted != self.expected {
            return Err(conflict("validation_calibration_incomplete_population").into());
        }
        let maximum = self.rules.maximum_frozen_bytes;
        let eligible = self.counts[&Purpose::CalibrationFit].eligible_events;
        let held = budget(
            maximum,
            &[
                reserved,
                self.retained,
                frozen.as_ref().map_or(0, ValidationPavFit::retained_bytes),
                SCRATCH,
                eligible * 256,
                eligible * std::mem::size_of::<ValidationPavObservation<'_>>(),
            ],
        )?;
        let mut groups: BTreeMap<String, ValidationCalibrationGroupCounts> = BTreeMap::new();
        let mut observations = Vec::with_capacity(eligible);
        let mut input_hash = content_hash(&(
            VERSION,
            self.track,
            self.component,
            self.policy.content_hash(),
            &self.model_set,
        ))?;
        // Hash fixed eligible-row batches, so non-Calibration content never enters the fit root.
        let mut hash_rows = Vec::with_capacity(self.rules.batch_size);
        for row in self.chunks.iter().flatten() {
            check()?;
            if observations.len() == eligible {
                return Err(conflict("validation_calibration_eligible_count").into());
            }
            let group = groups.entry(row.combined_group_id.clone()).or_default();
            group.samples += 1;
            group.positive += usize::from(row.positive);
            observations.push(ValidationPavObservation {
                ordinal: row.ordinal,
                sample_id: &row.sample_id,
                score: &row.score,
                positive: row.positive,
            });
            hash_rows.push(row);
            if hash_rows.len() == self.rules.batch_size {
                input_hash = content_hash(&(VERSION, &input_hash, &hash_rows))?;
                hash_rows.clear();
            }
        }
        if observations.len() != eligible {
            return Err(conflict("validation_calibration_eligible_count").into());
        }
        if !hash_rows.is_empty() {
            input_hash = content_hash(&(VERSION, &input_hash, &hash_rows))?;
        }
        let numeric = match frozen {
            Some(numeric) => {
                verify_validation_pav_observations(
                    &numeric,
                    &self.policy,
                    &observations,
                    &self.rules,
                    held - numeric.retained_bytes(),
                    check,
                )?;
                numeric
            }
            None => fit_validation_pav(&self.policy, &observations, &self.rules, held, check)?,
        };
        input_hash = content_hash(&(VERSION, input_hash, eligible, numeric.input_hash()))?;
        let result = CalibrationFit {
            input_hash,
            combined_groups: groups,
            numeric,
        };
        budget(maximum, &[reserved, self.retained, result.retained_bytes()])?;
        check()?;
        Ok(result)
    }
}

#[cfg(test)]
#[path = "validation_calibration_tests.rs"]
pub(super) mod tests;
