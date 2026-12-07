//! Actual complete-source threshold detection and a second pass over the same original pages.
use super::{
    comparison_prediction_preparation::trigger_models,
    comparison_samples::size,
    comparison_summary_preparation::budget,
    error::Result,
    history_inputs::capacity,
    research_samples::ResearchSampleCounts,
    validation_dependencies::ValidationDependencySource,
    validation_evaluation_pages::{
        ValidationEvaluationPage, ValidationEvaluationScan, extend_evaluation_chain,
        initial_evaluation_chain,
    },
    validation_threshold::{ValidationThresholdPage, ValidationThresholdSource},
};
use crate::domain::{
    comparison_delay::ComparisonDelaySummary,
    comparison_detection::{
        ComparisonDetectionContext, ComparisonDetectionSample, ComparisonDetectionSummary,
    },
    policy::content_hash,
    state_inputs::conflict,
    validation_rules::ValidationRules,
    validation_threshold_delay::{
        ValidationThresholdDelay, ValidationThresholdDelayBuilder,
        ValidationThresholdDelayContinuation as NumericalDelayContinuation,
        ValidationThresholdDelayInput,
    },
    validation_threshold_detection::{
        ValidationThresholdDetection, ValidationThresholdDetectionBuilder,
    },
};
use serde::Serialize;
use std::sync::atomic::{AtomicUsize, Ordering};

const VERSION: &str = "m4-validation-threshold-source-statistics-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);
fn space(parts: &[usize]) -> Result<usize> {
    budget(ValidationRules::baseline().maximum_frozen_bytes, parts)
}
fn bytes(value: &impl Serialize) -> Result<usize> {
    size(value, ValidationRules::baseline().maximum_frozen_bytes)
}
fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_threshold_statistics_visits"))?;
    Ok(())
}

fn reference_check(visits: &AtomicUsize, check: Check<'_>) -> Result<()> {
    check()?;
    visits
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            n.checked_add(1)
                .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        })
        .map_err(|_| capacity("validation_threshold_statistics_visits"))?;
    Ok(())
}

#[derive(Clone, Debug, Serialize)]
struct Binding {
    source_hash: String,
    main_source_hash: String,
    dependency_source_hash: String,
    model_set_hash: String,
    scenario_id: String,
    rule_hash: String,
    original_counts: ResearchSampleCounts,
    pages: usize,
    #[serde(skip)]
    source_metadata_bytes: usize,
}
impl Binding {
    fn held(
        &self,
        dependencies: &ValidationDependencySource<'_>,
        reserved: usize,
    ) -> Result<usize> {
        if dependencies.source_hash() != self.main_source_hash
            || dependencies.content_hash() != self.dependency_source_hash
        {
            return Err(conflict("validation_threshold_statistics_dependencies").into());
        }
        let metadata = bytes(self)?;
        space(&[
            dependencies.working_bytes()?,
            self.source_metadata_bytes,
            reserved,
            metadata,
            metadata,
            SCRATCH,
        ])
    }
    fn verify_page(
        &self,
        page: &ValidationEvaluationPage,
        derived: &ValidationThresholdPage<'_>,
        ordinal: usize,
        prefix: usize,
        previous_visits: usize,
        check: Check<'_>,
    ) -> Result<usize> {
        check()?;
        if page.source_hash() != self.main_source_hash
            || derived.original_source_hash() != self.main_source_hash
            || derived.source_hash() != self.source_hash
            || derived.rule_hash() != self.rule_hash
            || derived.original_page_hash() != page.content_hash()
            || derived.ordinal() != ordinal
            || page.ordinal() != ordinal
            || derived.rows().len() != page.rows().len()
            || derived.starting_reference_visits() < prefix
            || previous_visits < derived.reference_visits()
        {
            return Err(conflict("validation_threshold_statistics_page").into());
        }
        let mut visits = previous_visits;
        for (old, new) in page.rows().iter().zip(derived.rows()) {
            tick(&mut visits, check)?;
            if old.content_hash() != new.original().content_hash() {
                return Err(conflict("validation_threshold_statistics_original_row").into());
            }
        }
        Ok(visits)
    }
    fn verify_scan(
        &self,
        scan: &ValidationEvaluationScan,
        pages: usize,
        chain: &str,
    ) -> Result<()> {
        if scan.source_hash() != self.main_source_hash
            || scan.original_counts() != &self.original_counts
            || pages != self.pages
            || scan.pages() != pages
            || scan.page_chain_hash() != chain
            || scan.model_rows() != self.original_counts.registered * 7
            || scan.components() != self.original_counts.registered * 8
        {
            return Err(conflict("validation_threshold_statistics_complete_scan").into());
        }
        Ok(())
    }
}

