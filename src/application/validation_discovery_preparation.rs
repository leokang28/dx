//! Original published detection/delay evidence for the source's final audit unit.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::{AppError, Result},
    validation_discovery::ValidationDiscoveryAudit,
    validation_input_preparation::Identity,
    validation_input_reads::{ValidationInputReader, ValidationInputUsage},
    validation_preparation_encoding::encode,
    validation_registered_sources::RegistrationSourceCheck,
    validation_source_preparation::preparation_usage_floor,
    validation_statistics_encoding::ValidationStatisticsEncoding,
    validation_statistics_inputs::{
        ValidationStatisticsInputQuery, ValidationStatisticsInputReader,
        ValidationStatisticsInputRepository,
    },
    validation_statistics_registration::{ValidationStatisticsQuery, ValidationStatisticsUsage},
    validation_work_plan::{
        ValidationStatisticsPlan, ValidationStatisticsWork, ValidationStatisticsWorkUnit,
    },
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
};
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;

const VERSION: &str = "m4-validation-discovery-preparation-v1";
const SCRATCH: usize = 65536;

pub struct ValidationDiscoveryPreparation<'a> {
    pub protocol_id: Uuid,
    pub source_index: usize,
    pub plan: &'a ValidationStatisticsPlan,
    pub encoding: &'a ValidationStatisticsEncoding,
    pub previous_usage: ValidationStatisticsUsage,
    /// Other live values, excluding the complete plan and encoding.
    pub reserved_bytes: usize,
    pub timeout_seconds: u32,
}

/// Original Summary evidence only. Completing a source also requires its original day/page,
/// diagnostics and calibration evidence; this value grants no receipt or SourceComplete.
/// ```compile_fail
/// let _: dx::application::validation_discovery_preparation::PreparedValidationDiscovery = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct PreparedValidationDiscovery {
    protocol_id: Uuid,
    source_index: usize,
    statistics_hash: String,
    plan_hash: String,
    unit_ordinal: usize,
    unit_hash: String,
    registered_samples: usize,
    discovery_hash: String,
    content: String,
    content_hash: String,
    retained: usize,
    usage: ValidationStatisticsUsage,
}
impl PreparedValidationDiscovery {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn statistics_hash(&self) -> &str {
        &self.statistics_hash
    }
    pub fn plan_hash(&self) -> &str {
        &self.plan_hash
    }
    pub fn unit_ordinal(&self) -> usize {
        self.unit_ordinal
    }
    pub fn unit_hash(&self) -> &str {
        &self.unit_hash
    }
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
    pub fn discovery_hash(&self) -> &str {
        &self.discovery_hash
    }
    pub fn content(&self) -> &str {
        &self.content
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.usage
    }
}

#[derive(Serialize)]
struct Body<'a, 'e> {
    version: &'static str,
    identity: Identity,
    statistics_hash: &'a str,
    plan_hash: &'a str,
    unit_ordinal: usize,
    unit_hash: &'a str,
    /// The frozen original policy, including every original purpose and unknown reason.
    original_policy: &'a ValidationDiscoveryAudit<'e>,
}

fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}

fn discovery_unit<'a>(
    units: &'a [ValidationStatisticsWorkUnit],
    source: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<&'a ValidationStatisticsWorkUnit> {
    let mut selected = None;
    for (ordinal, unit) in units.iter().enumerate() {
        check()?;
        match unit.work {
            ValidationStatisticsWork::SourceComplete { source_index } if source_index == source => {
                if unit.ordinal != ordinal || selected.replace(unit).is_some() {
                    return Err(conflict("validation_discovery_unit").into());
                }
            }
            ValidationStatisticsWork::FailedSource { source_index } if source_index == source => {
                return Err(conflict("validation_discovery_failed_source").into());
            }
            _ => {}
        }
    }
    check()?;
    selected.ok_or_else(|| conflict("validation_discovery_unit").into())
}

