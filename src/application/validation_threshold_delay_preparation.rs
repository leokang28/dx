//! One fixed second-pass unit over the identical original published input.
use super::*;
use crate::application::validation_threshold_statistics::{
    ValidationThresholdDelayCollector, ValidationThresholdDelayContinuation as DelayState,
    ValidationThresholdDelayPopulation,
};

const DELAY_VERSION: &str = "m4-validation-threshold-delay-unit-preparation-v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
struct DetectionReference {
    unit_ordinal: usize,
    unit_hash: String,
    content_hash: String,
}
impl DetectionReference {
    fn from_prepared(first: &PreparedValidationThresholdDetection) -> Self {
        Self {
            unit_ordinal: first.unit_ordinal,
            unit_hash: first.unit_hash.clone(),
            content_hash: first.content_hash.clone(),
        }
    }
}

/// The complete prepared delay prefix, not a committed receipt or externally decoded progress.
/// ```compile_fail
/// let _: dx::application::validation_threshold_preparation::ValidationThresholdDelayPreparationContinuation = serde_json::from_str("{}").unwrap();
/// ```
pub struct ValidationThresholdDelayPreparationContinuation {
    binding: Binding,
    detection: DetectionReference,
    unit_ordinal: usize,
    unit_hash: String,
    preparation_hash: String,
    input: ValidationPublishedInputContinuation,
    delay: DelayState,
    pages: Vec<ValidationPublishedPageReference>,
    usage: ValidationStatisticsUsage,
}
impl ValidationThresholdDelayPreparationContinuation {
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
            bytes(&self.detection)?,
            self.input.retained_bytes()?,
            self.delay.retained_bytes()?,
            bytes(&self.pages)?,
            self.unit_hash.capacity(),
            self.preparation_hash.capacity(),
            SCRATCH,
        ])
    }
    fn logical_prefix(&self) -> impl Serialize + '_ {
        (
            &self.binding,
            &self.detection,
            self.unit_ordinal,
            &self.unit_hash,
            &self.input,
            self.delay.prepared_prefix(),
            &self.pages,
        )
    }
}

enum DelayOutput {
    Page(Box<ValidationThresholdDelayPreparationContinuation>),
    Complete(Box<DelayComplete>),
}
struct DelayComplete {
    input: ValidationPublishedInputReference,
    population: ValidationThresholdDelayPopulation,
}

