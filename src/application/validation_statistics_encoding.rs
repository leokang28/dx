//! Complete write data from actual planning inputs; never a physical receipt or worker authority.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    validation_planning_inventory::ValidationPlanningInventory,
    validation_preparation_document::{decode::decode_single_tree, hash},
    validation_preparation_encoding::encode,
    validation_product_catalog::ValidationProductCatalog,
    validation_registered_sources::RegistrationSourceCheck,
    validation_strata_inventory::ValidationStrataInventory,
    validation_work_plan::ValidationStatisticsPlan,
};
use crate::domain::{state_inputs::conflict, validation_rules::ValidationRules};
use serde::Serialize;
use std::sync::atomic::{AtomicUsize, Ordering};

pub const VALIDATION_STATISTICS_STORAGE_VERSION: &str = "m4-validation-statistics-storage-v1";
const SCRATCH: usize = 64 * 1024;

#[derive(Serialize)]
struct Body<'a> {
    version: &'static str,
    inventory: &'a ValidationPlanningInventory<'a>,
    catalog: &'a ValidationProductCatalog<'a, 'a>,
    strata: &'a ValidationStrataInventory<'a>,
    plan: &'a ValidationStatisticsPlan,
}

/// Immutable complete data, constructed only from the original opaque planning objects.
/// ```compile_fail
/// let _: dx::application::validation_statistics_encoding::ValidationStatisticsEncoding = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn change(p: &mut dx::application::validation_statistics_encoding::ValidationStatisticsEncoding) {
///     p.content().clear();
/// }
/// ```
#[derive(Debug)]
pub struct ValidationStatisticsEncoding {
    content: String,
    content_hash: String,
    protocol_hash: String,
    parent_hash: String,
    plan_hash: String,
    visits: usize,
    sources: usize,
    units: usize,
    coordination: usize,
}
impl ValidationStatisticsEncoding {
    /// `reserved` excludes plan and strata; strata already accounts for its complete
    /// catalog, original outcomes, populations and dependency graph.
    pub fn new(
        catalog: &ValidationProductCatalog<'_, '_>,
        strata: &ValidationStrataInventory<'_>,
        plan: &ValidationStatisticsPlan,
        previous_visits: usize,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<Self> {
        let meter = Meter::new(
            previous_visits,
            plan.reference_visits()
                .max(strata.reference_visits())
                .max(catalog.reference_visits()),
            check,
        )?;
        let tick = || meter.tick();
        let parent = catalog.inventory().parent();
        if plan.protocol_hash() != parent.protocol_hash()
            || plan.parent_hash() != parent.content_hash()
            || plan.catalog_hash() != catalog.content_hash()
            || plan.strata_hash() != strata.content_hash()
            || strata.catalog_hash() != catalog.content_hash()
            || plan.failed_dependency_sources() != catalog.failed_dependency_sources()
            || strata.failed_dependency_sources() != catalog.failed_dependency_sources()
            || plan.dependency_graph_hash() != strata.dependency_graph_hash()
            || plan.retry() != &catalog.request().retry
            || plan.coordination_units_upper_bound() != parent.coordination_units_upper_bound()
            || plan.total_work_units_upper_bound()
                != parent.check_statistics_capacity(plan.units().len())?
        {
            return Err(conflict("validation_statistics_encoding_originals").into());
        }
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                reserved,
                strata.retained_bytes(),
                plan.retained_bytes(),
                SCRATCH,
            ],
        )?;
        let body = Body {
            version: VALIDATION_STATISTICS_STORAGE_VERSION,
            inventory: catalog.inventory(),
            catalog,
            strata,
            plan,
        };
        let (content, content_hash) = encode_body(&body, held, &tick)?;
        let output = Self {
            content,
            content_hash,
            protocol_hash: parent.protocol_hash().into(),
            parent_hash: parent.content_hash().into(),
            plan_hash: plan.content_hash().into(),
            visits: 0,
            sources: catalog.inventory().sources().len(),
            units: plan.units().len(),
            coordination: plan.coordination_units_upper_bound(),
        };
        budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[held, output.retained_bytes()],
        )?;
        meter.tick()?;
        Ok(Self {
            visits: meter.visits(),
            ..output
        })
    }

    pub fn content(&self) -> &str {
        &self.content
    }
    pub(super) fn content_text(&self) -> &String {
        &self.content
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn protocol_hash(&self) -> &str {
        &self.protocol_hash
    }
    pub fn parent_hash(&self) -> &str {
        &self.parent_hash
    }
    pub fn plan_hash(&self) -> &str {
        &self.plan_hash
    }
    pub fn canonical_bytes(&self) -> usize {
        self.content.len()
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
    /// Counts come from the same original opaque plan as the complete body.
    pub(crate) fn storage_counts(&self) -> (usize, usize, usize) {
        (self.sources, self.units, self.coordination)
    }
    pub fn retained_bytes(&self) -> usize {
        self.content.capacity()
            + self.content_hash.capacity()
            + self.protocol_hash.capacity()
            + self.parent_hash.capacity()
            + self.plan_hash.capacity()
            + SCRATCH
    }

    /// Storage claims are checked against this full actual encoding. All borrowed source
    /// objects still alive belong in `reserved`; this encoding and saved text are charged here.
    /// A successful check does not reconstitute an executable plan or a physical receipt.
    pub fn verify_saved(
        &self,
        saved: &ValidationStoredStatisticsBody<'_>,
        previous_visits: usize,
        reserved: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<usize> {
        let meter = Meter::new(previous_visits, self.visits, check)?;
        let held = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[reserved, self.retained_bytes()],
        )?;
        verify_body(
            saved,
            &self.content_hash,
            self.canonical_bytes(),
            held,
            &|| meter.tick(),
        )?;
        meter.tick()?;
        Ok(meter.visits())
    }
}

/// Untrusted data only; the physical reader must separately bind the real parent and all rows.
pub struct ValidationStoredStatisticsBody<'a> {
    pub content: &'a String,
    pub content_hash: &'a str,
    pub canonical_bytes: usize,
}

