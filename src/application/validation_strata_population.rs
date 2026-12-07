//! Complete source classification ledger. Protocol grouping and statistical eligibility are separate.
use super::{
    comparison_feature_range::ComparisonFeatureDayReceipt,
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    research_samples::ResearchSampleCounts,
    validation_cohorts::ValidationEvaluationPurpose as Purpose,
    validation_dependencies::ValidationDependencySource,
    validation_evaluation_pages::{
        ValidationEvaluationPage, ValidationEvaluationScan, extend_evaluation_chain,
        initial_evaluation_chain,
    },
    validation_evaluation_source::ValidationEvaluationSource,
    validation_protocol::ValidationProtocolRequest,
    validation_stratification::ValidationStratificationDay,
};
use crate::domain::{
    comparison_features::ComparisonFeatureCell, error::DomainError, policy::content_hash,
    research_capabilities::ResearchCapabilityEvidence, state_inputs::conflict,
    validation_rules::ValidationRules, validation_stratification::ValidationStratumBand as Band,
};
use serde::Serialize;
use std::collections::BTreeMap;

const VERSION: &str = "m4-validation-strata-population-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Clone, Debug, Serialize)]
pub struct ValidationStrataCandidate {
    pub sample_id: String,
    pub snapshot_id: String,
    pub members_hash: String,
    pub population_member: bool,
    pub member_count: usize,
    pub observed_amounts: usize,
    pub liquidity: Band,
    pub liquidity_reason: Option<String>,
    pub numerical_error: Option<DomainError>,
    /// Counts only. Original per-security gaps/errors remain in the referenced full day artifact.
    pub missing_member_reasons: BTreeMap<String, usize>,
}
#[derive(Clone, Debug, Serialize)]
pub struct ValidationStrataHistory {
    pub band: Band,
    pub status: String,
    pub reason: String,
    pub original_capability: Option<ResearchCapabilityEvidence>,
}
#[derive(Clone, Debug, Serialize)]
pub struct ValidationStrataDayReference {
    pub original: ComparisonFeatureDayReceipt,
    /// Physical preparation of this full original day; its hash does not recover its body.
    pub classification_hash: String,
    pub market: ComparisonFeatureCell,
    pub market_band: Band,
    pub historical: [ValidationStrataHistory; 2],
    pub candidates: Vec<ValidationStrataCandidate>,
}
#[derive(Clone, Debug, Serialize)]
pub struct ValidationStrataRow {
    pub ordinal: usize,
    pub original_row_hash: String,
    pub day_ordinal: usize,
    pub candidate_ordinal: usize,
    pub purpose: Purpose,
    pub known_label: bool,
    pub partition_eligible: bool,
    /// Original indivisible group, before cross-source connection or fixed Test representation.
    pub original_group_id: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ValidationStrataPurposeCounts {
    pub registered: usize,
    pub population: usize,
    pub known_labels: usize,
    pub unknown_labels: usize,
    pub partition_eligible: usize,
}

/// Actual complete source coverage only. Later consumers must bind the entire protocol and graph.
/// ```compile_fail
/// let _: dx::application::validation_strata_population::ValidationStrataPopulation = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn remove_unknown(p: &mut dx::application::validation_strata_population::ValidationStrataPopulation) {
///     p.rows().clear();
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationStrataPopulation {
    version: &'static str,
    request_hash: String,
    dependency_source_hash: String,
    scan: ValidationEvaluationScan,
    days: Vec<ValidationStrataDayReference>,
    rows: Vec<ValidationStrataRow>,
    purposes: BTreeMap<Purpose, ValidationStrataPurposeCounts>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl ValidationStrataPopulation {
    pub fn request_hash(&self) -> &str {
        &self.request_hash
    }
    pub fn dependency_source_hash(&self) -> &str {
        &self.dependency_source_hash
    }
    pub fn scan(&self) -> &ValidationEvaluationScan {
        &self.scan
    }
    pub fn days(&self) -> &[ValidationStrataDayReference] {
        &self.days
    }
    pub fn rows(&self) -> &[ValidationStrataRow] {
        &self.rows
    }
    pub fn purposes(&self) -> &BTreeMap<Purpose, ValidationStrataPurposeCounts> {
        &self.purposes
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
}

#[path = "validation_strata_population_state.rs"]
mod state;
use state::{DayInput, PageInput, State};

pub struct ValidationStrataCollector<'s, 'a, 'd> {
    source: &'s ValidationEvaluationSource<'a>,
    dependencies: &'s ValidationDependencySource<'d>,
    request_hash: String,
    state: State,
    visits: usize,
}
fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_strata_population_visits"))?;
    Ok(())
}
fn prefix(previous: usize, required: usize) -> Result<usize> {
    if previous < required {
        return Err(conflict("validation_strata_population_reset_visits").into());
    }
    if previous > ValidationRules::baseline().maximum_visits {
        return Err(capacity("validation_strata_population_visits").into());
    }
    Ok(previous)
}
impl<'s, 'a, 'd> ValidationStrataCollector<'s, 'a, 'd> {
    pub fn new(
        request: &ValidationProtocolRequest,
        source: &'s ValidationEvaluationSource<'a>,
        dependencies: &'s ValidationDependencySource<'d>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        let mut visits = previous_visits;
        tick(&mut visits, check)?;
        let max = source.rules.maximum_frozen_bytes;
        let bytes = size(request, source.rules.maximum_request_bytes)?;
        budget(
            max,
            &[
                source.reserved,
                source.retained,
                dependencies.retained_bytes(),
                reserved,
                bytes,
                bytes,
                bytes,
                bytes,
                SCRATCH,
            ],
        )?;
        let request = request.normalized()?;
        source.verify_dependency_manifest(&request.manifest, check)?;
        if dependencies.source_hash() != source.content_hash()
            || dependencies.preparation().counts != source.view().original.counts
        {
            return Err(conflict("validation_strata_population_dependencies").into());
        }
        let state = State::new(
            source.content_hash(),
            &source.view().original.counts,
            source.origin.registration().header().days.len(),
        )?;
        let result = Self {
            source,
            dependencies,
            request_hash: content_hash(&request)?,
            state,
            visits,
        };
        budget(
            max,
            &[result.held(reserved)?, bytes, bytes, bytes, bytes, SCRATCH],
        )?;
        check()?;
        Ok(result)
    }
    /// Own compact state only. Original source, dependency proof and caller values are additional.
    pub fn retained_bytes(&self) -> Result<usize> {
        self.state.retained_bytes()
    }
    fn held(&self, reserved: usize) -> Result<usize> {
        budget(
            self.source.rules.maximum_frozen_bytes,
            &[
                self.source.reserved,
                self.source.retained,
                self.dependencies.retained_bytes(),
                self.retained_bytes()?,
                reserved,
                SCRATCH,
            ],
        )
    }
    pub fn accepted_days(&self) -> usize {
        self.state.days.len()
    }
    pub fn accepted_pages(&self) -> usize {
        self.state.pages
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
    pub fn fingerprint(&self) -> Result<String> {
        Ok(content_hash(&(
            VERSION,
            &self.request_hash,
            self.dependencies.content_hash(),
            &self.state,
            self.visits,
        ))?)
    }
    pub fn accept_day(
        &mut self,
        day: &ValidationStratificationDay,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        let mut visits = prefix(previous_visits, self.visits.max(day.reference_visits()))?;
        tick(&mut visits, check)?;
        let max = self.source.rules.maximum_frozen_bytes;
        let held = self.held(reserved)?;
        // Input, compact copy and temporary candidate index coexist before mutation.
        budget(
            max,
            &[
                held,
                day.retained_bytes(),
                day.retained_bytes(),
                day.retained_bytes(),
            ],
        )?;
        let expected = self
            .source
            .origin
            .registration()
            .header()
            .days
            .get(self.state.days.len())
            .ok_or_else(|| conflict("validation_strata_population_day"))?;
        if day.request_hash() != self.request_hash
            || day.source_hash() != self.source.content_hash()
            || day.original_day() != expected
        {
            return Err(conflict("validation_strata_population_day_binding").into());
        }
        let pending = self.state.prepare_day(
            DayInput {
                original: day.original_day(),
                hash: day.content_hash(),
                market: day.market(),
                market_band: day.market_band(),
                historical: [day.historical_regime(), day.historical_industry()],
                candidates: day.candidates(),
            },
            &mut || tick(&mut visits, check),
        )?;
        budget(
            max,
            &[
                held,
                day.retained_bytes(),
                size(&pending, max)?,
                pending.retained_growth()?,
                SCRATCH,
            ],
        )?;
        check()?;
        self.state.commit_day(pending);
        self.visits = visits;
        Ok(())
    }
    pub fn accept_page(
        &mut self,
        page: &ValidationEvaluationPage,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        let mut visits = prefix(previous_visits, self.visits)?;
        tick(&mut visits, check)?;
        let max = self.source.rules.maximum_frozen_bytes;
        let held = self.held(reserved)?;
        budget(max, &[held, size(page, max)?, SCRATCH])?;
        for _ in page.rows() {
            tick(&mut visits, check)?;
        }
        // Reuse the exact original dependency verifier; no new eligibility or grouping algorithm.
        self.dependencies.verify_page(
            page,
            budget(max, &[reserved, self.retained_bytes()?, SCRATCH])?,
            check,
        )?;
        let rows: Vec<_> = page
            .rows()
            .iter()
            .map(|r| (r.original(), r.content_hash()))
            .collect();
        let pending = self.state.prepare_page(
            PageInput {
                source: page.source_hash(),
                ordinal: page.ordinal(),
                hash: page.content_hash(),
                rows: &rows,
            },
            &mut || tick(&mut visits, check),
        )?;
        budget(
            max,
            &[
                held,
                size(page, max)?,
                size(&pending, max)?,
                pending.retained_growth()?,
                SCRATCH,
            ],
        )?;
        check()?;
        self.state.commit_page(pending);
        self.visits = visits;
        Ok(())
    }
    pub fn finish(
        &self,
        scan: &ValidationEvaluationScan,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationStrataPopulation> {
        let mut visits = prefix(previous_visits, self.visits)?;
        tick(&mut visits, check)?;
        let max = self.source.rules.maximum_frozen_bytes;
        let held = self.held(reserved)?;
        let own = self.retained_bytes()?;
        budget(max, &[held, own, own, own, size(scan, max)?, SCRATCH])?;
        self.state.validate_complete(
            scan.source_hash(),
            scan.original_counts(),
            scan.pages(),
            scan.page_chain_hash(),
            &mut || tick(&mut visits, check),
        )?;
        if scan.model_rows() != self.state.rows.len() * 7
            || scan.components() != self.state.rows.len() * 8
        {
            return Err(conflict("validation_strata_population_model_rows").into());
        }
        let mut result = ValidationStrataPopulation {
            version: VERSION,
            request_hash: self.request_hash.clone(),
            dependency_source_hash: self.dependencies.content_hash().into(),
            scan: scan.clone(),
            days: self.state.days.clone(),
            rows: self.state.rows.clone(),
            purposes: self.state.purposes.clone(),
            content_hash: String::new(),
            retained: 0,
            visits: 0,
        };
        let bytes = size(&result, max)?;
        budget(max, &[held, bytes, bytes, bytes, SCRATCH])?;
        tick(&mut visits, check)?;
        result.content_hash = content_hash(&result)?;
        result.retained = budget(
            max,
            &[size(&result, max)?, result.rows.len() * 512, SCRATCH],
        )?;
        budget(max, &[held, result.retained])?;
        result.visits = visits;
        check()?;
        Ok(result)
    }
}

#[cfg(test)]
#[path = "validation_strata_population_tests.rs"]
mod tests;
