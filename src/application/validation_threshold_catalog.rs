//! Compact threshold obligations projected from the complete original statistics encoding.
use super::*;
use crate::application::{
    research_samples::ResearchSampleCounts,
    validation_dependency_inventory::ValidationDependencyScenarioBinding,
    validation_preparation_document::{decode::decode, tree_space},
    validation_statistics_encoding::{
        VALIDATION_STATISTICS_STORAGE_VERSION, ValidationStatisticsEncoding,
    },
    validation_work_plan::ValidationStatisticsPlan,
};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Original frozen catalog metadata. It grants no receipt, page body or publication authority.
/// ```compile_fail
/// let _: dx::application::validation_threshold_agreement::ValidationFrozenThresholdCatalog = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationFrozenThresholdCatalog {
    version: &'static str,
    statistics_hash: String,
    plan_hash: String,
    catalog_hash: String,
    protocol_hash: String,
    scenario_id: String,
    scope_index: usize,
    source_index: usize,
    scope_product_index: usize,
    main_source_hash: String,
    model_set_hash: String,
    original_counts: ResearchSampleCounts,
    contrasts: Vec<ValidationThresholdContrast>,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}

impl ValidationFrozenThresholdCatalog {
    pub fn from_encoding(
        encoding: &ValidationStatisticsEncoding,
        plan: &ValidationStatisticsPlan,
        scenario_id: &str,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        if plan.content_hash() != encoding.plan_hash()
            || plan.protocol_hash() != encoding.protocol_hash()
            || plan.parent_hash() != encoding.parent_hash()
            || previous_visits < encoding.reference_visits().max(plan.reference_visits())
        {
            return Err(conflict("validation_threshold_frozen_plan").into());
        }
        let visits = AtomicUsize::new(previous_visits);
        let metered = || {
            check()?;
            visits
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                    n.checked_add(1)
                        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
                })
                .map_err(|_| capacity("validation_threshold_frozen_visits"))?;
            Ok(())
        };
        let held = space(&[
            reserved,
            plan.retained_bytes(),
            encoding.retained_bytes(),
            SCRATCH,
        ])?;
        // The decoder separately charges the borrowed text. All remaining encoding metadata
        // stays reserved, and its three-tree allowance covers the small typed projection.
        let body = decode(
            encoding.content_text(),
            held - encoding.content_text().capacity(),
            &metered,
        )?;
        let roots = Roots {
            statistics: encoding.content_hash(),
            plan: plan.content_hash(),
            catalog: plan.catalog_hash(),
            protocol: plan.protocol_hash(),
            parent: plan.parent_hash(),
        };
        let mut out = select(&body, roots, scenario_id, &metered)?;
        out.retained = space(&[bytes(&out)?, SCRATCH])?;
        space(&[held, tree_space(&body, &metered)?, out.retained])?;
        metered()?;
        out.visits = visits.load(Ordering::Relaxed);
        Ok(out)
    }
    pub fn statistics_hash(&self) -> &str {
        &self.statistics_hash
    }
    pub fn plan_hash(&self) -> &str {
        &self.plan_hash
    }
    pub fn catalog_hash(&self) -> &str {
        &self.catalog_hash
    }
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }
    pub fn scope_index(&self) -> usize {
        self.scope_index
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn contrasts(&self) -> &[ValidationThresholdContrast] {
        &self.contrasts
    }
    pub fn scope_product_index(&self) -> usize {
        self.scope_product_index
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }

    pub(super) fn binding(
        &self,
        source: &ValidationThresholdSource<'_, '_>,
        visits: &mut usize,
        check: Check<'_>,
    ) -> Result<Binding> {
        tick(visits, check)?;
        if source.scenario_id() != self.scenario_id
            || source.main().content_hash() != self.main_source_hash
            || source.main().models.content_hash() != self.model_set_hash
            || source.main().view().original.counts != self.original_counts
        {
            return Err(conflict("validation_threshold_agreement_original").into());
        }
        for _ in &self.contrasts {
            tick(visits, check)?;
        }
        Ok(Binding {
            catalog_hash: self.catalog_hash.clone(),
            protocol_hash: self.protocol_hash.clone(),
            scenario_id: self.scenario_id.clone(),
            scope_index: self.scope_index,
            source_index: self.source_index,
            scope_product_index: self.scope_product_index,
            threshold_source_hash: source.content_hash().into(),
            main_source_hash: self.main_source_hash.clone(),
            rule_hash: source.rule().content_hash().into(),
            contrasts: self.contrasts.clone(),
        })
    }
}