/// Canonical second-pass unit data bound to the authentic complete first pass.
/// No ownership, persistent receipt or parent completion is granted.
/// ```compile_fail
/// let _: dx::application::validation_threshold_preparation::PreparedValidationThresholdDelay = serde_json::from_str("{}").unwrap();
/// ```
pub struct PreparedValidationThresholdDelay {
    binding: Binding,
    detection: DetectionReference,
    unit_ordinal: usize,
    unit_hash: String,
    content: String,
    content_hash: String,
    read_at: DateTime<Utc>,
    retained: usize,
    usage: ValidationStatisticsUsage,
    output: DelayOutput,
}
impl PreparedValidationThresholdDelay {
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
    pub fn detection_unit_ordinal(&self) -> usize {
        self.detection.unit_ordinal
    }
    pub fn detection_preparation_hash(&self) -> &str {
        &self.detection.content_hash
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
    pub fn population(&self) -> Option<&ValidationThresholdDelayPopulation> {
        match &self.output {
            DelayOutput::Complete(v) => Some(&v.population),
            _ => None,
        }
    }
    pub fn input(&self) -> Option<&ValidationPublishedInputReference> {
        match &self.output {
            DelayOutput::Complete(v) => Some(&v.input),
            _ => None,
        }
    }
    pub fn into_continuation(self) -> Option<ValidationThresholdDelayPreparationContinuation> {
        match self.output {
            DelayOutput::Page(v) => Some(*v),
            _ => None,
        }
    }
}

struct Selection {
    scope: usize,
    source: usize,
    product: usize,
    registered: usize,
    accepted: usize,
    previous_unit: usize,
    detection_unit: usize,
}
impl Selection {
    fn select(&self, unit: &ValidationStatisticsWorkUnit) -> Result<Step> {
        if self.registered > ValidationRules::baseline().maximum_samples
            || self.accepted > self.registered.div_ceil(128)
            || self.previous_unit.checked_add(1) != Some(unit.ordinal)
            || self.previous_unit < self.detection_unit
            || unit.products != [self.product]
        {
            return Err(conflict("validation_threshold_delay_preparation_prefix").into());
        }
        match unit.work {
            ValidationStatisticsWork::ThresholdDelayPage {
                scope_index,
                source_index,
                page_ordinal,
                first_sample,
                samples,
                detection_complete_unit,
            } if scope_index == self.scope
                && source_index == self.source
                && detection_complete_unit == self.detection_unit
                && page_ordinal == self.accepted
                && self.accepted < self.registered.div_ceil(128)
                && first_sample == self.accepted * 128
                && samples == (self.registered - first_sample).min(128) =>
            {
                Ok(Step::Page {
                    ordinal: page_ordinal,
                    first_sample,
                    samples,
                })
            }
            ValidationStatisticsWork::ThresholdDelayComplete {
                scope_index,
                source_index,
                detection_complete_unit,
            } if scope_index == self.scope
                && source_index == self.source
                && detection_complete_unit == self.detection_unit
                && self.accepted == self.registered.div_ceil(128) =>
            {
                Ok(Step::Complete {
                    pages: self.accepted,
                })
            }
            _ => Err(conflict("validation_threshold_delay_preparation_unit").into()),
        }
    }
}

fn complete_detection<'a>(
    q: &ValidationThresholdPreparation<'_>,
    first: &'a PreparedValidationThresholdDetection,
) -> Result<&'a Complete> {
    let Output::Complete(complete) = &first.output else {
        return Err(conflict("validation_threshold_delay_detection_complete").into());
    };
    let original = q.plan.units().get(first.unit_ordinal);
    if first.binding.protocol_id != q.protocol_id
        || first.binding.statistics_hash != q.encoding.content_hash()
        || first.binding.plan_hash != q.plan.content_hash()
        || first.binding.scenario_id != q.scenario_id
        || original.is_none_or(|u| {
            u.ordinal != first.unit_ordinal
                || u.content_hash != first.unit_hash
                || !matches!(u.work, ValidationStatisticsWork::ThresholdDetectionComplete { scope_index, source_index }
                    if scope_index == first.binding.scope_index && source_index == first.binding.source_index)
        })
    {
        return Err(conflict("validation_threshold_delay_detection_complete").into());
    }
    Ok(complete)
}

fn prefix_bytes(
    previous: Option<&ValidationThresholdDelayPreparationContinuation>,
) -> Result<usize> {
    previous.map_or(
        Ok(0),
        ValidationThresholdDelayPreparationContinuation::retained_bytes,
    )
}
fn same_page(a: &ValidationPublishedPageReference, b: &ValidationPublishedPageReference) -> bool {
    a.page_ordinal == b.page_ordinal
        && a.unit_ordinal == b.unit_ordinal
        && a.unit_hash == b.unit_hash
        && a.content_hash == b.content_hash
        && a.generation == b.generation
        && a.recorded_at == b.recorded_at
}
fn same_input(
    a: &ValidationPublishedInputReference,
    b: &ValidationPublishedInputReference,
) -> bool {
    a.identity == b.identity
        && a.comparison == b.comparison
        && a.source_recorded_at == b.source_recorded_at
        && a.pages.len() == b.pages.len()
        && a.pages.iter().zip(&b.pages).all(|(a, b)| same_page(a, b))
        && a.scan_hash == b.scan_hash
        && a.scan_generation == b.scan_generation
        && a.scan_recorded_at == b.scan_recorded_at
}

