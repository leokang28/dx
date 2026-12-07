//! One complete original EvaluationPage audit, before its owned atomic publication.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::{AppError, Result},
    validation_agreement::ValidationAgreementPage,
    validation_attribution_projection::{ValidationAttributionProjector, ValidationAttributionRow},
    validation_input_preparation::{Identity, PreparedValidationInputPage},
    validation_input_publication::evaluation_units,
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
    validation_work_plan::ValidationStatisticsPlan,
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
    validation_scope::ValidationComponent,
};
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[path = "validation_page_audit_selection.rs"]
mod selection;
pub(super) use selection::{plan_pairs, source_scopes};
const VERSION: &str = "m4-validation-page-audit-preparation-v1";
const SCRATCH: usize = 65536;

pub struct ValidationPageAuditPreparation<'a> {
    pub protocol_id: Uuid,
    pub source_index: usize,
    pub plan: &'a ValidationStatisticsPlan,
    pub encoding: &'a ValidationStatisticsEncoding,
    /// The actual complete immutable page already prepared by the original input consumer.
    /// Its publication is not a prerequisite: both outputs belong to the same original unit.
    pub page: &'a PreparedValidationInputPage,
    pub previous_usage: ValidationStatisticsUsage,
    /// Other live values, excluding the plan, encoding and actual input page.
    pub reserved_bytes: usize,
    pub timeout_seconds: u32,
}

/// Complete canonical evidence, not a page receipt, threshold recomputation or SourceComplete.
/// ```compile_fail
/// let _: dx::application::validation_page_audit_preparation::PreparedValidationPageAudit = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug)]
pub struct PreparedValidationPageAudit {
    protocol_id: Uuid,
    source_index: usize,
    page_ordinal: usize,
    first_sample: usize,
    samples: usize,
    unit_ordinal: usize,
    unit_hash: String,
    input_hash: String,
    content: String,
    content_hash: String,
    retained: usize,
    usage: ValidationStatisticsUsage,
}
impl PreparedValidationPageAudit {
    pub fn protocol_id(&self) -> Uuid {
        self.protocol_id
    }
    pub fn source_index(&self) -> usize {
        self.source_index
    }
    pub fn page_ordinal(&self) -> usize {
        self.page_ordinal
    }
    pub fn first_sample(&self) -> usize {
        self.first_sample
    }
    pub fn samples(&self) -> usize {
        self.samples
    }
    pub fn unit_ordinal(&self) -> usize {
        self.unit_ordinal
    }
    pub fn unit_hash(&self) -> &str {
        &self.unit_hash
    }
    pub fn input_hash(&self) -> &str {
        &self.input_hash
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
struct DayReference {
    day_ordinal: usize,
    audit_hash: String,
}
#[derive(Serialize)]
struct Agreement<'a> {
    candidate: ValidationComponent,
    baseline: ValidationComponent,
    /// Exact original scope indices; threshold scopes still require their later recomputation.
    scope_indices: Vec<usize>,
    original_policy: ValidationAgreementPage<'a>,
}
#[derive(Serialize)]
struct Body<'a> {
    version: &'static str,
    identity: Identity,
    statistics_hash: &'a str,
    plan_hash: &'a str,
    unit_ordinal: usize,
    unit_hash: &'a str,
    page_ordinal: usize,
    first_sample: usize,
    input_hash: &'a str,
    evaluation_hash: &'a str,
    days: Vec<DayReference>,
    attribution: Vec<ValidationAttributionRow<'static>>,
    agreements: Vec<Agreement<'a>>,
}
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}

