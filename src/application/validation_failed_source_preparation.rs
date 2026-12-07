//! Complete original terminal fact bound to its original FailedSource unit; never an empty success.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::{AppError, Result},
    validation_failed_source::{ValidationFailedSourceQuery, ValidationFailedSourceRepository},
    validation_input_reads::ValidationInputUsage,
    validation_planning_failure::ValidationPlanningFailure,
    validation_preparation_encoding::encode,
    validation_registered_sources::RegistrationSourceCheck,
    validation_source_preparation::preparation_usage_floor,
    validation_statistics_encoding::ValidationStatisticsEncoding,
    validation_statistics_registration::{ValidationStatisticsQuery, ValidationStatisticsUsage},
    validation_work_plan::{
        ValidationStatisticsPlan, ValidationStatisticsWork, ValidationStatisticsWorkUnit,
    },
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
};
use serde::Serialize;
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};
use uuid::Uuid;
const SCRATCH: usize = 65536;

pub struct ValidationFailedSourcePreparation<'a> {
    pub protocol_id: Uuid,
    pub source_index: usize,
    pub plan: &'a ValidationStatisticsPlan,
    pub encoding: &'a ValidationStatisticsEncoding,
    pub previous_usage: ValidationStatisticsUsage,
    /// Other live objects, excluding the complete plan and encoding.
    pub reserved_bytes: usize,
    pub timeout_seconds: u32,
}

/// Full original failure and unit identity, not a physical receipt or owned commit.
/// ```compile_fail
/// let _: dx::application::validation_failed_source_preparation::PreparedValidationFailedSource = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct PreparedValidationFailedSource {
    protocol_id: Uuid,
    source_index: usize,
    statistics_hash: String,
    plan_hash: String,
    unit_ordinal: usize,
    unit_hash: String,
    failure_hash: String,
    content: String,
    content_hash: String,
    retained: usize,
    usage: ValidationStatisticsUsage,
}
impl PreparedValidationFailedSource {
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
    pub fn failure_hash(&self) -> &str {
        &self.failure_hash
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
struct Body<'a> {
    version: &'static str,
    protocol_id: Uuid,
    source_index: usize,
    statistics_hash: &'a str,
    plan_hash: &'a str,
    unit_ordinal: usize,
    unit_hash: &'a str,
    failure: &'a ValidationPlanningFailure,
}
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}

fn failed_unit<'a>(
    units: &'a [ValidationStatisticsWorkUnit],
    selected: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<&'a ValidationStatisticsWorkUnit> {
    let mut found = None;
    for (ordinal, unit) in units.iter().enumerate() {
        check()?;
        match unit.work {
            ValidationStatisticsWork::FailedSource { source_index } if source_index == selected => {
                if unit.ordinal != ordinal || found.replace(unit).is_some() {
                    return Err(conflict("validation_failed_source_unit").into());
                }
            }
            ValidationStatisticsWork::OriginalDay { source_index, .. }
            | ValidationStatisticsWork::EvaluationPage { source_index, .. }
            | ValidationStatisticsWork::SourceRawDiagnostics { source_index, .. }
            | ValidationStatisticsWork::Calibration { source_index, .. }
            | ValidationStatisticsWork::SourceComplete { source_index }
                if source_index == selected =>
            {
                return Err(conflict("validation_failed_source_successful_work").into());
            }
            _ => {}
        }
    }
    check()?;
    found.ok_or_else(|| conflict("validation_failed_source_unit").into())
}

pub async fn prepare_validation_failed_source(
    store: &impl ValidationFailedSourceRepository,
    q: ValidationFailedSourcePreparation<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<PreparedValidationFailedSource> {
    check()?;
    q.previous_usage.validate()?;
    if !(1..=300).contains(&q.timeout_seconds)
        || q.plan.content_hash() != q.encoding.plan_hash()
        || q.plan.protocol_hash() != q.encoding.protocol_hash()
        || q.plan.parent_hash() != q.encoding.parent_hash()
        || q.previous_usage.reference_visits
            < q.plan.reference_visits().max(q.encoding.reference_visits())
    {
        return Err(conflict("validation_failed_source_preparation_plan").into());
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
    let visits = AtomicUsize::new(q.previous_usage.reference_visits);
    let tick = || {
        bounded()?;
        visits
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                n.checked_add(1)
                    .filter(|v| *v <= ValidationRules::baseline().maximum_visits)
            })
            .map_err(|_| super::history_inputs::capacity("validation_failed_source_visits"))?;
        Ok(())
    };
    let unit = failed_unit(q.plan.units(), q.source_index, &tick)?;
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
                    reserved_bytes: space(&[q.reserved_bytes, q.plan.retained_bytes(), SCRATCH])?,
                    previous_source_bytes: before.source_bytes,
                    previous_visits: before.reference_visits,
                    timeout_seconds: timeout,
                },
                source_index: q.source_index,
            },
            &bounded,
        )
        .await?;
    bounded()?;
    let statistics = actual.statistics();
    if statistics.protocol_id() != q.protocol_id
        || actual.source_index() != q.source_index
        || statistics.content_hash() != q.encoding.content_hash()
        || statistics.plan_hash() != q.plan.content_hash()
    {
        return Err(conflict("validation_failed_source_actual_plan").into());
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
    tick()?;
    let body = Body {
        version: "m4-validation-failed-source-preparation-v1",
        protocol_id: q.protocol_id,
        source_index: q.source_index,
        statistics_hash: q.encoding.content_hash(),
        plan_hash: q.plan.content_hash(),
        unit_ordinal: unit.ordinal,
        unit_hash: &unit.content_hash,
        failure: actual.failure(),
    };
    let bytes = size(&body, ValidationRules::baseline().maximum_frozen_bytes)?;
    space(&[
        q.reserved_bytes,
        q.plan.retained_bytes(),
        q.encoding.retained_bytes(),
        actual.retained_bytes(),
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
    let retained = space(&[content.capacity(), SCRATCH])?;
    tick()?;
    usage.reference_visits = visits.load(Ordering::Relaxed);
    Ok(PreparedValidationFailedSource {
        protocol_id: q.protocol_id,
        source_index: q.source_index,
        statistics_hash: q.encoding.content_hash().into(),
        plan_hash: q.plan.content_hash().into(),
        unit_ordinal: unit.ordinal,
        unit_hash: unit.content_hash.clone(),
        failure_hash: actual.failure().content_hash().into(),
        content,
        content_hash: root,
        retained,
        usage,
    })
}

#[cfg(test)]
#[path = "validation_failed_source_preparation_tests.rs"]
mod tests;