/// The query reservation excludes `first`, which is charged here with the owned delay prefix.
pub async fn prepare_validation_threshold_delay(
    store: &impl ValidationPublishedInputRepository,
    query: ValidationThresholdPreparation<'_>,
    first: &PreparedValidationThresholdDetection,
    previous: Option<ValidationThresholdDelayPreparationContinuation>,
    check: Check<'_>,
) -> Result<PreparedValidationThresholdDelay> {
    check()?;
    let complete = complete_detection(&query, first)?;
    checked_usage(query.previous_usage, first.usage)?;
    if !(1..=300).contains(&query.timeout_seconds)
        || query.plan.content_hash() != query.encoding.plan_hash()
        || query.plan.protocol_hash() != query.encoding.protocol_hash()
        || query.plan.parent_hash() != query.encoding.parent_hash()
        || query.previous_usage.reference_visits
            < query
                .plan
                .reference_visits()
                .max(query.encoding.reference_visits())
    {
        return Err(conflict("validation_threshold_delay_preparation_plan").into());
    }
    if let Some(state) = &previous {
        checked_usage(query.previous_usage, state.usage)?;
    }
    let q = ValidationThresholdPreparation {
        reserved_bytes: space(&[query.reserved_bytes, first.retained_bytes()])?,
        ..query
    };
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
        prefix_bytes(previous.as_ref())?,
        SCRATCH,
    ])?;
    let catalog = ValidationFrozenThresholdCatalog::from_encoding(
        q.encoding,
        q.plan,
        q.scenario_id,
        q.previous_usage.reference_visits,
        space(&[q.reserved_bytes, prefix_bytes(previous.as_ref())?])?,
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
    let result = Box::pin(prepare(
        &reader, &q, &catalog, first, complete, previous, &bounded,
    ))
    .await;
    let closed = reader.close().await;
    let mut result = result?;
    let used = closed?;
    result.usage.source_bytes = used.source_bytes;
    result.usage.reference_visits = used.reference_visits;
    result.usage.validate()?;
    if let DelayOutput::Page(state) = &mut result.output {
        state.usage = result.usage;
    }
    bounded()?;
    Ok(result)
}