struct Roots<'a> {
    statistics: &'a str,
    plan: &'a str,
    catalog: &'a str,
    protocol: &'a str,
    parent: &'a str,
}
fn array(value: &Value) -> Result<&[Value]> {
    value
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| conflict("validation_threshold_frozen_array").into())
}
fn text(value: &Value) -> Result<&str> {
    value
        .as_str()
        .ok_or_else(|| conflict("validation_threshold_frozen_text").into())
}
fn value(value: impl Serialize) -> Result<Value> {
    serde_json::to_value(value).map_err(|_| conflict("validation_threshold_frozen_encoding").into())
}
fn decode_value<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T> {
    serde_json::from_value(value.clone())
        .map_err(|_| conflict("validation_threshold_frozen_value").into())
}
fn unique(values: &[Value], predicate: impl Fn(&Value) -> bool, check: Check<'_>) -> Result<usize> {
    let mut found = None;
    for (index, value) in values.iter().enumerate() {
        check()?;
        if predicate(value) && found.replace(index).is_some() {
            return Err(conflict("validation_threshold_frozen_duplicate").into());
        }
    }
    found.ok_or_else(|| conflict("validation_threshold_frozen_missing").into())
}

// This scalar selector does not grant authority by itself. Its only public caller takes
// the opaque complete encoding and plan; no arbitrary JSON constructor is exposed.
fn select(
    body: &Value,
    roots: Roots<'_>,
    scenario: &str,
    check: Check<'_>,
) -> Result<ValidationFrozenThresholdCatalog> {
    check()?;
    let catalog = &body["catalog"];
    let inventory = &body["inventory"];
    let parent = &inventory["parent"];
    let plan = &body["plan"];
    if text(&body["version"])? != VALIDATION_STATISTICS_STORAGE_VERSION
        || text(&catalog["version"])? != "m4-validation-product-catalog-v1"
        || text(&catalog["content_hash"])? != roots.catalog
        || text(&catalog["inventory_hash"])? != text(&inventory["content_hash"])?
        || text(&parent["content_hash"])? != roots.parent
        || text(&parent["protocol_hash"])? != roots.protocol
        || text(&plan["content_hash"])? != roots.plan
        || text(&plan["catalog_hash"])? != roots.catalog
        || text(&plan["protocol_hash"])? != roots.protocol
        || text(&plan["parent_hash"])? != roots.parent
    {
        return Err(conflict("validation_threshold_frozen_originals").into());
    }
    let scenarios = array(&catalog["request"]["manifest"]["scenarios"])?;
    let declared = &scenarios[unique(scenarios, |s| s["scenario_id"] == scenario, check)?];
    if declared["evaluation"]["kind"] != "threshold" {
        return Err(conflict("validation_threshold_scenario_kind").into());
    }
    let scopes = array(&catalog["contents"]["scopes"])?;
    let wanted = value(ValidationHypothesisScope::ScenarioTest {
        scenario_id: scenario.into(),
    })?;
    let scope_index = unique(scopes, |s| s["scope"] == wanted, check)?;
    let scope = &scopes[scope_index];
    let sources = array(&scope["input_sources"])?;
    if sources.len() != 1
        || !array(&scope["failed_input_sources"])?.is_empty()
        || scope["no_alternative_selected"] != false
    {
        return Err(conflict("validation_threshold_agreement_source").into());
    }
    let source_index: usize = decode_value(&sources[0])?;
    let aliases = array(&parent["scenarios"])?;
    let alias = &aliases[unique(aliases, |s| s["scenario_id"] == scenario, check)?];
    if alias["binding"] != value(ValidationDependencyScenarioBinding::ReusedMain { source_index })?
    {
        return Err(conflict("validation_threshold_frozen_alias").into());
    }
    let source = array(&inventory["sources"])?
        .get(source_index)
        .ok_or_else(|| conflict("validation_threshold_agreement_publication"))?;
    if source["kind"] != "published" {
        return Err(conflict("validation_threshold_agreement_publication").into());
    }
    let source = &source["source"];
    let pairs: Vec<Pair> = decode_value(&scope["contrasts"])?;
    if pairs.is_empty()
        || pairs.len() > 56
        || pairs.iter().any(|(a, b)| a == b)
        || pairs.windows(2).any(|w| w[0] >= w[1])
    {
        return Err(conflict("validation_threshold_agreement_contrast_order").into());
    }
    let products = array(&catalog["contents"]["products"])?;
    let product = |p: Product| -> Result<usize> {
        let wanted = value(p)?;
        unique(products, |p| p == &wanted, check)
    };
    let scope_product_index = product(Product::ScopeResult { scope_index })?;
    let mut contrasts = Vec::with_capacity(pairs.len());
    for (candidate, baseline) in pairs {
        check()?;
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
    check()?;
    Ok(ValidationFrozenThresholdCatalog {
        version: "m4-validation-frozen-threshold-catalog-v1",
        statistics_hash: roots.statistics.into(),
        plan_hash: roots.plan.into(),
        catalog_hash: roots.catalog.into(),
        protocol_hash: roots.protocol.into(),
        scenario_id: scenario.into(),
        scope_index,
        source_index,
        scope_product_index,
        main_source_hash: text(&source["source_hash"])?.into(),
        model_set_hash: text(&source["model_set_hash"])?.into(),
        original_counts: decode_value(&source["original_counts"])?,
        contrasts,
        retained: 0,
        visits: 0,
    })
}

#[cfg(test)]
#[path = "validation_threshold_catalog_tests.rs"]
mod tests;
