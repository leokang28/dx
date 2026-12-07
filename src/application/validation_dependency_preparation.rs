//! The fixed complete dependency unit, before threshold and metric work.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::{AppError, Result},
    history_inputs::capacity,
    validation_dependency_graph::{
        ValidationDependencyGraphState, prepare_validation_dependency_graph,
    },
    validation_dependency_inputs::{
        ValidationDependencyInputRepository, VerifiedValidationDependencyInputs,
    },
    validation_input_reads::ValidationInputUsage,
    validation_preparation_document::{decode::decode_single_tree, tree_space},
    validation_preparation_encoding::encode,
    validation_product_catalog::ValidationCatalogProduct,
    validation_registered_sources::RegistrationSourceCheck,
    validation_source_preparation::preparation_usage_floor,
    validation_statistics_encoding::{
        VALIDATION_STATISTICS_STORAGE_VERSION, ValidationStatisticsEncoding,
    },
    validation_statistics_registration::{ValidationStatisticsQuery, ValidationStatisticsUsage},
    validation_work_plan::{
        ValidationStatisticsPlan, ValidationStatisticsWork, ValidationStatisticsWorkUnit,
    },
};
use crate::domain::{
    episode_contract::digest, policy::content_hash, state_inputs::conflict,
    validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use uuid::Uuid;

const VERSION: &str = "m4-validation-complete-dependencies-preparation-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = RegistrationSourceCheck<'a>;
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn bytes(value: &impl Serialize) -> Result<usize> {
    size(value, ValidationRules::baseline().maximum_frozen_bytes)
}

pub struct ValidationDependencyPreparation<'a> {
    pub protocol_id: Uuid,
    pub plan: &'a ValidationStatisticsPlan,
    pub encoding: &'a ValidationStatisticsEncoding,
    pub unit_ordinal: usize,
    pub previous_usage: ValidationStatisticsUsage,
    /// Other live objects, excluding this operation's plan, encoding and actual inputs.
    pub reserved_bytes: usize,
    pub timeout_seconds: u32,
}

#[derive(Debug, Serialize)]
struct Obligation {
    product_index: usize,
    source_count: usize,
    dependency_graph_hash: Option<String>,
    failed_source_indices: Vec<usize>,
}
#[derive(Debug, Serialize)]
struct Binding {
    protocol_id: Uuid,
    statistics_hash: String,
    plan_hash: String,
    statistics_generation: i64,
    statistics_recorded_at: DateTime<Utc>,
    protocol_registered_at: DateTime<Utc>,
}
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Outcome<'a> {
    Complete {
        graph: &'a ValidationDependencyGraphState,
    },
    Unavailable {
        failed_source_indices: &'a [usize],
    },
}
#[derive(Serialize)]
struct Body<'a, S: Serialize> {
    version: &'static str,
    binding: &'a Binding,
    unit: &'a ValidationStatisticsWorkUnit,
    obligation: &'a Obligation,
    sources: S,
    outcome: Outcome<'a>,
}

/// Complete original bodies and fixed representatives, or explicit whole-graph unavailability.
/// Preparing this value neither commits a work receipt nor grants current worker ownership.
/// ```compile_fail
/// let _: dx::application::validation_dependency_preparation::PreparedValidationDependencies = serde_json::from_str("{}").unwrap();
/// ```
pub struct PreparedValidationDependencies {
    binding: Binding,
    obligation: Obligation,
    unit_ordinal: usize,
    unit_hash: String,
    content: String,
    content_hash: String,
    inputs: VerifiedValidationDependencyInputs,
    graph: Option<ValidationDependencyGraphState>,
    usage: ValidationStatisticsUsage,
    retained: usize,
}
impl PreparedValidationDependencies {
    pub fn protocol_id(&self) -> Uuid {
        self.binding.protocol_id
    }
    pub fn unit_ordinal(&self) -> usize {
        self.unit_ordinal
    }
    pub fn unit_hash(&self) -> &str {
        &self.unit_hash
    }
    pub fn content(&self) -> &str {
        &self.content
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn dependency_graph_hash(&self) -> Option<&str> {
        self.graph.as_ref().map(|g| g.content_hash())
    }
    pub fn failed_source_indices(&self) -> &[usize] {
        &self.obligation.failed_source_indices
    }
    pub fn inputs(&self) -> &VerifiedValidationDependencyInputs {
        &self.inputs
    }
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.usage
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    /// Keep full typed inputs for later metrics without a temporary inventory borrow or JSON claim.
    /// This consumes preparation metadata; the caller retains cumulative usage and preparation identity.
    pub fn into_parts(
        self,
    ) -> (
        VerifiedValidationDependencyInputs,
        Option<ValidationDependencyGraphState>,
    ) {
        (self.inputs, self.graph)
    }
}

fn array(v: &Value) -> Result<&[Value]> {
    v.as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| conflict("validation_dependency_unit_array").into())
}
fn text(v: &Value) -> Result<&str> {
    v.as_str()
        .ok_or_else(|| conflict("validation_dependency_unit_text").into())
}
fn value(v: impl Serialize) -> Result<Value> {
    serde_json::to_value(v).map_err(|_| conflict("validation_dependency_unit_value").into())
}

