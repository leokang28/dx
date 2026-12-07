//! Immutable units over the complete original catalog and classification inventory.
//! Row counts are conservative original-population bounds, never metric eligibility or receipts.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    validation_dependency_inventory::ValidationDependencyScenarioBinding,
    validation_planning_inventory::ValidationPlanningOutcome,
    validation_product_catalog::{
        ValidationCatalogApplicability, ValidationCatalogMetric, ValidationCatalogProduct,
        ValidationCatalogScope, ValidationCatalogStratum, ValidationProductCatalog,
    },
    validation_strata_inventory::{
        ValidationStrataCounts, ValidationStrataInventory, ValidationStrataScope,
    },
};
use crate::domain::{
    policy::content_hash,
    replay::RetryPolicy,
    state_inputs::conflict,
    validation_hypotheses::ValidationHypothesisScope,
    validation_resampling_packet::{
        EXPANDED_PACKET_VERSION, MAXIMUM_EXPANDED_PACKET_BATCHES, MAXIMUM_PACKET_REPLICATE_ROWS,
    },
    validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
    validation_stratification::ValidationStratumBand,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-work-plan-v2";
const SCRATCH: usize = 512 * 1024;
pub const MAXIMUM_STATISTICS_GROUP_SERIES: usize = 32;
pub const MAXIMUM_PACKET_SERIES: usize = 8;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationWorkRangeKind {
    Total,
    Stratum {
        dimension: ValidationCatalogStratum,
        band: ValidationStratumBand,
    },
    /// There is no actual category inventory for an unselected alternative.
    UnselectedStratum {
        dimension: ValidationCatalogStratum,
    },
}
#[derive(Debug, Serialize)]
pub struct ValidationWorkRange {
    pub scope_index: usize,
    pub selection: ValidationWorkRangeKind,
    pub published_physical_rows: usize,
    pub complete_physical_rows: Option<usize>,
    pub representative_rows: Option<usize>,
    pub original_groups: Option<usize>,
    pub no_alternative_selected: bool,
    pub complete_graph_available: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationSeriesSubject {
    Component {
        component: ValidationComponent,
    },
    Pair {
        candidate: ValidationComponent,
        baseline: ValidationComponent,
    },
}
#[derive(Debug, Serialize)]
pub struct ValidationWorkSeries {
    pub ordinal: usize,
    pub range_index: usize,
    pub product_index: usize,
    pub subject: ValidationSeriesSubject,
    pub metric: ValidationCatalogMetric,
    pub applicability: ValidationCatalogApplicability,
    pub common_pair_applicable: bool,
    /// None for an incomplete graph/unselected scope; Some(0) is a verified empty bound.
    pub row_upper_bound: Option<usize>,
    pub interval_selections: usize,
    pub mathematical_batches: usize,
    pub work_key: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationWorkBatchSpan {
    pub series_index: usize,
    pub first_batch: usize,
    pub batches: usize,
}
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ValidationStatisticsWork {
    OriginalDay {
        source_index: usize,
        day_ordinal: usize,
        candidates: usize,
    },
    EvaluationPage {
        source_index: usize,
        page_ordinal: usize,
        first_sample: usize,
        samples: usize,
    },
    SourceRawDiagnostics {
        source_index: usize,
        component: ValidationComponent,
    },
    Calibration {
        source_index: usize,
        component: ValidationComponent,
    },
    SourceComplete {
        source_index: usize,
    },
    FailedSource {
        source_index: usize,
    },
    CompleteDependencies,
    /// One original page, all eight components and every contrast in this exact threshold scope.
    ThresholdDetectionPage {
        scope_index: usize,
        source_index: usize,
        page_ordinal: usize,
        first_sample: usize,
        samples: usize,
    },
    ThresholdDetectionComplete {
        scope_index: usize,
        source_index: usize,
    },
    ThresholdDelayPage {
        scope_index: usize,
        source_index: usize,
        page_ordinal: usize,
        first_sample: usize,
        samples: usize,
        detection_complete_unit: usize,
    },
    ThresholdDelayComplete {
        scope_index: usize,
        source_index: usize,
        detection_complete_unit: usize,
    },
    /// The original failed outcome is required; this is not successful empty detection/delay.
    ThresholdFailedSource {
        scope_index: usize,
        source_index: usize,
    },
    /// Full inputs/point estimates must commit before any corresponding mathematical batch.
    StatisticsInputs {
        series: Vec<usize>,
        row_upper_bound: usize,
        input_pages_upper_bound: usize,
    },
    UnavailableStatistics {
        series: Vec<usize>,
    },
    Resampling {
        spans: Vec<ValidationWorkBatchSpan>,
        replicate_rows_upper_bound: usize,
        output_pages: usize,
    },
    /// Sequential original-series collection/encoding; never all raw mathematical workspaces live.
    Intervals {
        series: Vec<usize>,
        observation_rows: usize,
        output_pages: usize,
    },
    ScopeResult {
        scope_index: usize,
        /// Complete delay or explicit source failure. None only for non-threshold scopes.
        threshold_result_unit: Option<usize>,
    },
    HypothesesAndHolm {
        family_index: usize,
        hypotheses: usize,
    },
    ReleaseDecision,
    Summary,
}
#[derive(Debug, Serialize)]
pub struct ValidationStatisticsWorkUnit {
    pub ordinal: usize,
    pub work: ValidationStatisticsWork,
    /// Complete catalog obligations this unit contributes to, not a claim they are all finished.
    pub products: Vec<usize>,
    pub content_hash: String,
}
#[derive(Debug, Serialize)]
struct Contents {
    ranges: Vec<ValidationWorkRange>,
    series: Vec<ValidationWorkSeries>,
    units: Vec<ValidationStatisticsWorkUnit>,
    product_units: Vec<Vec<usize>>,
    mathematical_batches: usize,
    replicate_rows_upper_bound: usize,
}

/// Only complete original opaque inputs can grant a plan, never a JSON unit/count declaration.
/// ```compile_fail
/// let _: dx::application::validation_work_plan::ValidationStatisticsPlan = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(p: &mut dx::application::validation_work_plan::ValidationStatisticsPlan) { p.units().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationStatisticsPlan {
    version: &'static str,
    protocol_hash: String,
    parent_hash: String,
    catalog_hash: String,
    strata_hash: String,
    dependency_graph_hash: Option<String>,
    failed_dependency_sources: Vec<usize>,
    packet_version: &'static str,
    retry: RetryPolicy,
    coordination_units_upper_bound: usize,
    total_work_units_upper_bound: usize,
    contents: Contents,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}

#[path = "validation_work_schedule.rs"]
mod schedule;
use schedule::{Layout, Source, Threshold};

impl ValidationStatisticsPlan {
    /// `reserved` covers other live objects; strata already charges its catalog/original ledgers.
    pub fn new(
        catalog: &ValidationProductCatalog<'_, '_>,
        strata: &ValidationStrataInventory<'_>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        if strata.catalog_hash() != catalog.content_hash()
            || strata.failed_dependency_sources() != catalog.failed_dependency_sources()
            || strata.sources().len() != catalog.inventory().sources().len()
            || strata.scopes().len() != catalog.scopes().len()
            || strata.dependency_graph_hash().is_some()
                != catalog.failed_dependency_sources().is_empty()
        {
            return Err(conflict("validation_work_original_inventory").into());
        }
        if previous_visits < strata.reference_visits().max(catalog.reference_visits()) {
            return Err(conflict("validation_work_reset_visits").into());
        }
        let mut visits = previous_visits;
        tick(&mut visits, check)?;
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, strata.retained_bytes(), SCRATCH],
        )?;
        let parent = catalog.inventory().parent();
        let identity = content_hash(&(
            VERSION,
            parent.content_hash(),
            catalog.content_hash(),
            strata.content_hash(),
            EXPANDED_PACKET_VERSION,
        ))?;
        let mut metadata = 0usize;
        for outcome in catalog.inventory().sources() {
            tick(&mut visits, check)?;
            if let ValidationPlanningOutcome::Published(p) = outcome {
                metadata = budget(
                    ValidationRules::baseline().maximum_frozen_bytes,
                    &[
                        metadata,
                        p.days().len() * std::mem::size_of::<usize>(),
                        p.pages().len() * std::mem::size_of::<(usize, usize)>(),
                        1024,
                    ],
                )?;
            }
        }
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                held,
                metadata,
                metadata,
                parent.scenarios().len() * std::mem::size_of::<Threshold>(),
            ],
        )?;
        let mut thresholds = Vec::with_capacity(parent.scenarios().len());
        for scenario in parent.scenarios() {
            tick(&mut visits, check)?;
            if let ValidationDependencyScenarioBinding::ReusedMain { source_index } =
                scenario.binding
            {
                let wanted = ValidationHypothesisScope::ScenarioTest {
                    scenario_id: scenario.scenario_id.clone(),
                };
                let scope_index = catalog
                    .scopes()
                    .iter()
                    .position(|s| s.scope == wanted)
                    .ok_or_else(|| conflict("validation_work_threshold_scope"))?;
                thresholds.push(Threshold {
                    scope_index,
                    source_index,
                });
            }
        }
        let sources: Vec<_> = catalog
            .inventory()
            .sources()
            .iter()
            .map(|outcome| match outcome {
                ValidationPlanningOutcome::Published(p) => Source::Published {
                    rows: p.original_counts().registered,
                    days: p.days().iter().map(|d| d.candidates).collect(),
                    pages: p
                        .pages()
                        .iter()
                        .map(|p| (p.input.first_sample, p.input.samples))
                        .collect(),
                },
                ValidationPlanningOutcome::Failed(_) => Source::Failed,
            })
            .collect();
        let layout = Layout {
            products: catalog.products(),
            scopes: catalog.scopes(),
            strata: strata.scopes(),
            metrics: catalog.metrics(),
            common_pair_applicable: catalog.common_pair_applicable(),
            complete_graph: catalog.failed_dependency_sources().is_empty(),
            sources: &sources,
            thresholds: &thresholds,
        };
        let contents = schedule::build(
            &identity,
            layout,
            parent.statistics_unit_capacity(),
            held,
            &mut visits,
            check,
        )?;
        let total = parent.check_statistics_capacity(contents.units.len())?;
        let mut out = Self {
            version: VERSION,
            protocol_hash: parent.protocol_hash().into(),
            parent_hash: parent.content_hash().into(),
            catalog_hash: catalog.content_hash().into(),
            strata_hash: strata.content_hash().into(),
            dependency_graph_hash: strata.dependency_graph_hash().map(str::to_owned),
            failed_dependency_sources: catalog.failed_dependency_sources().to_vec(),
            packet_version: EXPANDED_PACKET_VERSION,
            retry: catalog.request().retry.clone(),
            coordination_units_upper_bound: parent.coordination_units_upper_bound(),
            total_work_units_upper_bound: total,
            contents,
            content_hash: String::new(),
            retained: 0,
            visits: 0,
        };
        let n = size(&out, ValidationRules::baseline().maximum_frozen_bytes)?;
        budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[held, n, n, n, n, SCRATCH],
        )?;
        tick(&mut visits, check)?;
        out.content_hash = content_hash(&(VERSION, &out))?;
        out.retained = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                size(&out, ValidationRules::baseline().maximum_frozen_bytes)?,
                SCRATCH,
            ],
        )?;
        out.visits = visits;
        check()?;
        Ok(out)
    }
    pub fn units(&self) -> &[ValidationStatisticsWorkUnit] {
        &self.contents.units
    }
    pub fn ranges(&self) -> &[ValidationWorkRange] {
        &self.contents.ranges
    }
    pub fn series(&self) -> &[ValidationWorkSeries] {
        &self.contents.series
    }
    pub fn product_units(&self) -> &[Vec<usize>] {
        &self.contents.product_units
    }
    pub fn mathematical_batches(&self) -> usize {
        self.contents.mathematical_batches
    }
    pub fn replicate_rows_upper_bound(&self) -> usize {
        self.contents.replicate_rows_upper_bound
    }
    pub fn coordination_units_upper_bound(&self) -> usize {
        self.coordination_units_upper_bound
    }
    pub fn total_work_units_upper_bound(&self) -> usize {
        self.total_work_units_upper_bound
    }
    pub fn retry(&self) -> &RetryPolicy {
        &self.retry
    }
    pub fn catalog_hash(&self) -> &str {
        &self.catalog_hash
    }
    pub fn protocol_hash(&self) -> &str {
        &self.protocol_hash
    }
    pub fn parent_hash(&self) -> &str {
        &self.parent_hash
    }
    pub fn packet_version(&self) -> &str {
        self.packet_version
    }
    pub fn dependency_graph_hash(&self) -> Option<&str> {
        self.dependency_graph_hash.as_deref()
    }
    pub fn failed_dependency_sources(&self) -> &[usize] {
        &self.failed_dependency_sources
    }
    pub fn strata_hash(&self) -> &str {
        &self.strata_hash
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
    /// Cursor only: committed completeness and current ownership require actual storage receipts.
    pub fn next_unit(
        &self,
        committed_units: usize,
    ) -> Result<Option<&ValidationStatisticsWorkUnit>> {
        if committed_units > self.units().len() {
            return Err(conflict("validation_work_prefix").into());
        }
        Ok(self.units().get(committed_units))
    }
}
fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_work_visits"))?;
    Ok(())
}

#[cfg(test)]
#[path = "validation_work_plan_tests.rs"]
mod tests;