/// Requires the actual dependency source and all original pages plus their complete scan.
/// ```compile_fail
/// let _: dx::application::validation_threshold_statistics::ValidationThresholdDetectionPopulation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationThresholdDetectionPopulation {
    version: &'static str,
    binding: Binding,
    scan: ValidationEvaluationScan,
    numerical: ValidationThresholdDetection,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
}
impl ValidationThresholdDetectionPopulation {
    pub fn source_hash(&self) -> &str {
        &self.binding.source_hash
    }
    pub fn dependency_hash(&self) -> &str {
        &self.binding.dependency_source_hash
    }
    pub fn scan(&self) -> &ValidationEvaluationScan {
        &self.scan
    }
    pub fn detection(&self) -> &ComparisonDetectionSummary {
        self.numerical.detection()
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn reference_visits(&self) -> usize {
        self.numerical.reference_visits()
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}

pub struct ValidationThresholdDetectionCollector<'d, 'a> {
    dependencies: &'d ValidationDependencySource<'a>,
    binding: Binding,
    numerical: ValidationThresholdDetectionBuilder,
    pages: usize,
    chain: String,
}

/// Owned first-pass state. Rebinding requires the actual original source and dependencies;
/// this state alone grants neither a published page nor a committed work-unit prefix.
/// ```compile_fail
/// let _: dx::application::validation_threshold_statistics::ValidationThresholdDetectionContinuation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Serialize)]
pub struct ValidationThresholdDetectionContinuation {
    version: &'static str,
    binding: Binding,
    numerical: ValidationThresholdDetectionBuilder,
    pages: usize,
    chain: String,
}
impl ValidationThresholdDetectionContinuation {
    pub(super) fn prepared_prefix(&self) -> impl Serialize + '_ {
        (
            self.version,
            &self.binding,
            self.numerical.prepared_prefix(),
            self.pages,
            &self.chain,
        )
    }
    pub fn accepted_pages(&self) -> usize {
        self.pages
    }
    pub fn reference_visits(&self) -> usize {
        self.numerical.reference_visits()
    }
    pub fn retained_bytes(&self) -> Result<usize> {
        space(&[
            self.numerical.retained_bytes(),
            bytes(&self.binding)?,
            SCRATCH,
        ])
    }
    pub fn resume<'d, 'a>(
        mut self,
        source: &ValidationThresholdSource<'_, '_>,
        dependencies: &'d ValidationDependencySource<'a>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationThresholdDetectionCollector<'d, 'a>> {
        check()?;
        let main = source.main();
        let b = &self.binding;
        if previous_visits < self.reference_visits().max(source.reference_visits())
            || b.source_hash != source.content_hash()
            || b.main_source_hash != main.content_hash()
            || b.dependency_source_hash != dependencies.content_hash()
            || dependencies.source_hash() != main.content_hash()
            || b.model_set_hash != main.models.content_hash()
            || b.scenario_id != source.scenario_id()
            || b.rule_hash != source.rule().content_hash()
            || b.original_counts != main.view().original.counts
            || b.pages != dependencies.preparation().batches.len()
            || self.pages > b.pages
        {
            return Err(conflict("validation_threshold_detection_continuation").into());
        }
        space(&[
            reserved,
            dependencies.working_bytes()?,
            source.retained_bytes(),
            self.retained_bytes()?,
            SCRATCH,
        ])?;
        self.numerical.carry_reference_visits(previous_visits)?;
        self.binding.source_metadata_bytes = source.retained_bytes();
        check()?;
        Ok(ValidationThresholdDetectionCollector {
            dependencies,
            binding: self.binding,
            numerical: self.numerical,
            pages: self.pages,
            chain: self.chain,
        })
    }
}
impl<'d, 'a> ValidationThresholdDetectionCollector<'d, 'a> {
    /// Move the full accumulated state; no original rows are replayed or copied here.
    pub fn into_continuation(self) -> ValidationThresholdDetectionContinuation {
        ValidationThresholdDetectionContinuation {
            version: "m4-validation-threshold-detection-continuation-v1",
            binding: self.binding,
            numerical: self.numerical,
            pages: self.pages,
            chain: self.chain,
        }
    }
    pub fn new(
        source: &ValidationThresholdSource<'_, '_>,
        dependencies: &'d ValidationDependencySource<'a>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        if dependencies.source_hash() != source.main().content_hash()
            || previous_visits < source.reference_visits()
        {
            return Err(conflict("validation_threshold_statistics_source").into());
        }
        let main = source.main();
        let prepared = dependencies.preparation();
        let binding = Binding {
            source_hash: source.content_hash().into(),
            main_source_hash: main.content_hash().into(),
            dependency_source_hash: dependencies.content_hash().into(),
            model_set_hash: main.models.content_hash().into(),
            scenario_id: source.scenario_id().into(),
            rule_hash: source.rule().content_hash().into(),
            original_counts: main.view().original.counts.clone(),
            pages: prepared.batches.len(),
            source_metadata_bytes: source.retained_bytes(),
        };
        let count = prepared.samples.len();
        if count != binding.original_counts.registered
            || count > ValidationRules::baseline().maximum_samples
        {
            return Err(conflict("validation_threshold_statistics_population").into());
        }
        let metadata = count
            .checked_mul(384)
            .ok_or_else(|| capacity("validation_threshold_statistics_samples"))?;
        let held = space(&[binding.held(dependencies, reserved)?, metadata, SCRATCH])?;
        let mut visits = previous_visits;
        let mut samples = Vec::with_capacity(count);
        for position in &prepared.samples {
            tick(&mut visits, check)?;
            let isolation = prepared
                .isolation
                .samples
                .get(position.isolation)
                .ok_or_else(|| conflict("validation_threshold_statistics_isolation"))?;
            if isolation.interval.sample_id != position.sample_id {
                return Err(conflict("validation_threshold_statistics_sample").into());
            }
            samples.push(ComparisonDetectionSample {
                sample_id: position.sample_id.clone(),
                trigger_at: isolation.interval.trigger_at,
            });
        }
        let dates: Vec<_> = main
            .view()
            .original
            .capabilities
            .sources
            .iter()
            .map(|d| {
                d.as_of
                    .with_timezone(&chrono_tz::Asia::Shanghai)
                    .date_naive()
            })
            .collect();
        let models = trigger_models(
            main.origin.registration(),
            main.models,
            main.header.schema(),
        )?;
        let chain = initial_evaluation_chain(main.content_hash())?;
        let numerical = ValidationThresholdDetectionBuilder::new(
            ComparisonDetectionContext {
                policy: source.rule().original_policy(),
                schema: main.header.schema(),
                track: main.view().original.configuration.track,
                samples: &samples,
                source_dates: &dates,
                rules: &main.view().configuration.rules,
            },
            &models,
            source.rule(),
            visits,
            held,
            check,
        )?;
        check()?;
        Ok(Self {
            dependencies,
            binding,
            numerical,
            pages: 0,
            chain,
        })
    }
    pub fn accepted_pages(&self) -> usize {
        self.pages
    }
    pub fn reference_visits(&self) -> usize {
        self.numerical.reference_visits()
    }
    pub fn retained_bytes(&self) -> Result<usize> {
        space(&[
            self.numerical.retained_bytes(),
            bytes(&self.binding)?,
            SCRATCH,
        ])
    }
    pub fn accept(
        &mut self,
        page: &ValidationEvaluationPage,
        derived: &ValidationThresholdPage<'_>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        let visits = self.binding.verify_page(
            page,
            derived,
            self.pages,
            self.reference_visits(),
            previous_visits,
            check,
        )?;
        let held = space(&[
            self.binding.held(self.dependencies, reserved)?,
            bytes(page)?,
            derived.retained_bytes(),
            SCRATCH,
        ])?;
        let visits = AtomicUsize::new(visits);
        self.dependencies.verify_page(
            page,
            space(&[
                reserved,
                self.binding.source_metadata_bytes,
                bytes(&self.binding)?,
                derived.retained_bytes(),
                self.numerical.retained_bytes(),
                SCRATCH,
            ])?,
            &|| reference_check(&visits, check),
        )?;
        let visits = visits.load(Ordering::Relaxed);
        let chain = extend_evaluation_chain(&self.chain, page.content_hash())?;
        let rows: Vec<_> = page.rows().iter().map(|r| r.model_rows()).collect();
        // Final fallible operation is itself atomic and propagates the original application error.
        self.numerical.accept_rows(&rows, visits, held, check)?;
        self.pages += 1;
        self.chain = chain;
        Ok(())
    }
    pub fn finish(
        &self,
        scan: &ValidationEvaluationScan,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationThresholdDetectionPopulation> {
        check()?;
        self.binding.verify_scan(scan, self.pages, &self.chain)?;
        let held = space(&[
            self.binding.held(self.dependencies, reserved)?,
            bytes(scan)?,
            SCRATCH,
        ])?;
        let numerical = self.numerical.finish(previous_visits, held, check)?;
        let metadata = bytes(&(&self.binding, scan))?;
        space(&[
            held,
            self.numerical.retained_bytes(),
            numerical.retained_bytes(),
            metadata,
            metadata,
            SCRATCH,
        ])?;
        let content_hash = content_hash(&(VERSION, &self.binding, scan, numerical.content_hash()))?;
        let retained = space(&[numerical.retained_bytes(), metadata, metadata, SCRATCH])?;
        check()?;
        Ok(ValidationThresholdDetectionPopulation {
            version: VERSION,
            binding: self.binding.clone(),
            scan: scan.clone(),
            numerical,
            content_hash,
            retained,
        })
    }
}

/// Both passes bind the actual complete source, including original episode/snapshot identities.
/// ```compile_fail
/// let _: dx::application::validation_threshold_statistics::ValidationThresholdDelayPopulation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationThresholdDelayPopulation {
    version: &'static str,
    detection_population_hash: String,
    scan: ValidationEvaluationScan,
    numerical: ValidationThresholdDelay,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
}
impl ValidationThresholdDelayPopulation {
    pub fn detection_hash(&self) -> &str {
        &self.detection_population_hash
    }
    pub fn scan(&self) -> &ValidationEvaluationScan {
        &self.scan
    }
    pub fn delay(&self) -> &ComparisonDelaySummary {
        self.numerical.delay()
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn reference_visits(&self) -> usize {
        self.numerical.reference_visits()
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}

pub struct ValidationThresholdDelayCollector<'r, 'd, 'a> {
    detection: &'r ValidationThresholdDetectionPopulation,
    dependencies: &'d ValidationDependencySource<'a>,
    numerical: ValidationThresholdDelayBuilder<'r>,
    pages: usize,
    chain: String,
}

/// Owned second-pass prefix; rebinding preserves the original complete first pass and source.
/// It is prepared state, not a committed work-unit receipt.
/// ```compile_fail
/// let _: dx::application::validation_threshold_statistics::ValidationThresholdDelayContinuation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Serialize)]
pub struct ValidationThresholdDelayContinuation {
    version: &'static str,
    detection_hash: String,
    numerical: NumericalDelayContinuation,
    pages: usize,
    chain: String,
}
impl ValidationThresholdDelayContinuation {
    pub(super) fn prepared_prefix(&self) -> impl Serialize + '_ {
        #[derive(Serialize)]
        struct Prefix<'a, T: Serialize> {
            version: &'static str,
            detection_hash: &'a str,
            numerical: T,
            pages: usize,
            chain: &'a str,
        }
        Prefix {
            version: self.version,
            detection_hash: &self.detection_hash,
            numerical: self.numerical.prepared_prefix(),
            pages: self.pages,
            chain: &self.chain,
        }
    }
    pub fn accepted_pages(&self) -> usize {
        self.pages
    }
    pub fn reference_visits(&self) -> usize {
        self.numerical.reference_visits()
    }
    pub fn retained_bytes(&self) -> Result<usize> {
        space(&[
            self.numerical.retained_bytes()?,
            self.detection_hash.capacity(),
            self.chain.capacity(),
            SCRATCH,
        ])
    }
    pub fn resume<'r, 'd, 'a>(
        self,
        detection: &'r ValidationThresholdDetectionPopulation,
        dependencies: &'d ValidationDependencySource<'a>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationThresholdDelayCollector<'r, 'd, 'a>> {
        check()?;
        if self.version != VERSION
            || self.detection_hash != detection.content_hash()
            || self.pages != self.numerical.accepted_batches()
            || self.pages > detection.scan.pages()
        {
            return Err(conflict("validation_threshold_delay_continuation_original").into());
        }
        let held = space(&[
            detection.binding.held(dependencies, reserved)?,
            detection.retained_bytes(),
            self.retained_bytes()?,
            SCRATCH,
        ])?;
        let numerical =
            self.numerical
                .resume(&detection.numerical, previous_visits, held, check)?;
        check()?;
        Ok(ValidationThresholdDelayCollector {
            detection,
            dependencies,
            numerical,
            pages: self.pages,
            chain: self.chain,
        })
    }
}
impl<'r, 'd, 'a> ValidationThresholdDelayCollector<'r, 'd, 'a> {
    pub fn into_continuation(self) -> ValidationThresholdDelayContinuation {
        ValidationThresholdDelayContinuation {
            version: VERSION,
            detection_hash: self.detection.content_hash().into(),
            numerical: self.numerical.into_continuation(),
            pages: self.pages,
            chain: self.chain,
        }
    }
    pub fn new(
        detection: &'r ValidationThresholdDetectionPopulation,
        dependencies: &'d ValidationDependencySource<'a>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        check()?;
        let held = space(&[
            detection.binding.held(dependencies, reserved)?,
            detection.retained_bytes(),
            SCRATCH,
        ])?;
        let chain = initial_evaluation_chain(&detection.binding.main_source_hash)?;
        let numerical = ValidationThresholdDelayBuilder::new(
            &detection.numerical,
            previous_visits,
            held,
            check,
        )?;
        check()?;
        Ok(Self {
            detection,
            dependencies,
            numerical,
            pages: 0,
            chain,
        })
    }
    pub fn accepted_pages(&self) -> usize {
        self.pages
    }
    pub fn reference_visits(&self) -> usize {
        self.numerical.reference_visits()
    }
    pub fn retained_bytes(&self) -> Result<usize> {
        space(&[self.numerical.retained_bytes(), SCRATCH])
    }
    pub fn accept(
        &mut self,
        page: &ValidationEvaluationPage,
        derived: &ValidationThresholdPage<'_>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<()> {
        let binding = &self.detection.binding;
        let visits = binding.verify_page(
            page,
            derived,
            self.pages,
            self.reference_visits(),
            previous_visits,
            check,
        )?;
        let held = space(&[
            binding.held(self.dependencies, reserved)?,
            self.detection.retained_bytes(),
            bytes(page)?,
            derived.retained_bytes(),
            SCRATCH,
        ])?;
        let visits = AtomicUsize::new(visits);
        self.dependencies.verify_page(
            page,
            space(&[
                reserved,
                binding.source_metadata_bytes,
                bytes(binding)?,
                self.detection.retained_bytes(),
                derived.retained_bytes(),
                self.numerical.retained_bytes(),
                SCRATCH,
            ])?,
            &|| reference_check(&visits, check),
        )?;
        let visits = visits.load(Ordering::Relaxed);
        let chain = extend_evaluation_chain(&self.chain, page.content_hash())?;
        let rows: Vec<_> = page
            .rows()
            .iter()
            .map(|r| ValidationThresholdDelayInput {
                episode_id: &r.original().episode_id,
                snapshot_id: &r.original().snapshot_id,
                rows: r.model_rows(),
            })
            .collect();
        self.numerical.accept(&rows, visits, held, check)?;
        self.pages += 1;
        self.chain = chain;
        Ok(())
    }
    pub fn finish(
        &self,
        scan: &ValidationEvaluationScan,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<ValidationThresholdDelayPopulation> {
        check()?;
        self.detection
            .binding
            .verify_scan(scan, self.pages, &self.chain)?;
        // The two complete scans must attest to the identical original page chain and denominator.
        if scan.page_chain_hash() != self.detection.scan.page_chain_hash() {
            return Err(conflict("validation_threshold_delay_scan").into());
        }
        let held = space(&[
            self.detection.binding.held(self.dependencies, reserved)?,
            self.detection.retained_bytes(),
            bytes(scan)?,
            SCRATCH,
        ])?;
        let numerical = self.numerical.finish(previous_visits, held, check)?;
        let metadata = bytes(&(self.detection.content_hash(), scan))?;
        space(&[
            held,
            self.numerical.retained_bytes(),
            numerical.retained_bytes(),
            metadata,
            metadata,
            SCRATCH,
        ])?;
        let content_hash = content_hash(&(
            VERSION,
            self.detection.content_hash(),
            scan,
            numerical.content_hash(),
        ))?;
        let retained = space(&[numerical.retained_bytes(), metadata, metadata, SCRATCH])?;
        check()?;
        Ok(ValidationThresholdDelayPopulation {
            version: VERSION,
            detection_population_hash: self.detection.content_hash().into(),
            scan: scan.clone(),
            numerical,
            content_hash,
            retained,
        })
    }
}

#[cfg(test)]
#[path = "validation_threshold_statistics_tests.rs"]
mod tests;