fn encode_body(
    body: &impl Serialize,
    held: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<(String, String)> {
    check()?;
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let bytes = size(body, maximum)?;
    // Fixed-size output and two future driver buffers; JSON allocation is admitted separately.
    budget(maximum, &[held, bytes, bytes, bytes])?;
    let content = encode(body, bytes, check)?;
    let canonical = decode_single_tree(&content, held, check)?;
    let root = hash(&(VALIDATION_STATISTICS_STORAGE_VERSION, &canonical), check)?;
    check()?;
    Ok((content, root))
}

fn verify_body(
    saved: &ValidationStoredStatisticsBody<'_>,
    expected_hash: &str,
    expected_bytes: usize,
    held: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    check()?;
    if saved.content_hash != expected_hash || saved.canonical_bytes != expected_bytes {
        return Err(conflict("validation_statistics_document_identity").into());
    }
    let canonical = decode_single_tree(saved.content, held, check)?;
    if size(&canonical, ValidationRules::baseline().maximum_frozen_bytes)? != expected_bytes
        || hash(&(VALIDATION_STATISTICS_STORAGE_VERSION, &canonical), check)? != expected_hash
    {
        return Err(conflict("validation_statistics_document_body").into());
    }
    check()
}

struct Meter<'a> {
    visits: AtomicUsize,
    check: RegistrationSourceCheck<'a>,
}
impl<'a> Meter<'a> {
    fn new(previous: usize, minimum: usize, check: RegistrationSourceCheck<'a>) -> Result<Self> {
        check()?;
        if previous < minimum {
            return Err(conflict("validation_statistics_encoding_reset_visits").into());
        }
        let value = Self {
            visits: AtomicUsize::new(previous),
            check,
        };
        value.tick()?;
        Ok(value)
    }
    fn tick(&self) -> Result<()> {
        (self.check)()?;
        self.visits
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                n.checked_add(1)
                    .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
            })
            .map_err(|_| capacity("validation_statistics_encoding_visits"))?;
        Ok(())
    }
    fn visits(&self) -> usize {
        self.visits.load(Ordering::Relaxed)
    }
}

#[cfg(test)]
#[path = "validation_statistics_encoding_tests.rs"]
mod tests;
