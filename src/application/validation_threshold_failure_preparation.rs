//! Complete actual terminal source for one fixed threshold failure unit.
use super::*;
use crate::application::{
    validation_dependency_inventory::ValidationDependencyScenarioBinding,
    validation_failed_source::{ValidationFailedSourceQuery, ValidationFailedSourceRepository},
    validation_manifest::{ValidationScenario, ValidationScenarioKind},
    validation_planning_failure::ValidationPlanningFailure,
    validation_preparation_document::{decode::decode, tree_space},
    validation_product_catalog::ValidationCatalogProduct as Product,
    validation_statistics_encoding::VALIDATION_STATISTICS_STORAGE_VERSION,
    validation_threshold_agreement::ValidationThresholdContrast,
};
use crate::domain::{
    validation_hypotheses::ValidationHypothesisScope, validation_scope::ValidationComponent,
};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};

const FAILURE_VERSION: &str = "m4-validation-threshold-failure-preparation-v1";

#[derive(Debug, Serialize)]
struct FailureScope {
    scenario: ValidationScenario,
    scope_index: usize,
    source_index: usize,
    scope_product_index: usize,
    contrasts: Vec<ValidationThresholdContrast>,
    failure_hash: String,
}

/// Full actual terminal source bound to a fixed threshold failure unit.
/// No successful page, detection/delay population or persistent receipt is granted.
/// ```compile_fail
/// let _: dx::application::validation_threshold_preparation::PreparedValidationThresholdFailure = serde_json::from_str("{}").unwrap();
/// ```
pub struct PreparedValidationThresholdFailure {
    protocol_id: Uuid,
    scope: FailureScope,
    unit_ordinal: usize,
    unit_hash: String,
    content: String,
    content_hash: String,
    read_at: DateTime<Utc>,
    retained: usize,
    usage: ValidationStatisticsUsage,
}
impl PreparedValidationThresholdFailure {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn scenario_id(&self) -> &str {
        &self.scope.scenario.scenario_id
    }
    pub fn scope_index(&self) -> usize {
        self.scope.scope_index
    }
    pub fn source_index(&self) -> usize {
        self.scope.source_index
    }
    pub fn unit_ordinal(&self) -> usize {
        self.unit_ordinal
    }
    pub fn unit_hash(&self) -> &str {
        &self.unit_hash
    }
    pub fn failure_hash(&self) -> &str {
        &self.scope.failure_hash
    }
    pub fn content(&self) -> &str {
        &self.content
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn read_at(&self) -> DateTime<Utc> {
        self.read_at
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.usage
    }
}

fn array(v: &Value) -> Result<&[Value]> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| conflict("validation_threshold_failure_array").into())
}
fn string(v: &Value) -> Result<&str> {
    v.as_str()
        .ok_or_else(|| conflict("validation_threshold_failure_text").into())
}
fn typed<T: serde::de::DeserializeOwned>(v: &Value) -> Result<T> {
    serde_json::from_value(v.clone())
        .map_err(|_| conflict("validation_threshold_failure_value").into())
}
fn json(v: impl Serialize) -> Result<Value> {
    serde_json::to_value(v).map_err(|_| conflict("validation_threshold_failure_value").into())
}
fn unique(values: &[Value], expected: &Value, check: Check<'_>) -> Result<usize> {
    let mut found = None;
    for (i, v) in values.iter().enumerate() {
        check()?;
        if v == expected && found.replace(i).is_some() {
            return Err(conflict("validation_threshold_failure_duplicate").into());
        }
    }
    found.ok_or_else(|| conflict("validation_threshold_failure_missing").into())
}