// This selects obligations from an original opaque encoding. It never constructs source authority.
fn select(
    body: &Value,
    unit: &ValidationStatisticsWorkUnit,
    sources: usize,
    graph: Option<&str>,
    failures: &[usize],
    check: Check<'_>,
) -> Result<Obligation> {
    check()?;
    if !matches!(unit.work, ValidationStatisticsWork::CompleteDependencies) {
        return Err(conflict("validation_dependency_unit_kind").into());
    }
    if sources == 0
        || sources > 16
        || failures.windows(2).any(|v| v[0] >= v[1])
        || failures.last().is_some_and(|i| *i >= sources)
        || graph.is_some() != failures.is_empty()
        || graph.is_some_and(|h| !digest(h))
    {
        return Err(conflict("validation_dependency_unit_scope").into());
    }
    let contents = &body["catalog"]["contents"];
    let original = array(&body["inventory"]["sources"])?;
    if original.len() != sources
        || contents["dependency_source_indices"] != value((0..sources).collect::<Vec<_>>())?
        || contents["failed_dependency_sources"] != value(failures)?
        || body["strata"]["failed_dependency_sources"] != value(failures)?
        || body["strata"]["dependency_graph_hash"] != value(graph)?
    {
        return Err(conflict("validation_dependency_unit_scope").into());
    }
    for (index, original) in original.iter().enumerate() {
        check()?;
        let expected = if failures.binary_search(&index).is_ok() {
            "failed"
        } else {
            "published"
        };
        if text(&original["kind"])? != expected {
            return Err(conflict("validation_dependency_unit_source_outcome").into());
        }
    }
    let expected = value(ValidationCatalogProduct::CompleteDependencies)?;
    let mut product = None;
    for (index, item) in array(&contents["products"])?.iter().enumerate() {
        check()?;
        if item == &expected && product.replace(index).is_some() {
            return Err(conflict("validation_dependency_unit_product").into());
        }
    }
    let product = product.ok_or_else(|| conflict("validation_dependency_unit_product"))?;
    if unit.products != [product] {
        return Err(conflict("validation_dependency_unit_product").into());
    }
    check()?;
    Ok(Obligation {
        product_index: product,
        source_count: sources,
        dependency_graph_hash: graph.map(str::to_owned),
        failed_source_indices: failures.to_vec(),
    })
}

