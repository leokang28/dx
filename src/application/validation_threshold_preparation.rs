//! One original first-pass threshold unit. Preparation never commits a receipt or parent progress.
use super::{
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::{AppError, Result},
    validation_dependencies::ValidationDependencySource,
    validation_input_preparation::Identity,
    validation_input_reads::ValidationInputUsage,
    validation_input_restoration::ValidationSavedInputReader,
    validation_preparation_encoding::encode,
    validation_published_inputs::{
        RestoredValidationPublicationPrefix, ValidationInputPublicationRestoration,
        ValidationPublishedInputContinuation, ValidationPublishedInputQuery,
        ValidationPublishedInputReader, ValidationPublishedInputRepository,
    },
    validation_registered_sources::RegistrationSourceCheck as Check,
    validation_source_preparation::{
        ValidationPublishedInputReference, ValidationPublishedPageReference,
        preparation_usage_floor,
    },
    validation_statistics_encoding::ValidationStatisticsEncoding,
    validation_statistics_registration::{ValidationStatisticsQuery, ValidationStatisticsUsage},
    validation_threshold::ValidationThresholdSource,
    validation_threshold_agreement::{
        ValidationFrozenThresholdCatalog, ValidationThresholdAgreementCollector,
        ValidationThresholdAgreementContinuation, ValidationThresholdAgreementPopulation,
    },
    validation_work_plan::{
        ValidationStatisticsPlan, ValidationStatisticsWork, ValidationStatisticsWorkUnit,
    },
};
use crate::domain::{
    policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules,
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;

const VERSION: &str = "m4-validation-threshold-unit-preparation-v1";
const SCRATCH: usize = 128 * 1024;
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn bytes(value: &impl Serialize) -> Result<usize> {
    size(value, ValidationRules::baseline().maximum_frozen_bytes)
}

pub struct ValidationThresholdPreparation<'a> {
    pub protocol_id: Uuid,
    pub scenario_id: &'a str,
    pub unit_ordinal: usize,
    pub plan: &'a ValidationStatisticsPlan,
    pub encoding: &'a ValidationStatisticsEncoding,
    pub previous_usage: ValidationStatisticsUsage,
    /// Other live values; the plan, encoding and owned continuation are charged internally.
    pub reserved_bytes: usize,
    pub timeout_seconds: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct Binding {
    protocol_id: Uuid,
    original: Identity,
    statistics_hash: String,
    statistics_generation: i64,
    statistics_recorded_at: DateTime<Utc>,
    protocol_registered_at: DateTime<Utc>,
    plan_hash: String,
    catalog_hash: String,
    scenario_id: String,
    scope_index: usize,
    source_index: usize,
}

/// Owned prepared state, not a committed prefix. A failed invocation returns no successor;
/// persisted retries must restore their original prefix through the physical recovery boundary.
/// ```compile_fail
/// let _: dx::application::validation_threshold_preparation::ValidationThresholdContinuation = serde_json::from_str("{}").unwrap();
/// ```
pub struct ValidationThresholdContinuation {
    binding: Binding,
    unit_ordinal: usize,
    unit_hash: String,
    preparation_hash: String,
    input: ValidationPublishedInputContinuation,
    agreement: ValidationThresholdAgreementContinuation,
    pages: Vec<ValidationPublishedPageReference>,
    usage: ValidationStatisticsUsage,
}
impl ValidationThresholdContinuation {
    pub fn accepted_pages(&self) -> usize {
        self.input.accepted_pages()
    }
    pub fn preparation_hash(&self) -> &str {
        &self.preparation_hash
    }
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.usage
    }
    pub fn retained_bytes(&self) -> Result<usize> {
        space(&[
            bytes(&self.binding)?,
            self.input.retained_bytes()?,
            self.agreement.retained_bytes()?,
            bytes(&self.pages)?,
            self.unit_hash.capacity(),
            self.preparation_hash.capacity(),
            SCRATCH,
        ])
    }
    fn logical_prefix(&self) -> impl Serialize + '_ {
        (
            &self.binding,
            self.unit_ordinal,
            &self.unit_hash,
            &self.input,
            self.agreement.prepared_prefix(),
            &self.pages,
        )
    }
}