// Private JSON selector only. Authority comes from the opaque original encoding plus the
// actual failed-source repository; this metadata cannot construct a source capability.
fn select(
    body: &Value,
    scenario_id: &str,
    unit: &ValidationStatisticsWorkUnit,
    check: Check<'_>,
) -> Result<FailureScope> {
    let ValidationStatisticsWork::ThresholdFailedSource {
        scope_index,
        source_index,
    } = unit.work
    else {
        return Err(conflict("validation_threshold_failure_unit").into());
    };
    let catalog = &body["catalog"];
    let inventory = &body["inventory"];
    let parent = &inventory["parent"];
    let scenarios = array(&catalog["request"]["manifest"]["scenarios"])?;
    let mut scenario = None;
    for s in scenarios {
        check()?;
        if s["scenario_id"] == scenario_id
            && scenario.replace(typed::<ValidationScenario>(s)?).is_some()
        {
            return Err(conflict("validation_threshold_failure_scenario").into());
        }
    }
    let scenario = scenario.ok_or_else(|| conflict("validation_threshold_failure_scenario"))?;
    let ValidationScenarioKind::Threshold {
        main_scenario_id, ..
    } = &scenario.evaluation
    else {
        return Err(conflict("validation_threshold_failure_scenario").into());
    };
    let scopes = array(&catalog["contents"]["scopes"])?;
    let scope = scopes
        .get(scope_index)
        .ok_or_else(|| conflict("validation_threshold_failure_scope"))?;
    if scope["scope"]
        != json(ValidationHypothesisScope::ScenarioTest {
            scenario_id: scenario_id.into(),
        })?
        || scope["input_sources"] != json([source_index])?
        || scope["failed_input_sources"] != json([source_index])?
        || scope["no_alternative_selected"] != false
    {
        return Err(conflict("validation_threshold_failure_scope").into());
    }
    let mut alias = None;
    for value in array(&parent["scenarios"])? {
        check()?;
        if value["scenario_id"] == scenario_id && alias.replace(value).is_some() {
            return Err(conflict("validation_threshold_failure_alias").into());
        }
    }
    let expected_alias = json(ValidationDependencyScenarioBinding::ReusedMain { source_index })?;
    if alias.is_none_or(|v| v["binding"] != expected_alias) {
        return Err(conflict("validation_threshold_failure_alias").into());
    }
    let source = array(&inventory["sources"])?
        .get(source_index)
        .ok_or_else(|| conflict("validation_threshold_failure_source"))?;
    if source["kind"] != "failed" || source["source"]["scenario_id"] != *main_scenario_id {
        return Err(conflict("validation_threshold_failure_source").into());
    }
    let pairs: Vec<(ValidationComponent, ValidationComponent)> = typed(&scope["contrasts"])?;
    if pairs.is_empty()
        || pairs.len() > 56
        || pairs.iter().any(|(a, b)| a == b)
        || pairs.windows(2).any(|p| p[0] >= p[1])
    {
        return Err(conflict("validation_threshold_failure_contrasts").into());
    }
    let products = array(&catalog["contents"]["products"])?;
    let scope_product_index = unique(
        products,
        &json(Product::ScopeResult { scope_index })?,
        check,
    )?;
    let mut contrasts = Vec::with_capacity(pairs.len());
    let mut expected_products = vec![scope_product_index];
    for (candidate, baseline) in pairs {
        check()?;
        let product_index = unique(
            products,
            &json(Product::PairedTest {
                scope_index,
                candidate,
                baseline,
            })?,
            check,
        )?;
        expected_products.push(product_index);
        contrasts.push(ValidationThresholdContrast {
            candidate,
            baseline,
            product_index,
        });
    }
    expected_products.sort_unstable();
    if unit.products != expected_products {
        return Err(conflict("validation_threshold_failure_products").into());
    }
    Ok(FailureScope {
        scenario,
        scope_index,
        source_index,
        scope_product_index,
        contrasts,
        failure_hash: string(&source["source"]["content_hash"])?.into(),
    })
}

#[derive(Serialize)]
struct FailureBody<'a> {
    version: &'static str,
    protocol_id: Uuid,
    statistics_hash: &'a str,
    statistics_generation: i64,
    statistics_recorded_at: DateTime<Utc>,
    protocol_registered_at: DateTime<Utc>,
    plan_hash: &'a str,
    scope: &'a FailureScope,
    unit: &'a ValidationStatisticsWorkUnit,
    failure: &'a ValidationPlanningFailure,
}

