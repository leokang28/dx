//! One complete first pass supplies detection and every catalog-declared threshold contrast.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    validation_cohorts::{
        ValidationEvaluationPurpose as Purpose, ValidationPairCounts, ValidationPairObservation,
    },
    validation_dependencies::ValidationDependencySource,
    validation_evaluation_pages::{ValidationEvaluationPage, ValidationEvaluationScan},
    validation_planning_inventory::ValidationPlanningOutcome,
    validation_product_catalog::{ValidationCatalogProduct as Product, ValidationProductCatalog},
    validation_threshold::{
        ValidationThresholdPage, ValidationThresholdRow, ValidationThresholdSource,
    },
    validation_threshold_statistics::{
        ValidationThresholdDetectionCollector, ValidationThresholdDetectionContinuation,
        ValidationThresholdDetectionPopulation,
    },
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_agreement::ValidationAgreement,
    validation_hypotheses::ValidationHypothesisScope, validation_rules::ValidationRules,
    validation_scope::ValidationComponent as Component,
};
use serde::Serialize;
use std::collections::BTreeMap;

const VERSION: &str = "m4-validation-threshold-agreement-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);
type Pair = (Component, Component);
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn bytes(value: &impl Serialize) -> Result<usize> {
    size(value, ValidationRules::baseline().maximum_frozen_bytes)
}
fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_threshold_agreement_visits"))?;
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationThresholdContrast {
    pub candidate: Component,
    pub baseline: Component,
    pub product_index: usize,
}
impl ValidationThresholdContrast {
    fn pair(&self) -> Pair {
        (self.candidate, self.baseline)
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Binding {
    catalog_hash: String,
    protocol_hash: String,
    scenario_id: String,
    scope_index: usize,
    source_index: usize,
    scope_product_index: usize,
    threshold_source_hash: String,
    main_source_hash: String,
    rule_hash: String,
    contrasts: Vec<ValidationThresholdContrast>,
}
fn binding(
    catalog: &ValidationProductCatalog<'_, '_>,
    source: &ValidationThresholdSource<'_, '_>,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<Binding> {
    tick(visits, check)?;
    let scope = ValidationHypothesisScope::ScenarioTest {
        scenario_id: source.scenario_id().into(),
    };
    let (scope_index, scope) = catalog
        .scopes()
        .iter()
        .enumerate()
        .find(|(_, s)| s.scope == scope)
        .ok_or_else(|| conflict("validation_threshold_agreement_scope"))?;
    if scope.no_alternative_selected
        || !scope.failed_input_sources.is_empty()
        || scope.input_sources.len() != 1
    {
        return Err(conflict("validation_threshold_agreement_source").into());
    }
    let source_index = scope.input_sources[0];
    let Some(ValidationPlanningOutcome::Published(original)) =
        catalog.inventory().sources().get(source_index)
    else {
        return Err(conflict("validation_threshold_agreement_publication").into());
    };
    if original.source_hash() != source.main().content_hash()
        || original.model_set_hash() != source.main().models.content_hash()
        || original.original_counts() != &source.main().view().original.counts
    {
        return Err(conflict("validation_threshold_agreement_original").into());
    }
    let product = |wanted: Product| {
        catalog
            .products()
            .iter()
            .position(|p| p == &wanted)
            .ok_or_else(|| conflict("validation_threshold_agreement_product"))
    };
    if scope.contrasts.is_empty() || scope.contrasts.len() > 8 * 7 {
        return Err(conflict("validation_threshold_agreement_contrasts").into());
    }
    let mut contrasts = Vec::with_capacity(scope.contrasts.len());
    for &(candidate, baseline) in &scope.contrasts {
        tick(visits, check)?;
        if candidate == baseline
            || contrasts
                .last()
                .is_some_and(|p: &ValidationThresholdContrast| p.pair() >= (candidate, baseline))
        {
            return Err(conflict("validation_threshold_agreement_contrast_order").into());
        }
        contrasts.push(ValidationThresholdContrast {
            candidate,
            baseline,
            product_index: product(Product::PairedTest {
                scope_index,
                candidate,
                baseline,
            })?,
        });
    }
    Ok(Binding {
        catalog_hash: catalog.content_hash().into(),
        protocol_hash: catalog.inventory().parent().protocol_hash().into(),
        scenario_id: source.scenario_id().into(),
        scope_index,
        source_index,
        scope_product_index: product(Product::ScopeResult { scope_index })?,
        threshold_source_hash: source.content_hash().into(),
        main_source_hash: source.main().content_hash().into(),
        rule_hash: source.rule().content_hash().into(),
        contrasts,
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationThresholdAgreementCounts {
    /// Original populations/qualification; only decision-dependent counts use the new threshold.
    pub cohorts: ValidationPairCounts,
    /// Unknown on either side is NotComparable, including two unknown predictions.
    pub decisions: BTreeMap<ValidationAgreement, usize>,
}
type Purposes = BTreeMap<Purpose, ValidationThresholdAgreementCounts>;
fn empty(pairs: usize) -> Vec<Purposes> {
    (0..pairs)
        .map(|_| {
            Purpose::ALL
                .into_iter()
                .map(|purpose| {
                    (
                        purpose,
                        ValidationThresholdAgreementCounts {
                            cohorts: ValidationPairCounts::default(),
                            decisions: ValidationAgreement::ALL
                                .into_iter()
                                .map(|s| (s, 0))
                                .collect(),
                        },
                    )
                })
                .collect()
        })
        .collect()
}

/// Scalar staging only. Source authority is granted by the collector's original detection pass.
fn stage(
    old: &[Purposes],
    pairs: &[ValidationThresholdContrast],
    rows: &[ValidationThresholdRow<'_>],
    previous_visits: usize,
    reserved: usize,
    check: Check<'_>,
) -> Result<(Vec<Purposes>, usize)> {
    check()?;
    if rows.is_empty()
        || rows.len() > ValidationRules::baseline().batch_size
        || pairs.is_empty()
        || pairs.len() > 8 * 7
        || old.len() != pairs.len()
    {
        return Err(conflict("validation_threshold_agreement_batch").into());
    }
    // All fields are bounded counts/enums; reserve worst-case map/counter growth before cloning.
    space(&[
        reserved,
        bytes(&old)?,
        bytes(&rows)?,
        pairs.len() * 32 * 1024,
        SCRATCH,
    ])?;
    let mut next = old.to_vec();
    let mut visits = previous_visits;
    for row in rows {
        tick(&mut visits, check)?;
        for (pair, counts) in pairs.iter().zip(&mut next) {
            tick(&mut visits, check)?;
            let observation =
                ValidationPairObservation::new(row.original(), pair.candidate, pair.baseline)?;
            let candidate = row.component(pair.candidate).state();
            let baseline = row.component(pair.baseline).state();
            let counts = counts
                .get_mut(&observation.purpose())
                .ok_or_else(|| conflict("validation_threshold_agreement_purpose"))?;
            if counts.cohorts.registered >= ValidationRules::baseline().maximum_samples {
                return Err(capacity("validation_threshold_agreement_samples").into());
            }
            counts
                .cohorts
                .observe_states(&observation, candidate, baseline);
            *counts
                .decisions
                .get_mut(&ValidationAgreement::from_decisions(candidate, baseline))
                .ok_or_else(|| conflict("validation_threshold_agreement_decisions"))? += 1;
        }
    }
    space(&[
        reserved,
        bytes(&old)?,
        bytes(&next)?,
        bytes(&rows)?,
        SCRATCH,
    ])?;
    check()?;
    Ok((next, visits))
}

/// Complete catalog contrasts and detection over the very same original pages and denominator.
/// ```compile_fail
/// let _: dx::application::validation_threshold_agreement::ValidationThresholdAgreementPopulation = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(p: &mut dx::application::validation_threshold_agreement::ValidationThresholdAgreementPopulation) { p.contrasts().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationThresholdAgreementPopulation {
    version: &'static str,
    binding: Binding,
    detection: ValidationThresholdDetectionPopulation,
    counts: Vec<Purposes>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
}
impl ValidationThresholdAgreementPopulation {
    pub fn detection(&self) -> &ValidationThresholdDetectionPopulation {
        &self.detection
    }
    pub fn contrasts(&self) -> &[ValidationThresholdContrast] {
        &self.binding.contrasts
    }
    pub fn purposes(&self, contrast_index: usize) -> Option<&Purposes> {
        self.counts.get(contrast_index)
    }
    pub fn catalog_hash(&self) -> &str {
        &self.binding.catalog_hash
    }
    pub fn scope_index(&self) -> usize {
        self.binding.scope_index
    }
    pub fn scope_product_index(&self) -> usize {
        self.binding.scope_product_index
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn reference_visits(&self) -> usize {
        self.detection.reference_visits()
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}

#[path = "validation_threshold_catalog.rs"]
mod frozen;
pub use frozen::ValidationFrozenThresholdCatalog;

#[derive(Clone, Copy)]
enum CatalogReservation<'c, 'i, 'o> {
    Live(&'c ValidationProductCatalog<'i, 'o>),
    Frozen(&'c ValidationFrozenThresholdCatalog),
}
impl CatalogReservation<'_, '_, '_> {
    fn retained_bytes(&self) -> usize {
        match self {
            Self::Live(c) => c.retained_bytes(),
            Self::Frozen(c) => c.retained_bytes(),
        }
    }
    fn reference_visits(&self) -> usize {
        match self {
            Self::Live(c) => c.reference_visits(),
            Self::Frozen(c) => c.reference_visits(),
        }
    }
    fn binding(
        &self,
        source: &ValidationThresholdSource<'_, '_>,
        visits: &mut usize,
        check: Check<'_>,
    ) -> Result<Binding> {
        match self {
            Self::Live(c) => binding(c, source, visits, check),
            Self::Frozen(c) => c.binding(source, visits, check),
        }
    }
}

pub struct ValidationThresholdAgreementCollector<'c, 'i, 'o, 'd, 'a> {
    catalog: CatalogReservation<'c, 'i, 'o>,
    detection: ValidationThresholdDetectionCollector<'d, 'a>,
    dependencies: &'d ValidationDependencySource<'a>,
    binding: Binding,
    counts: Vec<Purposes>,
    source_metadata_bytes: usize,
}

/// Complete owned first-pass counters and binding, without borrowing a read session.
/// This is preparation data, not evidence that the corresponding unit was committed.
/// ```compile_fail
/// let _: dx::application::validation_threshold_agreement::ValidationThresholdAgreementContinuation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Serialize)]
pub struct ValidationThresholdAgreementContinuation {
    version: &'static str,
    detection: ValidationThresholdDetectionContinuation,
    binding: Binding,
    counts: Vec<Purposes>,
}
impl ValidationThresholdAgreementContinuation {
    pub(super) fn prepared_prefix(&self) -> impl Serialize + '_ {
        (
            self.version,
            &self.binding,
            self.detection.prepared_prefix(),
            &self.counts,
        )
    }
    pub fn accepted_pages(&self) -> usize {
        self.detection.accepted_pages()
    }
    pub fn reference_visits(&self) -> usize {
        self.detection.reference_visits()
    }
    /// Only owned state; the caller separately reserves its actual catalog and inputs.
    pub fn retained_bytes(&self) -> Result<usize> {
        space(&[
            self.detection.retained_bytes()?,
            bytes(&(&self.binding, &self.counts))?,
            SCRATCH,
        ])
    }
    pub fn resume<'c, 'i, 'o, 'd, 'a>(
        self,
        source: &ValidationThresholdSource<'_, '_>,
        dependencies: &'d ValidationDependencySource<'a>,
        catalog: &'c ValidationProductCatalog<'i, 'o>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationThresholdAgreementCollector<'c, 'i, 'o, 'd, 'a>> {
        self.resume_bound(
            source,
            dependencies,
            CatalogReservation::Live(catalog),
            previous_visits,
            reserved,
            check,
        )
    }
    pub fn resume_frozen<'c, 'd, 'a>(
        self,
        source: &ValidationThresholdSource<'_, '_>,
        dependencies: &'d ValidationDependencySource<'a>,
        catalog: &'c ValidationFrozenThresholdCatalog,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationThresholdAgreementCollector<'c, 'static, 'static, 'd, 'a>> {
        self.resume_bound(
            source,
            dependencies,
            CatalogReservation::Frozen(catalog),
            previous_visits,
            reserved,
            check,
        )
    }
    fn resume_bound<'c, 'i, 'o, 'd, 'a>(
        self,
        source: &ValidationThresholdSource<'_, '_>,
        dependencies: &'d ValidationDependencySource<'a>,
        catalog: CatalogReservation<'c, 'i, 'o>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationThresholdAgreementCollector<'c, 'i, 'o, 'd, 'a>> {
        check()?;
        if previous_visits
            < self
                .reference_visits()
                .max(catalog.reference_visits())
                .max(source.reference_visits())
        {
            return Err(conflict("validation_threshold_agreement_reset_visits").into());
        }
        space(&[
            reserved,
            dependencies.working_bytes()?,
            catalog.retained_bytes(),
            source.retained_bytes(),
            self.retained_bytes()?,
            bytes(&self.binding)?,
            SCRATCH,
        ])?;
        let mut visits = previous_visits;
        if catalog.binding(source, &mut visits, check)? != self.binding {
            return Err(conflict("validation_threshold_agreement_continuation").into());
        }
        let detection = self.detection.resume(
            source,
            dependencies,
            visits,
            space(&[
                reserved,
                catalog.retained_bytes(),
                bytes(&(&self.binding, &self.counts))?,
                SCRATCH,
            ])?,
            check,
        )?;
        check()?;
        Ok(ValidationThresholdAgreementCollector {
            catalog,
            detection,
            dependencies,
            binding: self.binding,
            counts: self.counts,
            source_metadata_bytes: source.retained_bytes(),
        })
    }
}
impl<'c, 'i, 'o, 'd, 'a> ValidationThresholdAgreementCollector<'c, 'i, 'o, 'd, 'a> {
    pub fn into_continuation(self) -> ValidationThresholdAgreementContinuation {
        ValidationThresholdAgreementContinuation {
            version: "m4-validation-threshold-agreement-continuation-v1",
            detection: self.detection.into_continuation(),
            binding: self.binding,
            counts: self.counts,
        }
    }
    /// The borrowed catalog, complete source, counters and caller workspace share one budget.
    pub fn new(
        source: &ValidationThresholdSource<'_, '_>,
        dependencies: &'d ValidationDependencySource<'a>,
        catalog: &'c ValidationProductCatalog<'i, 'o>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        Self::new_bound(
            source,
            dependencies,
            CatalogReservation::Live(catalog),
            previous_visits,
            reserved,
            check,
        )
    }
    pub fn new_frozen(
        source: &ValidationThresholdSource<'_, '_>,
        dependencies: &'d ValidationDependencySource<'a>,
        catalog: &'c ValidationFrozenThresholdCatalog,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        Self::new_bound(
            source,
            dependencies,
            CatalogReservation::Frozen(catalog),
            previous_visits,
            reserved,
            check,
        )
    }
    fn new_bound(
        source: &ValidationThresholdSource<'_, '_>,
        dependencies: &'d ValidationDependencySource<'a>,
        catalog: CatalogReservation<'c, 'i, 'o>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        if previous_visits < catalog.reference_visits().max(source.reference_visits()) {
            return Err(conflict("validation_threshold_agreement_reset_visits").into());
        }
        space(&[
            reserved,
            dependencies.working_bytes()?,
            catalog.retained_bytes(),
            source.retained_bytes(),
            56 * 32 * 1024,
            SCRATCH,
        ])?;
        let mut visits = previous_visits;
        let binding = catalog.binding(source, &mut visits, check)?;
        let counts = empty(binding.contrasts.len());
        let metadata = bytes(&(&binding, &counts))?;
        let detection = ValidationThresholdDetectionCollector::new(
            source,
            dependencies,
            visits,
            space(&[
                reserved,
                catalog.retained_bytes(),
                metadata,
                metadata,
                SCRATCH,
            ])?,
            check,
        )?;
        check()?;
        Ok(Self {
            catalog,
            detection,
            dependencies,
            binding,
            counts,
            source_metadata_bytes: source.retained_bytes(),
        })
    }
    pub fn accepted_pages(&self) -> usize {
        self.detection.accepted_pages()
    }
    pub fn reference_visits(&self) -> usize {
        self.detection.reference_visits()
    }
    pub fn retained_bytes(&self) -> Result<usize> {
        space(&[
            self.catalog.retained_bytes(),
            self.detection.retained_bytes()?,
            bytes(&(&self.binding, &self.counts))?,
            SCRATCH,
        ])
    }
    pub fn accept(
        &mut self,
        page: &ValidationEvaluationPage,
        derived: &ValidationThresholdPage<'_>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        check()?;
        if derived.source_hash() != self.binding.threshold_source_hash
            || page.source_hash() != self.binding.main_source_hash
            || derived.original_source_hash() != page.source_hash()
            || derived.original_page_hash() != page.content_hash()
            || derived.rule_hash() != self.binding.rule_hash
            || derived.ordinal() != self.accepted_pages()
            || page.ordinal() != self.accepted_pages()
            || derived.starting_reference_visits() < self.reference_visits()
            || previous_visits < derived.reference_visits()
        {
            return Err(conflict("validation_threshold_agreement_original_page").into());
        }
        let metadata = bytes(&self.binding)?;
        let held = space(&[
            reserved,
            self.catalog.retained_bytes(),
            self.dependencies.working_bytes()?,
            self.source_metadata_bytes,
            self.detection.retained_bytes()?,
            metadata,
            metadata,
            bytes(page)?,
            derived.retained_bytes(),
            SCRATCH,
        ])?;
        let (next, visits) = stage(
            &self.counts,
            &self.binding.contrasts,
            derived.rows(),
            previous_visits,
            held,
            check,
        )?;
        let held = space(&[
            reserved,
            self.catalog.retained_bytes(),
            metadata,
            metadata,
            bytes(&self.counts)?,
            bytes(&next)?,
            SCRATCH,
        ])?;
        // Original source/row/scan proof and detection commit are the final fallible operation.
        self.detection.accept(page, derived, visits, held, check)?;
        self.counts = next;
        Ok(())
    }
    pub fn finish(
        &self,
        scan: &ValidationEvaluationScan,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationThresholdAgreementPopulation> {
        check()?;
        if previous_visits < self.reference_visits() {
            return Err(conflict("validation_threshold_agreement_reset_visits").into());
        }
        let mut visits = previous_visits;
        for purposes in &self.counts {
            let mut total = 0usize;
            for purpose in Purpose::ALL {
                tick(&mut visits, check)?;
                let counts = purposes
                    .get(&purpose)
                    .ok_or_else(|| conflict("validation_threshold_agreement_purpose"))?;
                if counts.decisions.values().sum::<usize>() != counts.cohorts.registered {
                    return Err(conflict("validation_threshold_agreement_denominator").into());
                }
                total += counts.cohorts.registered;
            }
            if total != scan.original_counts().registered {
                return Err(conflict("validation_threshold_agreement_complete_population").into());
            }
        }
        let metadata = bytes(&(&self.binding, &self.counts))?;
        let held = space(&[
            reserved,
            self.catalog.retained_bytes(),
            metadata,
            metadata,
            metadata,
            metadata,
            SCRATCH,
        ])?;
        let detection = self.detection.finish(scan, visits, held, check)?;
        space(&[
            reserved,
            self.catalog.retained_bytes(),
            self.dependencies.working_bytes()?,
            self.source_metadata_bytes,
            self.detection.retained_bytes()?,
            detection.retained_bytes(),
            metadata,
            metadata,
            metadata,
            SCRATCH,
        ])?;
        let content_hash = content_hash(&(
            VERSION,
            &self.binding,
            detection.content_hash(),
            &self.counts,
        ))?;
        let retained = space(&[detection.retained_bytes(), metadata, metadata, SCRATCH])?;
        check()?;
        Ok(ValidationThresholdAgreementPopulation {
            version: VERSION,
            binding: self.binding.clone(),
            detection,
            counts: self.counts.clone(),
            content_hash,
            retained,
        })
    }
}

#[cfg(test)]
#[path = "validation_threshold_agreement_tests.rs"]
mod tests;