pub async fn prepare_validation_page_audit(
    store: &impl ValidationStatisticsInputRepository,
    request: ValidationPageAuditPreparation<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<PreparedValidationPageAudit> {
    check()?;
    let q = &request;
    q.previous_usage.validate()?;
    if !(1..=300).contains(&q.timeout_seconds)
        || q.plan.content_hash() != q.encoding.plan_hash()
        || q.plan.protocol_hash() != q.encoding.protocol_hash()
        || q.plan.parent_hash() != q.encoding.parent_hash()
        || q.page.protocol_id() != q.protocol_id
        || q.page.source_index() != q.source_index
        || q.previous_usage.reference_visits
            < q.encoding.reference_visits().max(q.plan.reference_visits())
    {
        return Err(conflict("validation_page_audit_plan").into());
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
    let reserved = space(&[
        q.reserved_bytes,
        q.plan.retained_bytes(),
        q.page.retained_bytes(),
        SCRATCH,
    ])?;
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
    let closed = reader.close().await;
    let mut result = result?;
    let used = closed?;
    result.usage.source_bytes = used.source_bytes;
    result.usage.reference_visits = used.reference_visits;
    result.usage.validate()?;
    bounded()?;
    Ok(result)
}

async fn prepare(
    reader: &(impl ValidationStatisticsInputReader + Sync),
    q: &ValidationPageAuditPreparation<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<PreparedValidationPageAudit> {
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
    q.page.matches_inputs(inputs)?;
    let parent = inputs.registration().document().parent();
    if reader.statistics().protocol_id() != q.protocol_id
        || reader.statistics().content_hash() != q.encoding.content_hash()
        || reader.statistics().plan_hash() != q.plan.content_hash()
        || parent.content_hash() != q.plan.parent_hash()
        || parent.protocol_hash() != q.plan.protocol_hash()
        || q.plan.retry() != &inputs.registration().document().request().retry
    {
        return Err(conflict("validation_page_audit_actual_plan").into());
    }
    let reserved = space(&[
        q.reserved_bytes,
        q.plan.retained_bytes(),
        q.encoding.retained_bytes(),
        q.page.retained_bytes(),
        reader.statistics().retained_bytes(),
        SCRATCH,
    ])?;
    let source = inputs.source(reserved, &tick)?;
    let page = q.page.evaluation();
    if page.source_hash() != source.content_hash()
        || page.publication().job_id != source.view().context.job_id
    {
        return Err(conflict("validation_page_audit_original_page").into());
    }
    let total = source.view().original.counts.registered;
    let unit = evaluation_units(
        q.plan.units(),
        q.source_index,
        total,
        Some((page.ordinal(), q.page.first_sample(), page.rows().len())),
        &tick,
    )?
    .ok_or_else(|| conflict("validation_page_audit_unit"))?;
    let counts: Vec<_> = inputs
        .original()
        .origin()
        .registration()
        .header()
        .days
        .iter()
        .map(|d| d.candidates)
        .collect();
    let ranges = selection::day_ranges(
        &counts,
        q.page.first_sample(),
        page.rows().len(),
        total,
        &tick,
    )?;
    let scopes = selection::source_scopes(
        inputs.registration().document().request(),
        parent.scenarios(),
        q.source_index,
        &tick,
    )?;
    let pairs = selection::plan_pairs(q.plan, &scopes, &tick)?;
    let metadata = space(&[
        page.rows().len() * std::mem::size_of::<ValidationAttributionRow<'static>>(),
        pairs.len() * std::mem::size_of::<Agreement<'_>>(),
        ranges.len() * std::mem::size_of::<DayReference>(),
        SCRATCH,
    ])?;
    let base = space(&[source.reserved, source.retained, metadata, SCRATCH])?;
    let mut body = Body {
        version: VERSION,
        identity: Identity::from_inputs(inputs)?,
        statistics_hash: q.encoding.content_hash(),
        plan_hash: q.plan.content_hash(),
        unit_ordinal: unit.ordinal,
        unit_hash: &unit.content_hash,
        page_ordinal: page.ordinal(),
        first_sample: q.page.first_sample(),
        input_hash: q.page.content_hash(),
        evaluation_hash: page.content_hash(),
        days: Vec::with_capacity(ranges.len()),
        attribution: Vec::with_capacity(page.rows().len()),
        agreements: Vec::with_capacity(pairs.len()),
    };
    let mut output_bytes = metadata;
    for range in ranges {
        tick()?;
        let pair = raw
            .attribution_day(
                range.day,
                space(&[source.retained_bytes(), output_bytes, SCRATCH])?,
            )
            .await?;
        // Input page is already in source.reserved; bind_page separately admits its own view.
        let projector =
            ValidationAttributionProjector::new(&source, &pair.0, &pair.1, output_bytes, &tick)?;
        let bound = projector.bind_page(page, 0, &tick)?;
        for index in range.first..range.end {
            let row = bound.project(index, output_bytes, &tick)?;
            let bytes = size(&row, ValidationRules::baseline().maximum_frozen_bytes)?;
            // Only this immutable row is copied; release the full day graph before reading the next.
            space(&[
                base,
                projector.retained_bytes(),
                output_bytes,
                bytes,
                bytes,
                SCRATCH,
            ])?;
            output_bytes = space(&[output_bytes, bytes, bytes, 1024])?;
            body.attribution.push(row.into_owned());
        }
        body.days.push(DayReference {
            day_ordinal: range.day,
            audit_hash: projector.original_day().content_hash().into(),
        });
    }
    if body.attribution.len() != page.rows().len() {
        return Err(conflict("validation_page_audit_rows").into());
    }
    for (pair, scope_indices) in pairs {
        tick()?;
        let result = ValidationAgreementPage::bind(&source, page, pair, output_bytes, &tick)?;
        let bytes = size(&result, ValidationRules::baseline().maximum_frozen_bytes)?;
        output_bytes = space(&[output_bytes, bytes, bytes, SCRATCH])?;
        space(&[base, output_bytes])?;
        body.agreements.push(Agreement {
            candidate: pair.0,
            baseline: pair.1,
            scope_indices,
            original_policy: result,
        });
    }
    let bytes = size(&body, ValidationRules::baseline().maximum_frozen_bytes)?;
    space(&[
        base,
        output_bytes,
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
    Ok(PreparedValidationPageAudit {
        protocol_id: q.protocol_id,
        source_index: q.source_index,
        page_ordinal: page.ordinal(),
        first_sample: q.page.first_sample(),
        samples: page.rows().len(),
        unit_ordinal: unit.ordinal,
        unit_hash: unit.content_hash.clone(),
        input_hash: q.page.content_hash().into(),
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
#[path = "validation_page_audit_preparation_tests.rs"]
mod tests;
