//! Complete original day evidence, bound to its actual immutable statistics work unit.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::{AppError, Result},
    validation_attribution::ValidationAttributionDay,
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

const VERSION: &str = "m4-validation-original-day-preparation-v1";
const SCRATCH: usize = 65536;

pub struct ValidationOriginalDayPreparation<'a> {
    pub protocol_id: Uuid,
    pub source_index: usize,
    pub day_ordinal: usize,
    pub plan: &'a ValidationStatisticsPlan,
    pub encoding: &'a ValidationStatisticsEncoding,
    pub previous_usage: ValidationStatisticsUsage,
    /// Other live inputs, excluding the complete plan and encoding.
    pub reserved_bytes: usize,
    pub timeout_seconds: u32,
}

/// Full canonical write input, not a physical receipt, current owner or completed source.
/// ```compile_fail
/// let _: dx::application::validation_original_day_preparation::PreparedValidationOriginalDay = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct PreparedValidationOriginalDay {
    protocol_id: Uuid,
    source_index: usize,
    day_ordinal: usize,
    candidates: usize,
    statistics_hash: String,
    plan_hash: String,
    unit_ordinal: usize,
    unit_hash: String,
    attribution_hash: String,
    content: String,
    content_hash: String,
    retained: usize,
    usage: ValidationStatisticsUsage,
}
impl PreparedValidationOriginalDay {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn day_ordinal(&self) -> usize {
        self.day_ordinal
    }
    pub fn candidates(&self) -> usize {
        self.candidates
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
    pub fn attribution_hash(&self) -> &str {
        &self.attribution_hash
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
    evidence: &'a ValidationAttributionDay<'e>,
}

fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}

fn day_unit<'a>(
    units: &'a [ValidationStatisticsWorkUnit],
    source: usize,
    day: usize,
    candidates: &[usize],
    check: RegistrationSourceCheck<'_>,
) -> Result<&'a ValidationStatisticsWorkUnit> {
    let mut seen = 0;
    let mut selected = None;
    let mut previous = None;
    for (ordinal, unit) in units.iter().enumerate() {
        check()?;
        if let ValidationStatisticsWork::OriginalDay {
            source_index,
            day_ordinal,
            candidates: count,
        } = unit.work
        {
            if source_index != source {
                continue;
            }
            if unit.ordinal != ordinal
                || day_ordinal != seen
                || candidates.get(seen) != Some(&count)
                || previous.is_some_and(|p| ordinal != p + 1)
            {
                return Err(conflict("validation_original_day_units").into());
            }
            if day_ordinal == day {
                selected = Some(unit);
            }
            previous = Some(ordinal);
            seen += 1;
        }
    }
    if seen != candidates.len() {
        return Err(conflict("validation_original_day_units").into());
    }
    selected.ok_or_else(|| conflict("validation_original_day_unit").into())
}

pub async fn prepare_validation_original_day(
    store: &impl ValidationStatisticsInputRepository,
    request: ValidationOriginalDayPreparation<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<PreparedValidationOriginalDay> {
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
        return Err(conflict("validation_original_day_preparation_plan").into());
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
    let reserved = space(&[q.reserved_bytes, q.plan.retained_bytes(), SCRATCH])?;
    let reader = store
        .statistics_validation_inputs(
            ValidationStatisticsInputQuery {
                statistics: ValidationStatisticsQuery {
                    protocol_id: q.protocol_id,
                    expected: q.encoding,
                    reserved_bytes: reserved,
                    previous_source_bytes: q.previous_usage.source_bytes,
                    previous_visits: q.previous_usage.reference_visits,
                    timeout_seconds: timeout,
                },
                source_index: q.source_index,
            },
            &bounded,
        )
        .await?;
    let result = Box::pin(prepare(&reader, q, &bounded)).await;
    // Semantic failures close the same snapshot too; no partial day is returned.
    let closed = reader.close().await;
    let mut result = result?;
    let usage = closed?;
    result.usage.source_bytes = usage.source_bytes;
    result.usage.reference_visits = usage.reference_visits;
    result.usage.validate()?;
    bounded()?;
    Ok(result)
}

async fn prepare(
    reader: &(impl ValidationStatisticsInputReader + Sync),
    q: &ValidationOriginalDayPreparation<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<PreparedValidationOriginalDay> {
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
    if reader.statistics().protocol_id() != q.protocol_id
        || inputs.registration().job().id != q.protocol_id
        || inputs.source_index() != q.source_index
        || reader.statistics().content_hash() != q.encoding.content_hash()
        || reader.statistics().plan_hash() != q.plan.content_hash()
        || q.plan.protocol_hash() != parent.protocol_hash()
        || q.plan.parent_hash() != parent.content_hash()
        || q.plan.retry() != &inputs.registration().document().request().retry
    {
        return Err(conflict("validation_original_day_actual_plan").into());
    }
    let counts: Vec<_> = inputs
        .original()
        .origin()
        .registration()
        .header()
        .days
        .iter()
        .map(|d| d.candidates)
        .collect();
    let unit = day_unit(
        q.plan.units(),
        q.source_index,
        q.day_ordinal,
        &counts,
        &tick,
    )?;
    let reserved = space(&[
        q.reserved_bytes,
        q.plan.retained_bytes(),
        q.encoding.retained_bytes(),
        reader.statistics().retained_bytes(),
        SCRATCH,
    ])?;
    let source = inputs.source(reserved, &tick)?;
    let pair = raw
        .attribution_day(q.day_ordinal, space(&[source.retained_bytes(), SCRATCH])?)
        .await?;
    let audit = ValidationAttributionDay::bind(&source, &pair.0, &pair.1, 0, &tick)?;
    let body = Body {
        version: VERSION,
        identity: Identity::from_inputs(inputs)?,
        statistics_hash: q.encoding.content_hash(),
        plan_hash: q.plan.content_hash(),
        unit_ordinal: unit.ordinal,
        unit_hash: &unit.content_hash,
        evidence: &audit,
    };
    let bytes = size(&body, ValidationRules::baseline().maximum_frozen_bytes)?;
    // Full originals, both material tokens, canonical output and hashing/encoding workspace
    // remain admitted together. Encoding uses the existing fixed, non-growing buffer.
    space(&[
        source.reserved,
        source.retained,
        audit.retained_bytes(),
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
    space(&[
        source.reserved,
        source.retained,
        audit.retained_bytes(),
        retained,
        SCRATCH,
    ])?;
    tick()?;
    let usage = raw.usage()?;
    Ok(PreparedValidationOriginalDay {
        protocol_id: q.protocol_id,
        source_index: q.source_index,
        day_ordinal: q.day_ordinal,
        candidates: audit.original_day().candidates,
        statistics_hash: q.encoding.content_hash().into(),
        plan_hash: q.plan.content_hash().into(),
        unit_ordinal: unit.ordinal,
        unit_hash: unit.content_hash.clone(),
        attribution_hash: audit.content_hash().into(),
        content,
        content_hash: root,
        retained,
        usage: ValidationStatisticsUsage {
            source_bytes: usage.source_bytes,
            reference_visits: usage.reference_visits,
            workspace_peak_bytes: ValidationRules::baseline().maximum_frozen_bytes,
        },
    })
}

#[cfg(test)]
#[path = "validation_original_day_preparation_tests.rs"]
mod tests;