pub async fn prepare_validation_dependencies(
    store: &impl ValidationDependencyInputRepository,
    q: ValidationDependencyPreparation<'_>,
    check: Check<'_>,
) -> Result<PreparedValidationDependencies> {
    check()?;
    q.previous_usage.validate()?;
    if !(1..=300).contains(&q.timeout_seconds)
        || q.protocol_id.is_nil()
        || q.plan.content_hash() != q.encoding.plan_hash()
        || q.plan.protocol_hash() != q.encoding.protocol_hash()
        || q.plan.parent_hash() != q.encoding.parent_hash()
        || q.previous_usage.reference_visits
            < q.plan.reference_visits().max(q.encoding.reference_visits())
    {
        return Err(conflict("validation_dependency_unit_plan").into());
    }
    let unit = q
        .plan
        .units()
        .get(q.unit_ordinal)
        .filter(|u| u.ordinal == q.unit_ordinal)
        .ok_or_else(|| conflict("validation_dependency_unit_ordinal"))?;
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
            .map_err(|_| capacity("validation_dependency_unit_visits"))?;
        Ok(())
    };
    let held = space(&[
        q.reserved_bytes,
        q.plan.retained_bytes(),
        q.encoding.retained_bytes(),
        SCRATCH,
    ])?;
    let obligation = {
        let body = decode_single_tree(
            q.encoding.content_text(),
            held - q.encoding.content_text().capacity(),
            &tick,
        )?;
        let c = &body["catalog"];
        let i = &body["inventory"];
        let p = &body["plan"];
        let strata = &body["strata"];
        if text(&body["version"])? != VALIDATION_STATISTICS_STORAGE_VERSION
            || text(&c["version"])? != "m4-validation-product-catalog-v1"
            || text(&c["content_hash"])? != q.plan.catalog_hash()
            || text(&c["inventory_hash"])? != text(&i["content_hash"])?
            || text(&i["parent"]["content_hash"])? != q.plan.parent_hash()
            || text(&i["parent"]["protocol_hash"])? != q.plan.protocol_hash()
            || text(&p["content_hash"])? != q.plan.content_hash()
            || text(&p["catalog_hash"])? != q.plan.catalog_hash()
            || text(&p["protocol_hash"])? != q.plan.protocol_hash()
            || text(&p["parent_hash"])? != q.plan.parent_hash()
            || text(&strata["catalog_hash"])? != q.plan.catalog_hash()
            || text(&strata["content_hash"])? != q.plan.strata_hash()
        {
            return Err(conflict("validation_dependency_unit_originals").into());
        }
        let out = select(
            &body,
            unit,
            q.encoding.storage_counts().0,
            q.plan.dependency_graph_hash(),
            q.plan.failed_dependency_sources(),
            &tick,
        )?;
        space(&[held, tree_space(&body, &tick)?, bytes(&out)?, SCRATCH])?;
        out
    };
    let own = space(&[held, bytes(&obligation)?, SCRATCH])?;
    let inputs = Box::pin(
        store.validation_dependency_inputs(
            ValidationStatisticsQuery {
                protocol_id: q.protocol_id,
                expected: q.encoding,
                reserved_bytes: own - q.encoding.retained_bytes(),
                previous_source_bytes: q.previous_usage.source_bytes,
                previous_visits: visits.load(Ordering::Relaxed),
                timeout_seconds: deadline
                    .saturating_duration_since(Instant::now())
                    .as_secs()
                    .max(1)
                    .min(timeout.into()) as u32,
            },
            &bounded,
        ),
    )
    .await?;
    bounded()?;
    let statistics = inputs.statistics();
    if statistics.protocol_id() != q.protocol_id
        || statistics.content_hash() != q.encoding.content_hash()
        || statistics.plan_hash() != q.plan.content_hash()
        || statistics.source_count() != obligation.source_count
        || inputs
            .failures()
            .iter()
            .map(|f| f.source_index())
            .collect::<Vec<_>>()
            != obligation.failed_source_indices
    {
        return Err(conflict("validation_dependency_unit_actual").into());
    }
    let read = ValidationInputUsage {
        source_bytes: statistics.source_bytes_used(),
        reference_visits: statistics.reference_visits(),
    };
    // Raise the original caller prefix, preserving both pre-read selection and physical read costs.
    let extra = preparation_usage_floor(q.previous_usage, statistics.durable_usage(), read)?;
    let mut usage = ValidationStatisticsUsage {
        source_bytes: budget(
            ValidationRules::baseline().maximum_source_bytes,
            &[read.source_bytes, extra.source_bytes],
        )?,
        reference_visits: budget(
            ValidationRules::baseline().maximum_visits,
            &[read.reference_visits, extra.reference_visits],
        )?,
        workspace_peak_bytes: ValidationRules::baseline().maximum_frozen_bytes,
    };
    usage.validate()?;
    visits.store(usage.reference_visits, Ordering::Relaxed);
    let graph = match inputs.inventory(own, &tick)? {
        Some(inventory) => {
            let graph_held = space(&[own, inputs.inventory_owner_bytes()?])?;
            let graph = prepare_validation_dependency_graph(&inventory, graph_held, &tick)?;
            if Some(graph.content_hash()) != obligation.dependency_graph_hash.as_deref() {
                return Err(conflict("validation_dependency_unit_graph").into());
            }
            Some(graph.into_state(graph_held, &tick)?)
        }
        None if !obligation.failed_source_indices.is_empty() => None,
        None => return Err(conflict("validation_dependency_unit_graph").into()),
    };
    let binding = Binding {
        protocol_id: q.protocol_id,
        statistics_hash: q.encoding.content_hash().into(),
        plan_hash: q.plan.content_hash().into(),
        statistics_generation: statistics.generation(),
        statistics_recorded_at: statistics.recorded_at(),
        protocol_registered_at: statistics.registered_at(),
    };
    let live = space(&[
        own,
        inputs.retained_bytes(),
        graph.as_ref().map_or(0, |g| g.retained_bytes()),
        bytes(&binding)?,
        SCRATCH,
    ])?;
    let body = Body {
        version: VERSION,
        binding: &binding,
        unit,
        obligation: &obligation,
        sources: inputs.contents(),
        outcome: match &graph {
            Some(graph) => Outcome::Complete { graph },
            None => Outcome::Unavailable {
                failed_source_indices: &obligation.failed_source_indices,
            },
        },
    };
    let n = bytes(&body)?;
    space(&[live, n, n, n, n, SCRATCH])?;
    tick()?;
    let content_hash = content_hash(&body)?;
    let content = encode(&body, n, &tick)?;
    drop(body);
    let retained = space(&[
        inputs.retained_bytes(),
        graph.as_ref().map_or(0, |g| g.retained_bytes()),
        bytes(&binding)?,
        bytes(&obligation)?,
        content.capacity(),
        unit.content_hash.capacity(),
        64,
        SCRATCH,
    ])?;
    tick()?;
    usage.reference_visits = visits.load(Ordering::Relaxed);
    Ok(PreparedValidationDependencies {
        binding,
        obligation,
        unit_ordinal: unit.ordinal,
        unit_hash: unit.content_hash.clone(),
        content,
        content_hash,
        inputs,
        graph,
        usage,
        retained,
    })
}

#[cfg(test)]
#[path = "validation_dependency_preparation_tests.rs"]
mod tests;