pub async fn prepare_validation_threshold_failure(
    store: &impl ValidationFailedSourceRepository,
    q: ValidationThresholdPreparation<'_>,
    check: Check<'_>,
) -> Result<PreparedValidationThresholdFailure> {
    check()?;
    q.previous_usage.validate()?;
    if !(1..=300).contains(&q.timeout_seconds)
        || q.plan.content_hash() != q.encoding.plan_hash()
        || q.plan.protocol_hash() != q.encoding.protocol_hash()
        || q.plan.parent_hash() != q.encoding.parent_hash()
        || q.previous_usage.reference_visits
            < q.plan.reference_visits().max(q.encoding.reference_visits())
    {
        return Err(conflict("validation_threshold_failure_plan").into());
    }
    let unit = q
        .plan
        .units()
        .get(q.unit_ordinal)
        .filter(|u| u.ordinal == q.unit_ordinal)
        .ok_or_else(|| conflict("validation_threshold_failure_unit"))?;
    let timeout = q.timeout_seconds.min(q.plan.retry().unit_timeout_seconds);
    let deadline = Instant::now() + Duration::from_secs(timeout.into());
    let bounded = || {
        check()?;
        if Instant::now() >= deadline {
            Err(AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    let visits = AtomicUsize::new(q.previous_usage.reference_visits);
    let tick = || {
        bounded()?;
        visits
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                n.checked_add(1)
                    .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
            })
            .map_err(|_| {
                crate::application::history_inputs::capacity("validation_threshold_failure_visits")
            })?;
        Ok(())
    };
    let held = space(&[
        q.reserved_bytes,
        q.plan.retained_bytes(),
        q.encoding.retained_bytes(),
        SCRATCH,
    ])?;
    let scope = {
        let body = decode(
            q.encoding.content_text(),
            held - q.encoding.content_text().capacity(),
            &tick,
        )?;
        let c = &body["catalog"];
        let i = &body["inventory"];
        let p = &body["plan"];
        if string(&body["version"])? != VALIDATION_STATISTICS_STORAGE_VERSION
            || string(&c["version"])? != "m4-validation-product-catalog-v1"
            || string(&c["content_hash"])? != q.plan.catalog_hash()
            || string(&c["inventory_hash"])? != string(&i["content_hash"])?
            || string(&i["parent"]["content_hash"])? != q.plan.parent_hash()
            || string(&i["parent"]["protocol_hash"])? != q.plan.protocol_hash()
            || string(&p["content_hash"])? != q.plan.content_hash()
            || string(&p["catalog_hash"])? != q.plan.catalog_hash()
            || string(&p["protocol_hash"])? != q.plan.protocol_hash()
            || string(&p["parent_hash"])? != q.plan.parent_hash()
        {
            return Err(conflict("validation_threshold_failure_originals").into());
        }
        let scope = select(&body, q.scenario_id, unit, &tick)?;
        space(&[held, tree_space(&body, &tick)?, bytes(&scope)?, SCRATCH])?;
        scope
    };
    let before = ValidationStatisticsUsage {
        reference_visits: visits.load(Ordering::Relaxed),
        ..q.previous_usage
    };
    let actual = store
        .validation_failed_source(
            ValidationFailedSourceQuery {
                statistics: ValidationStatisticsQuery {
                    protocol_id: q.protocol_id,
                    expected: q.encoding,
                    reserved_bytes: space(&[
                        q.reserved_bytes,
                        q.plan.retained_bytes(),
                        bytes(&scope)?,
                        SCRATCH,
                    ])?,
                    previous_source_bytes: before.source_bytes,
                    previous_visits: before.reference_visits,
                    timeout_seconds: deadline
                        .saturating_duration_since(Instant::now())
                        .as_secs()
                        .max(1)
                        .min(timeout.into()) as u32,
                },
                source_index: scope.source_index,
            },
            &bounded,
        )
        .await?;
    bounded()?;
    let statistics = actual.statistics();
    if statistics.protocol_id() != q.protocol_id
        || statistics.content_hash() != q.encoding.content_hash()
        || statistics.plan_hash() != q.plan.content_hash()
        || actual.source_index() != scope.source_index
        || actual.failure().content_hash() != scope.failure_hash
    {
        return Err(conflict("validation_threshold_failure_actual").into());
    }
    let read = ValidationInputUsage {
        source_bytes: statistics.source_bytes_used(),
        reference_visits: statistics.reference_visits(),
    };
    let add = preparation_usage_floor(q.previous_usage, statistics.durable_usage(), read)?;
    let mut usage = ValidationStatisticsUsage {
        source_bytes: read.source_bytes.saturating_add(add.source_bytes),
        reference_visits: read.reference_visits.saturating_add(add.reference_visits),
        workspace_peak_bytes: ValidationRules::baseline().maximum_frozen_bytes,
    };
    usage.validate()?;
    visits.store(usage.reference_visits, Ordering::Relaxed);
    let body = FailureBody {
        version: FAILURE_VERSION,
        protocol_id: q.protocol_id,
        statistics_hash: q.encoding.content_hash(),
        statistics_generation: statistics.generation(),
        statistics_recorded_at: statistics.recorded_at(),
        protocol_registered_at: statistics.registered_at(),
        plan_hash: q.plan.content_hash(),
        scope: &scope,
        unit,
        failure: actual.failure(),
    };
    let (content, content_hash) = encoded(
        &body,
        space(&[held, actual.retained_bytes(), bytes(&scope)?, SCRATCH])?,
        &tick,
    )?;
    let retained = space(&[
        content.capacity(),
        bytes(&scope)?,
        unit.content_hash.capacity(),
        SCRATCH,
    ])?;
    tick()?;
    usage.reference_visits = visits.load(Ordering::Relaxed);
    Ok(PreparedValidationThresholdFailure {
        protocol_id: q.protocol_id,
        scope,
        unit_ordinal: unit.ordinal,
        unit_hash: unit.content_hash.clone(),
        content,
        content_hash,
        read_at: statistics.read_at(),
        retained,
        usage,
    })
}

#[cfg(test)]
#[path = "validation_threshold_failure_preparation_tests.rs"]
mod tests;