async fn prepare(
    reader: &(impl ValidationPublishedInputReader + Sync),
    q: &ValidationThresholdPreparation<'_>,
    catalog: &ValidationFrozenThresholdCatalog,
    first: &PreparedValidationThresholdDetection,
    complete: &Complete,
    previous: Option<ValidationThresholdDelayPreparationContinuation>,
    check: Check<'_>,
) -> Result<PreparedValidationThresholdDelay> {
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
        prefix_bytes(previous.as_ref())?,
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
    if binding != first.binding
        || complete.input.identity != binding.original
        || complete.input.comparison != source.view().context
        || Some(complete.input.source_recorded_at) != reader.publication().source_recorded_at()
        || complete.input.pages.len() != reader.saved().expected_pages()
    {
        return Err(conflict("validation_threshold_delay_preparation_original").into());
    }
    let detection = DetectionReference::from_prepared(first);
    let unit = q
        .plan
        .units()
        .get(q.unit_ordinal)
        .filter(|u| u.ordinal == q.unit_ordinal)
        .ok_or_else(|| conflict("validation_threshold_delay_preparation_unit"))?;
    if let Some(state) = &previous {
        let last = q
            .plan
            .units()
            .get(state.unit_ordinal)
            .ok_or_else(|| conflict("validation_threshold_delay_preparation_prefix"))?;
        if state.binding != binding
            || state.detection != detection
            || state.unit_hash != last.content_hash
            || state.accepted_pages() != state.delay.accepted_pages()
            || state.pages.len() != state.accepted_pages()
        {
            return Err(conflict("validation_threshold_delay_preparation_prefix").into());
        }
    }
    let step = Selection {
        scope: catalog.scope_index(),
        source: catalog.source_index(),
        product: catalog.scope_product_index(),
        registered: source.view().original.counts.registered,
        accepted: previous.as_ref().map_or(0, |p| p.accepted_pages()),
        previous_unit: previous
            .as_ref()
            .map_or(first.unit_ordinal, |p| p.unit_ordinal),
        detection_unit: first.unit_ordinal,
    }
    .select(unit)?;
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
    if complete.population.detection().source_hash() != threshold.content_hash() {
        return Err(conflict("validation_threshold_delay_preparation_original").into());
    }
    let (cursor, counter, mut pages, previous_hash) = match previous {
        Some(state) => (
            Some(state.input),
            Some(state.delay),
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
        Some(state) => state.resume(
            complete.population.detection(),
            &dependencies,
            start,
            common,
            check,
        )?,
        None => ValidationThresholdDelayCollector::new(
            complete.population.detection(),
            &dependencies,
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
            drop(raw);
            if !page.published()
                || page.prepared().first_sample() != first_sample
                || page.prepared().evaluation().rows().len() != samples
            {
                return Err(conflict("validation_threshold_delay_preparation_page").into());
            }
            let source_unit = page
                .unit_ordinal()
                .ok_or_else(|| conflict("validation_threshold_delay_preparation_page"))?;
            let receipt = reader
                .statistics()
                .receipts()
                .get(source_unit)
                .ok_or_else(|| conflict("validation_threshold_delay_preparation_page"))?;
            let reference = ValidationPublishedPageReference {
                page_ordinal: ordinal,
                unit_ordinal: source_unit,
                unit_hash: receipt.unit_hash().into(),
                content_hash: page.prepared().content_hash().into(),
                generation: page
                    .generation()
                    .ok_or_else(|| conflict("validation_threshold_delay_preparation_page"))?,
                recorded_at: page
                    .recorded_at()
                    .ok_or_else(|| conflict("validation_threshold_delay_preparation_page"))?,
            };
            if complete
                .input
                .pages
                .get(ordinal)
                .is_none_or(|first| !same_page(&reference, first))
            {
                return Err(
                    conflict("validation_threshold_delay_preparation_page_original").into(),
                );
            }
            let work = space(&[common, page.retained_bytes(), restore.retained_bytes()])?;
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
                    page.retained_bytes(),
                    derived.retained_bytes(),
                    collector.retained_bytes()?,
                ])?,
                &tick,
            )?;
            pages.push(reference);
            let mut state = ValidationThresholdDelayPreparationContinuation {
                binding: binding.clone(),
                detection: detection.clone(),
                unit_ordinal: unit.ordinal,
                unit_hash: unit.content_hash.clone(),
                preparation_hash: String::new(),
                input: cursor,
                delay: collector.into_continuation(),
                pages,
                usage: q.previous_usage,
            };
            let owned = state.retained_bytes()?;
            let (content, root) = {
                let body = Body {
                    version: DELAY_VERSION,
                    binding: &binding,
                    unit_ordinal: unit.ordinal,
                    unit_hash: &unit.content_hash,
                    step,
                    previous_preparation_hash: previous_hash.as_deref(),
                    data: (&detection, &derived, state.logical_prefix()),
                };
                encoded(
                    &body,
                    space(&[
                        dependencies.working_bytes()?,
                        work,
                        owned,
                        derived.retained_bytes(),
                    ])?,
                    &tick,
                )?
            };
            state.preparation_hash = root.clone();
            (content, root, DelayOutput::Page(Box::new(state)), owned)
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
                return Err(conflict("validation_threshold_delay_preparation_scan").into());
            };
            drop(raw);
            if scan.prepared().scan().pages() != expected || pages.len() != expected {
                return Err(conflict("validation_threshold_delay_preparation_scan").into());
            }
            let input = ValidationPublishedInputReference {
                identity: Identity::from_inputs(inputs)?,
                comparison: source.view().context.clone(),
                source_recorded_at: reader
                    .publication()
                    .source_recorded_at()
                    .ok_or_else(|| conflict("validation_threshold_delay_preparation_source"))?,
                pages,
                scan_hash: scan.prepared().content_hash().into(),
                scan_generation: scan.generation(),
                scan_recorded_at: scan.recorded_at(),
            };
            if !same_input(&input, &complete.input) {
                return Err(
                    conflict("validation_threshold_delay_preparation_scan_original").into(),
                );
            }
            let start = reader.usage()?.reference_visits;
            let population = collector.finish(
                scan.prepared().scan(),
                start,
                space(&[common, bytes(&input)?, bytes(scan.prepared())?])?,
                check,
            )?;
            carry(reader, start, population.reference_visits())?;
            drop(collector);
            let owned = space(&[bytes(&input)?, population.retained_bytes(), SCRATCH])?;
            let body = Body {
                version: DELAY_VERSION,
                binding: &binding,
                unit_ordinal: unit.ordinal,
                unit_hash: &unit.content_hash,
                step,
                previous_preparation_hash: previous_hash.as_deref(),
                data: (&detection, &input, &population),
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
                DelayOutput::Complete(Box::new(DelayComplete { input, population })),
                owned,
            )
        }
    };
    let retained = space(&[
        content.capacity(),
        owned,
        bytes(&binding)?,
        bytes(&detection)?,
        SCRATCH,
    ])?;
    space(&[dependencies.working_bytes()?, directories, retained])?;
    tick()?;
    let used = reader.usage()?;
    Ok(PreparedValidationThresholdDelay {
        binding,
        detection,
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
#[path = "validation_threshold_delay_preparation_tests.rs"]
mod tests;