pub async fn prepare_validation_discovery(
    store: &impl ValidationStatisticsInputRepository,
    request: ValidationDiscoveryPreparation<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<PreparedValidationDiscovery> {
    check()?;
    let q = &request;
    q.previous_usage.validate()?;
    if !(1..=300).contains(&q.timeout_seconds)
        || q.plan.content_hash() != q.encoding.plan_hash()
        || q.plan.protocol_hash() != q.encoding.protocol_hash()
        || q.plan.parent_hash() != q.encoding.parent_hash()
        || q.previous_usage.reference_visits
            < q.encoding.reference_visits().max(q.plan.reference_visits())
    {
        return Err(conflict("validation_discovery_preparation_plan").into());
    }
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
    let reader = store
        .statistics_validation_inputs(
            ValidationStatisticsInputQuery {
                statistics: ValidationStatisticsQuery {
                    protocol_id: q.protocol_id,
                    expected: q.encoding,
                    reserved_bytes: space(&[q.reserved_bytes, q.plan.retained_bytes(), SCRATCH])?,
                    previous_source_bytes: q.previous_usage.source_bytes,
                    previous_visits: q.previous_usage.reference_visits,
                    timeout_seconds: timeout,
                },
                source_index: q.source_index,
            },
            &bounded,
        )
        .await?;
    let result = prepare(&reader, q, &bounded);
    // A semantic rejection still releases the original read snapshot.
    let closed = reader.close().await;
    let mut result = result?;
    let used = closed?;
    result.usage.source_bytes = used.source_bytes;
    result.usage.reference_visits = used.reference_visits;
    result.usage.validate()?;
    bounded()?;
    Ok(result)
}

fn prepare(
    reader: &(impl ValidationStatisticsInputReader + Sync),
    q: &ValidationDiscoveryPreparation<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<PreparedValidationDiscovery> {
    let raw = reader.input();
    reader.account_preparation(preparation_usage_floor(
        q.previous_usage,
        reader.statistics().durable_usage(),
        raw.usage()?,
    )?)?;
    let tick = || {
        check()?;
        reader.account_preparation(ValidationInputUsage {
            source_bytes: 0,
            reference_visits: 1,
        })
    };
    tick()?;
    let inputs = raw.inputs();
    let parent = inputs.registration().document().parent();
    if inputs.registration().job().id != q.protocol_id
        || inputs.source_index() != q.source_index
        || reader.statistics().protocol_id() != q.protocol_id
        || reader.statistics().content_hash() != q.encoding.content_hash()
        || reader.statistics().plan_hash() != q.plan.content_hash()
        || parent.protocol_hash() != q.plan.protocol_hash()
        || parent.content_hash() != q.plan.parent_hash()
        || q.plan.retry() != &inputs.registration().document().request().retry
    {
        return Err(conflict("validation_discovery_actual_plan").into());
    }
    let unit = discovery_unit(q.plan.units(), q.source_index, &tick)?;
    let held = space(&[
        q.reserved_bytes,
        q.plan.retained_bytes(),
        q.encoding.retained_bytes(),
        reader.statistics().retained_bytes(),
        inputs.registration().retained_bytes(),
        size(
            inputs.original().research(),
            ValidationRules::baseline().maximum_frozen_bytes,
        )?,
        SCRATCH,
    ])?;
    // The existing binder accounts the borrowed origin, complete Summary and its private models.
    // The protocol registration and original research are separate live owners above.
    let request = inputs.registration().document().request();
    let audit = ValidationDiscoveryAudit::bind(
        &request.manifest,
        inputs.scenario_id(),
        inputs.original().origin(),
        inputs.original().summary(),
        &request.rules,
        held,
        &tick,
    )?;
    if audit.source_hash() != inputs.source_hash() {
        return Err(conflict("validation_discovery_original_source").into());
    }
    let body = Body {
        version: VERSION,
        identity: Identity::from_inputs(inputs)?,
        statistics_hash: q.encoding.content_hash(),
        plan_hash: q.plan.content_hash(),
        unit_ordinal: unit.ordinal,
        unit_hash: &unit.content_hash,
        original_policy: &audit,
    };
    let bytes = size(&body, ValidationRules::baseline().maximum_frozen_bytes)?;
    space(&[
        q.reserved_bytes,
        q.plan.retained_bytes(),
        q.encoding.retained_bytes(),
        reader.statistics().retained_bytes(),
        inputs.retained_bytes(),
        bytes,
        bytes,
        bytes,
        bytes,
        bytes,
        SCRATCH,
    ])?;
    tick()?;
    let root = content_hash(&body)?;
    let content = encode(&body, bytes, &tick)?;
    let retained = space(&[content.capacity(), 4096])?;
    tick()?;
    let used = raw.usage()?;
    Ok(PreparedValidationDiscovery {
        protocol_id: q.protocol_id,
        source_index: q.source_index,
        statistics_hash: q.encoding.content_hash().into(),
        plan_hash: q.plan.content_hash().into(),
        unit_ordinal: unit.ordinal,
        unit_hash: unit.content_hash.clone(),
        registered_samples: audit.original_counts().registered,
        discovery_hash: audit.content_hash().into(),
        content,
        content_hash: root,
        retained,
        usage: ValidationStatisticsUsage {
            source_bytes: used.source_bytes,
            reference_visits: used.reference_visits,
            workspace_peak_bytes: ValidationRules::baseline().maximum_frozen_bytes,
        },
    })
}

#[cfg(test)]
#[path = "validation_discovery_preparation_tests.rs"]
mod tests;