enum Output {
    Page(Box<ValidationThresholdContinuation>),
    Complete(Box<Complete>),
}
struct Complete {
    input: ValidationPublishedInputReference,
    population: ValidationThresholdAgreementPopulation,
}
/// Complete canonical current-unit data. No owner, publication or completion receipt is granted.
/// ```compile_fail
/// let _: dx::application::validation_threshold_preparation::PreparedValidationThresholdDetection = serde_json::from_str("{}").unwrap();
/// ```
pub struct PreparedValidationThresholdDetection {
    binding: Binding,
    unit_ordinal: usize,
    unit_hash: String,
    content: String,
    content_hash: String,
    read_at: DateTime<Utc>,
    retained: usize,
    usage: ValidationStatisticsUsage,
    output: Output,
}
impl PreparedValidationThresholdDetection {
    pub fn protocol_id(&self) -> Uuid {
        self.binding.protocol_id
    }
    pub fn scenario_id(&self) -> &str {
        &self.binding.scenario_id
    }
    pub fn scope_index(&self) -> usize {
        self.binding.scope_index
    }
    pub fn source_index(&self) -> usize {
        self.binding.source_index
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
    pub fn read_at(&self) -> DateTime<Utc> {
        self.read_at
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn usage(&self) -> ValidationStatisticsUsage {
        self.usage
    }
    pub fn population(&self) -> Option<&ValidationThresholdAgreementPopulation> {
        match &self.output {
            Output::Complete(v) => Some(&v.population),
            _ => None,
        }
    }
    pub fn input(&self) -> Option<&ValidationPublishedInputReference> {
        match &self.output {
            Output::Complete(v) => Some(&v.input),
            _ => None,
        }
    }
    pub fn into_continuation(self) -> Option<ValidationThresholdContinuation> {
        match self.output {
            Output::Page(state) => Some(*state),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Step {
    Page {
        ordinal: usize,
        first_sample: usize,
        samples: usize,
    },
    Complete {
        pages: usize,
    },
}

fn selected(
    unit: &ValidationStatisticsWorkUnit,
    scope: usize,
    source: usize,
    accepted: usize,
    registered: usize,
    previous_unit: Option<usize>,
    products: &[usize],
) -> Result<Step> {
    if registered > ValidationRules::baseline().maximum_samples
        || accepted > registered.div_ceil(128)
        || previous_unit.is_some_and(|n| n.checked_add(1) != Some(unit.ordinal))
        || unit.products != products
    {
        return Err(conflict("validation_threshold_preparation_prefix").into());
    }
    match unit.work {
        ValidationStatisticsWork::ThresholdDetectionPage {
            scope_index,
            source_index,
            page_ordinal,
            first_sample,
            samples,
        } if scope_index == scope
            && source_index == source
            && page_ordinal == accepted
            && accepted < registered.div_ceil(128)
            && first_sample == accepted * 128
            && samples == (registered - first_sample).min(128) =>
        {
            Ok(Step::Page {
                ordinal: page_ordinal,
                first_sample,
                samples,
            })
        }
        ValidationStatisticsWork::ThresholdDetectionComplete {
            scope_index,
            source_index,
        } if scope_index == scope
            && source_index == source
            && accepted == registered.div_ceil(128) =>
        {
            Ok(Step::Complete { pages: accepted })
        }
        _ => Err(conflict("validation_threshold_preparation_unit").into()),
    }
}

fn retained_prefix(previous: Option<&ValidationThresholdContinuation>) -> Result<usize> {
    previous.map_or(Ok(0), ValidationThresholdContinuation::retained_bytes)
}
fn carry(reader: &impl ValidationPublishedInputReader, start: usize, end: usize) -> Result<()> {
    let additional = end
        .checked_sub(start)
        .ok_or_else(|| conflict("validation_threshold_preparation_visits"))?;
    reader.account_preparation(ValidationInputUsage {
        source_bytes: 0,
        reference_visits: additional,
    })
}
fn checked_usage(
    previous: ValidationStatisticsUsage,
    state: ValidationStatisticsUsage,
) -> Result<()> {
    previous.validate()?;
    state.validate()?;
    if previous.source_bytes < state.source_bytes
        || previous.reference_visits < state.reference_visits
        || previous.workspace_peak_bytes < state.workspace_peak_bytes
    {
        return Err(conflict("validation_threshold_preparation_budget_reset").into());
    }
    Ok(())
}

pub async fn prepare_validation_threshold_detection(
    store: &impl ValidationPublishedInputRepository,
    query: ValidationThresholdPreparation<'_>,
    previous: Option<ValidationThresholdContinuation>,
    check: Check<'_>,
) -> Result<PreparedValidationThresholdDetection> {
    check()?;
    let q = &query;
    q.previous_usage.validate()?;
    if !(1..=300).contains(&q.timeout_seconds)
        || q.plan.content_hash() != q.encoding.plan_hash()
        || q.plan.protocol_hash() != q.encoding.protocol_hash()
        || q.plan.parent_hash() != q.encoding.parent_hash()
        || q.previous_usage.reference_visits
            < q.plan.reference_visits().max(q.encoding.reference_visits())
    {
        return Err(conflict("validation_threshold_preparation_plan").into());
    }
    if let Some(state) = &previous {
        checked_usage(q.previous_usage, state.usage)?;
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
    let held = space(&[
        q.reserved_bytes,
        q.plan.retained_bytes(),
        retained_prefix(previous.as_ref())?,
        SCRATCH,
    ])?;
    // The complete encoding selects the physical source before any source page can be read.
    let catalog = ValidationFrozenThresholdCatalog::from_encoding(
        q.encoding,
        q.plan,
        q.scenario_id,
        q.previous_usage.reference_visits,
        space(&[q.reserved_bytes, retained_prefix(previous.as_ref())?])?,
        &bounded,
    )?;
    let reader = store
        .published_validation_inputs(
            ValidationPublishedInputQuery {
                statistics: ValidationStatisticsQuery {
                    protocol_id: q.protocol_id,
                    expected: q.encoding,
                    reserved_bytes: space(&[held, catalog.retained_bytes()])?,
                    previous_source_bytes: q.previous_usage.source_bytes,
                    previous_visits: catalog.reference_visits(),
                    timeout_seconds: deadline
                        .saturating_duration_since(Instant::now())
                        .as_secs()
                        .max(1)
                        .min(timeout.into()) as u32,
                },
                source_index: catalog.source_index(),
            },
            &bounded,
        )
        .await?;
    let result = Box::pin(prepare(&reader, q, &catalog, previous, &bounded)).await;
    let closed = reader.close().await;
    let mut result = result?;
    let used = closed?;
    result.usage.source_bytes = used.source_bytes;
    result.usage.reference_visits = used.reference_visits;
    result.usage.validate()?;
    if let Output::Page(state) = &mut result.output {
        state.usage = result.usage;
    }
    bounded()?;
    Ok(result)
}

#[derive(Serialize)]
struct Body<'a, T: Serialize> {
    version: &'static str,
    binding: &'a Binding,
    unit_ordinal: usize,
    unit_hash: &'a str,
    step: Step,
    previous_preparation_hash: Option<&'a str>,
    data: T,
}
fn encoded(body: &impl Serialize, reserved: usize, check: Check<'_>) -> Result<(String, String)> {
    let n = bytes(body)?;
    space(&[reserved, n, n, n, n, SCRATCH])?;
    check()?;
    let hash = content_hash(body)?;
    let content = encode(body, n, check)?;
    check()?;
    Ok((content, hash))
}

async fn prepare(
    reader: &(impl ValidationPublishedInputReader + Sync),
    q: &ValidationThresholdPreparation<'_>,
    catalog: &ValidationFrozenThresholdCatalog,
    previous: Option<ValidationThresholdContinuation>,
    check: Check<'_>,
) -> Result<PreparedValidationThresholdDetection> {
    // Catalog preparation happened before opening. Its independent work is part of the
    // starting read prefix; raising the durable floor must preserve that work and all reads.
    reader.account_preparation(preparation_usage_floor(
        q.previous_usage,
        reader.statistics().durable_usage(),
        reader.usage()?,
    )?)?;
    let tick = || {
        check()?;
        reader.account_preparation(ValidationInputUsage {
            source_bytes: 0,
            reference_visits: 1,
        })
    };
    tick()?;
    let inputs = reader.inputs();
    let held = space(&[
        q.reserved_bytes,
        q.encoding.retained_bytes(),
        q.plan.retained_bytes(),
        catalog.retained_bytes(),
        retained_prefix(previous.as_ref())?,
        SCRATCH,
    ])?;
    let source = inputs.source(held, &tick)?;
    let directories = space(&[
        reader.statistics().retained_bytes(),
        reader.saved().retained_bytes(),
        reader.publication().retained_bytes(),
        SCRATCH,
    ])?;
    let dependencies = ValidationDependencySource::bind(
        &source,
        inputs.original().research(),
        directories,
        &tick,
    )?;
    let binding = Binding {
        protocol_id: q.protocol_id,
        original: Identity::from_inputs(inputs)?,
        statistics_hash: q.encoding.content_hash().into(),
        statistics_generation: reader.statistics().generation(),
        statistics_recorded_at: reader.statistics().recorded_at(),
        protocol_registered_at: reader.statistics().registered_at(),
        plan_hash: q.plan.content_hash().into(),
        catalog_hash: catalog.catalog_hash().into(),
        scenario_id: q.scenario_id.into(),
        scope_index: catalog.scope_index(),
        source_index: catalog.source_index(),
    };
    let unit = q
        .plan
        .units()
        .get(q.unit_ordinal)
        .filter(|u| u.ordinal == q.unit_ordinal)
        .ok_or_else(|| conflict("validation_threshold_preparation_unit"))?;
    let mut products = vec![catalog.scope_product_index()];
    products.extend(catalog.contrasts().iter().map(|p| p.product_index));
    products.sort_unstable();
    if let Some(state) = &previous {
        let last = q
            .plan
            .units()
            .get(state.unit_ordinal)
            .ok_or_else(|| conflict("validation_threshold_preparation_prefix"))?;
        if state.binding != binding
            || state.unit_hash != last.content_hash
            || state.input.accepted_pages() != state.agreement.accepted_pages()
            || state.pages.len() != state.input.accepted_pages()
        {
            return Err(conflict("validation_threshold_preparation_prefix").into());
        }
    }
    let step = selected(
        unit,
        catalog.scope_index(),
        catalog.source_index(),
        previous.as_ref().map_or(0, |p| p.accepted_pages()),
        source.view().original.counts.registered,
        previous.as_ref().map(|p| p.unit_ordinal),
        &products,
    )?;
    let start = reader.usage()?.reference_visits;
    let threshold = ValidationThresholdSource::bind(
        &inputs.registration().document().request().manifest,
        q.scenario_id,
        &source,
        start,
        space(&[directories, dependencies.retained_bytes()])?,
        check,
    )?;
    carry(reader, start, threshold.reference_visits())?;
    let (cursor, counter, mut pages, previous_hash) = match previous {
        Some(state) => (
            Some(state.input),
            Some(state.agreement),
            state.pages,
            Some(state.preparation_hash),
        ),
        None => (None, None, Vec::new(), None),
    };
    let common = space(&[
        directories,
        catalog.retained_bytes(),
        bytes(&pages)?,
        SCRATCH,
    ])?;
    let start = reader.usage()?.reference_visits;
    let mut collector = match counter {
        Some(state) => {
            state.resume_frozen(&threshold, &dependencies, catalog, start, common, check)?
        }
        None => ValidationThresholdAgreementCollector::new_frozen(
            &threshold,
            &dependencies,
            catalog,
            start,
            common,
            check,
        )?,
    };
    carry(reader, start, collector.reference_visits())?;
    let mut restore = match cursor {
        Some(cursor) => cursor.resume(
            reader,
            &source,
            &dependencies,
            collector.retained_bytes()?,
            &tick,
        )?,
        None => ValidationInputPublicationRestoration::new(
            inputs,
            reader.saved(),
            reader.publication(),
            &source,
            &dependencies,
            collector.retained_bytes()?,
            &tick,
        )?,
    };
    let (content, root, output, owned) = match step {
        Step::Page {
            ordinal,
            first_sample,
            samples,
        } => {
            let raw = reader
                .page(
                    ordinal,
                    space(&[
                        source.retained_bytes(),
                        dependencies.retained_bytes(),
                        collector.retained_bytes()?,
                        restore.retained_bytes(),
                        common,
                    ])?,
                )
                .await?;
            let page =
                restore.accept(&raw, space(&[collector.retained_bytes()?, common])?, &tick)?;
            if !page.published()
                || page.prepared().first_sample() != first_sample
                || page.prepared().evaluation().rows().len() != samples
            {
                return Err(conflict("validation_threshold_preparation_page").into());
            }
            let source_unit = page
                .unit_ordinal()
                .ok_or_else(|| conflict("validation_threshold_preparation_page"))?;
            let receipt = reader
                .statistics()
                .receipts()
                .get(source_unit)
                .ok_or_else(|| conflict("validation_threshold_preparation_page"))?;
            let reference = ValidationPublishedPageReference {
                page_ordinal: ordinal,
                unit_ordinal: source_unit,
                unit_hash: receipt.unit_hash().into(),
                content_hash: page.prepared().content_hash().into(),
                generation: page
                    .generation()
                    .ok_or_else(|| conflict("validation_threshold_preparation_page"))?,
                recorded_at: page
                    .recorded_at()
                    .ok_or_else(|| conflict("validation_threshold_preparation_page"))?,
            };
            let work = space(&[
                common,
                raw.retained_bytes(),
                page.retained_bytes(),
                restore.retained_bytes(),
            ])?;
            let start = reader.usage()?.reference_visits;
            let derived = threshold.project(
                page.prepared().evaluation(),
                start,
                space(&[
                    work,
                    collector.retained_bytes()?,
                    dependencies.retained_bytes(),
                ])?,
                check,
            )?;
            carry(reader, start, derived.reference_visits())?;
            let start = reader.usage()?.reference_visits;
            collector.accept(page.prepared().evaluation(), &derived, start, work, check)?;
            carry(reader, start, collector.reference_visits())?;
            let cursor = restore.into_continuation(
                space(&[
                    common,
                    raw.retained_bytes(),
                    page.retained_bytes(),
                    derived.retained_bytes(),
                    collector.retained_bytes()?,
                ])?,
                &tick,
            )?;
            pages.push(reference);
            let mut state = ValidationThresholdContinuation {
                binding: binding.clone(),
                unit_ordinal: unit.ordinal,
                unit_hash: unit.content_hash.clone(),
                preparation_hash: String::new(),
                input: cursor,
                agreement: collector.into_continuation(),
                pages,
                usage: q.previous_usage,
            };
            let owned = state.retained_bytes()?;
            let body = Body {
                version: VERSION,
                binding: &binding,
                unit_ordinal: unit.ordinal,
                unit_hash: &unit.content_hash,
                step,
                previous_preparation_hash: previous_hash.as_deref(),
                data: (&derived, state.logical_prefix()),
            };
            let (content, root) = encoded(
                &body,
                space(&[
                    dependencies.working_bytes()?,
                    work,
                    owned,
                    derived.retained_bytes(),
                ])?,
                &tick,
            )?;
            drop(body);
            state.preparation_hash = root.clone();
            (content, root, Output::Page(Box::new(state)), owned)
        }
        Step::Complete { pages: expected } => {
            let raw = reader
                .scan(space(&[
                    source.retained_bytes(),
                    dependencies.retained_bytes(),
                    collector.retained_bytes()?,
                    restore.retained_bytes(),
                    common,
                ])?)
                .await?;
            let RestoredValidationPublicationPrefix::Complete(scan) = restore.finish(
                raw.as_ref(),
                space(&[common, collector.retained_bytes()?])?,
                &tick,
            )?
            else {
                return Err(conflict("validation_threshold_preparation_scan").into());
            };
            if scan.prepared().scan().pages() != expected || pages.len() != expected {
                return Err(conflict("validation_threshold_preparation_scan").into());
            }
            let start = reader.usage()?.reference_visits;
            let population = collector.finish(
                scan.prepared().scan(),
                start,
                space(&[common, bytes(scan.prepared())?])?,
                check,
            )?;
            carry(reader, start, population.reference_visits())?;
            drop(collector);
            drop(raw);
            let input = ValidationPublishedInputReference {
                identity: Identity::from_inputs(inputs)?,
                comparison: source.view().context.clone(),
                source_recorded_at: reader
                    .publication()
                    .source_recorded_at()
                    .ok_or_else(|| conflict("validation_threshold_preparation_source"))?,
                pages,
                scan_hash: scan.prepared().content_hash().into(),
                scan_generation: scan.generation(),
                scan_recorded_at: scan.recorded_at(),
            };
            let owned = space(&[bytes(&input)?, population.retained_bytes(), SCRATCH])?;
            let body = Body {
                version: VERSION,
                binding: &binding,
                unit_ordinal: unit.ordinal,
                unit_hash: &unit.content_hash,
                step,
                previous_preparation_hash: previous_hash.as_deref(),
                data: (&input, &population),
            };
            let (content, root) = encoded(
                &body,
                space(&[
                    dependencies.working_bytes()?,
                    common,
                    owned,
                    bytes(scan.prepared())?,
                ])?,
                &tick,
            )?;
            (
                content,
                root,
                Output::Complete(Box::new(Complete { input, population })),
                owned,
            )
        }
    };
    let retained = space(&[content.capacity(), owned, bytes(&binding)?, SCRATCH])?;
    space(&[dependencies.working_bytes()?, directories, retained])?;
    tick()?;
    let used = reader.usage()?;
    Ok(PreparedValidationThresholdDetection {
        binding,
        unit_ordinal: unit.ordinal,
        unit_hash: unit.content_hash.clone(),
        content,
        content_hash: root,
        read_at: reader.statistics().read_at(),
        retained,
        usage: ValidationStatisticsUsage {
            source_bytes: used.source_bytes,
            reference_visits: used.reference_visits,
            workspace_peak_bytes: ValidationRules::baseline().maximum_frozen_bytes,
        },
        output,
    })
}

#[cfg(test)]
#[path = "validation_threshold_preparation_tests.rs"]
mod tests;

#[path = "validation_threshold_delay_preparation.rs"]
mod delay;
pub use delay::{
    PreparedValidationThresholdDelay, ValidationThresholdDelayPreparationContinuation,
    prepare_validation_threshold_delay,
};

#[path = "validation_threshold_failure_preparation.rs"]
mod failure;
pub use failure::{PreparedValidationThresholdFailure, prepare_validation_threshold_failure};
