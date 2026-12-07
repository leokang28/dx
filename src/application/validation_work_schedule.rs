//! Private deterministic arithmetic. Only the outer constructor binds physical input authority.
use super::super::validation_product_catalog::ValidationCatalogMetricRule;
use super::*;
use ValidationCatalogProduct as Product;
use ValidationStatisticsWork as Work;

pub(super) enum Source {
    Published {
        rows: usize,
        days: Vec<usize>,
        pages: Vec<(usize, usize)>,
    },
    Failed,
}
#[derive(Clone, Copy)]
pub(super) struct Threshold {
    pub scope_index: usize,
    pub source_index: usize,
}
pub(super) struct Layout<'a> {
    pub products: &'a [Product],
    pub scopes: &'a [ValidationCatalogScope],
    pub strata: &'a [ValidationStrataScope],
    pub metrics: &'a [ValidationCatalogMetricRule],
    pub common_pair_applicable: bool,
    pub complete_graph: bool,
    pub sources: &'a [Source],
    pub thresholds: &'a [Threshold],
}
struct Builder<'a, 'b> {
    identity: &'a str,
    layout: Layout<'a>,
    capacity: usize,
    held: usize,
    allocated: usize,
    visits: &'b mut usize,
    check: Check<'a>,
    out: Contents,
    threshold_results: Vec<Option<usize>>,
}
impl Builder<'_, '_> {
    fn charge(&mut self, n: usize) -> Result<()> {
        let max = ValidationRules::baseline().maximum_frozen_bytes;
        let next = budget(max, &[self.allocated, n])?;
        budget(max, &[self.held, next, next, next, next, SCRATCH])?;
        self.allocated = next;
        Ok(())
    }
    fn product(&self, product: Product) -> Result<usize> {
        self.layout
            .products
            .iter()
            .position(|p| p == &product)
            .ok_or_else(|| conflict("validation_work_missing_product").into())
    }
    fn append(&mut self, work: Work, mut products: Vec<usize>) -> Result<()> {
        tick(self.visits, self.check)?;
        if self.out.units.len() >= self.capacity {
            return Err(capacity("validation_work_units").into());
        }
        products.sort_unstable();
        products.dedup();
        if products.is_empty() || products.iter().any(|p| *p >= self.layout.products.len()) {
            return Err(conflict("validation_work_products").into());
        }
        let ordinal = self.out.units.len();
        let n = size(
            &(&work, &products),
            ValidationRules::baseline().maximum_frozen_bytes,
        )?;
        self.charge(n + 1024 + products.len() * 32)?;
        let hash = content_hash(&(VERSION, self.identity, ordinal, &work, &products))?;
        for &p in &products {
            self.out.product_units[p].push(ordinal);
        }
        self.out.units.push(ValidationStatisticsWorkUnit {
            ordinal,
            work,
            products,
            content_hash: hash,
        });
        Ok(())
    }
    fn source_units(&mut self) -> Result<()> {
        let max = ValidationRules::baseline().maximum_samples;
        let page_size = ValidationRules::baseline().batch_size;
        let mut total = 0usize;
        let sources = self.layout.sources;
        for (source_index, source) in sources.iter().enumerate() {
            let evaluation = self.product(Product::SourceEvaluation { source_index })?;
            let raw = self.product(Product::SourceRawDiagnostics { source_index })?;
            let evidence = self.product(Product::SourceEvidenceAudit { source_index })?;
            let calibration: Vec<_> = ValidationComponent::ALL
                .into_iter()
                .map(|component| {
                    self.product(Product::Calibration {
                        source_index,
                        component,
                    })
                })
                .collect::<Result<_>>()?;
            match source {
                Source::Failed => {
                    let mut products = vec![evaluation, raw, evidence];
                    products.extend(calibration);
                    self.append(Work::FailedSource { source_index }, products)?;
                }
                Source::Published { rows, days, pages } => {
                    total = total
                        .checked_add(*rows)
                        .filter(|n| *n <= ValidationRules::baseline().maximum_total_samples)
                        .ok_or_else(|| capacity("validation_work_source_rows"))?;
                    if *rows > max || pages.len() != rows.div_ceil(page_size) {
                        return Err(conflict("validation_work_source_pages").into());
                    }
                    for (day_ordinal, &candidates) in days.iter().enumerate() {
                        self.append(
                            Work::OriginalDay {
                                source_index,
                                day_ordinal,
                                candidates,
                            },
                            vec![evidence, evaluation],
                        )?;
                    }
                    for (page_ordinal, &(first_sample, samples)) in pages.iter().enumerate() {
                        if first_sample != page_ordinal * page_size
                            || samples != (*rows - first_sample).min(page_size)
                        {
                            return Err(conflict("validation_work_source_pages").into());
                        }
                        self.append(
                            Work::EvaluationPage {
                                source_index,
                                page_ordinal,
                                first_sample,
                                samples,
                            },
                            vec![evaluation, evidence],
                        )?;
                    }
                    for (component, p) in ValidationComponent::ALL.into_iter().zip(calibration) {
                        self.append(
                            Work::SourceRawDiagnostics {
                                source_index,
                                component,
                            },
                            vec![raw],
                        )?;
                        self.append(
                            Work::Calibration {
                                source_index,
                                component,
                            },
                            vec![p],
                        )?;
                    }
                    self.append(
                        Work::SourceComplete { source_index },
                        vec![evaluation, evidence],
                    )?;
                }
            }
        }
        self.append(
            Work::CompleteDependencies,
            vec![self.product(Product::CompleteDependencies)?],
        )
    }
    fn threshold_units(&mut self) -> Result<()> {
        let mut previous_scope = None;
        for &Threshold {
            scope_index,
            source_index,
        } in self.layout.thresholds
        {
            tick(self.visits, self.check)?;
            let scope = self
                .layout
                .scopes
                .get(scope_index)
                .ok_or_else(|| conflict("validation_work_threshold_scope"))?;
            let source = self
                .layout
                .sources
                .get(source_index)
                .ok_or_else(|| conflict("validation_work_threshold_source"))?;
            if previous_scope.is_some_and(|previous| previous >= scope_index)
                || !matches!(scope.scope, ValidationHypothesisScope::ScenarioTest { .. })
                || scope.no_alternative_selected
                || scope.input_sources != [source_index]
                || scope.failed_input_sources
                    != if matches!(source, Source::Failed) {
                        vec![source_index]
                    } else {
                        vec![]
                    }
            {
                return Err(conflict("validation_work_threshold_binding").into());
            }
            previous_scope = Some(scope_index);
            let result = self.product(Product::ScopeResult { scope_index })?;
            let mut first_products = vec![result];
            for &(candidate, baseline) in &scope.contrasts {
                tick(self.visits, self.check)?;
                first_products.push(self.product(Product::PairedTest {
                    scope_index,
                    candidate,
                    baseline,
                })?);
            }
            match source {
                Source::Failed => {
                    self.threshold_results[scope_index] = Some(self.out.units.len());
                    self.append(
                        Work::ThresholdFailedSource {
                            scope_index,
                            source_index,
                        },
                        first_products,
                    )?;
                }
                Source::Published { pages, .. } => {
                    for (page_ordinal, &(first_sample, samples)) in pages.iter().enumerate() {
                        self.append(
                            Work::ThresholdDetectionPage {
                                scope_index,
                                source_index,
                                page_ordinal,
                                first_sample,
                                samples,
                            },
                            first_products.clone(),
                        )?;
                    }
                    let detection_complete_unit = self.out.units.len();
                    self.append(
                        Work::ThresholdDetectionComplete {
                            scope_index,
                            source_index,
                        },
                        first_products,
                    )?;
                    for (page_ordinal, &(first_sample, samples)) in pages.iter().enumerate() {
                        self.append(
                            Work::ThresholdDelayPage {
                                scope_index,
                                source_index,
                                page_ordinal,
                                first_sample,
                                samples,
                                detection_complete_unit,
                            },
                            vec![result],
                        )?;
                    }
                    self.threshold_results[scope_index] = Some(self.out.units.len());
                    self.append(
                        Work::ThresholdDelayComplete {
                            scope_index,
                            source_index,
                            detection_complete_unit,
                        },
                        vec![result],
                    )?;
                }
            }
        }
        Ok(())
    }
    fn range(
        &mut self,
        scope_index: usize,
        selection: ValidationWorkRangeKind,
        counts: Option<&ValidationStrataCounts>,
    ) -> Result<()> {
        tick(self.visits, self.check)?;
        let scopes = self.layout.scopes;
        let scope = &scopes[scope_index];
        let complete = scope.failed_input_sources.is_empty() && !scope.no_alternative_selected;
        let physical = counts.map_or(0, |c| c.physical.rows.registered);
        let representatives = counts
            .and_then(|c| c.represented.as_ref())
            .map(|c| c.rows.registered);
        let groups = counts
            .and_then(|c| c.dependencies.as_ref())
            .map(|c| c.groups.len());
        if physical > ValidationRules::baseline().maximum_total_samples
            || representatives.is_some_and(|n| n > physical)
            || (!scope.no_alternative_selected
                && self.layout.complete_graph != representatives.is_some())
            || representatives.is_some() != groups.is_some()
        {
            return Err(conflict("validation_work_range_counts").into());
        }
        let range_index = self.out.ranges.len();
        self.charge(1024)?;
        self.out.ranges.push(ValidationWorkRange {
            scope_index,
            selection,
            published_physical_rows: physical,
            complete_physical_rows: complete.then_some(physical),
            representative_rows: representatives,
            original_groups: groups,
            no_alternative_selected: scope.no_alternative_selected,
            complete_graph_available: self.layout.complete_graph,
        });
        let metrics = self.layout.metrics;
        for component in ValidationComponent::ALL {
            let product = match selection {
                ValidationWorkRangeKind::Total => self.product(Product::ComponentTest {
                    scope_index,
                    component,
                })?,
                ValidationWorkRangeKind::Stratum { dimension, .. }
                | ValidationWorkRangeKind::UnselectedStratum { dimension } => {
                    self.product(Product::StratifiedTest {
                        scope_index,
                        dimension,
                    })?
                }
            };
            for rule in metrics {
                self.series(
                    range_index,
                    product,
                    ValidationSeriesSubject::Component { component },
                    rule,
                )?;
            }
        }
        for &(candidate, baseline) in &scope.contrasts {
            let product = match selection {
                ValidationWorkRangeKind::Total => self.product(Product::PairedTest {
                    scope_index,
                    candidate,
                    baseline,
                })?,
                ValidationWorkRangeKind::Stratum { dimension, .. }
                | ValidationWorkRangeKind::UnselectedStratum { dimension } => {
                    self.product(Product::StratifiedTest {
                        scope_index,
                        dimension,
                    })?
                }
            };
            for rule in metrics {
                if ValidationCatalogMetric::PAIRED.contains(&rule.metric) {
                    self.series(
                        range_index,
                        product,
                        ValidationSeriesSubject::Pair {
                            candidate,
                            baseline,
                        },
                        rule,
                    )?;
                }
            }
        }
        Ok(())
    }
    fn series(
        &mut self,
        range_index: usize,
        product_index: usize,
        subject: ValidationSeriesSubject,
        rule: &ValidationCatalogMetricRule,
    ) -> Result<()> {
        tick(self.visits, self.check)?;
        let range = &self.out.ranges[range_index];
        let paired = matches!(subject, ValidationSeriesSubject::Pair { .. });
        let applicable = !paired || self.layout.common_pair_applicable;
        let calculate = applicable
            && rule.applicability == ValidationCatalogApplicability::PendingOriginalEvaluation
            && range.representative_rows.is_some();
        let mut series = ValidationWorkSeries {
            ordinal: self.out.series.len(),
            range_index,
            product_index,
            subject,
            metric: rule.metric,
            applicability: rule.applicability,
            common_pair_applicable: applicable,
            row_upper_bound: range.representative_rows,
            interval_selections: if paired { 3 } else { 1 },
            mathematical_batches: if calculate { 32 } else { 0 },
            work_key: String::new(),
        };
        self.charge(size(&series, ValidationRules::baseline().maximum_frozen_bytes)? + 512)?;
        series.work_key = content_hash(&(VERSION, self.identity, "series", &series))?;
        self.out.series.push(series);
        Ok(())
    }
    fn ranges(&mut self) -> Result<()> {
        if self.layout.scopes.len() != self.layout.strata.len()
            || self
                .layout
                .metrics
                .iter()
                .map(|m| m.metric)
                .collect::<Vec<_>>()
                != ValidationCatalogMetric::ALL
        {
            return Err(conflict("validation_work_layout").into());
        }
        let scopes = self.layout.scopes;
        let strata = self.layout.strata;
        for (index, (scope, strata)) in scopes.iter().zip(strata).enumerate() {
            tick(self.visits, self.check)?;
            if scope.scope != strata.scope
                || scope.input_sources != strata.input_sources
                || scope.failed_input_sources != strata.failed_input_sources
                || scope.no_alternative_selected != strata.no_alternative_selected
            {
                return Err(conflict("validation_work_scope").into());
            }
            if scope.no_alternative_selected {
                if strata.test.is_some() || strata.complete_physical_rows.is_some() {
                    return Err(conflict("validation_work_unselected").into());
                }
                self.range(index, ValidationWorkRangeKind::Total, None)?;
                for dimension in ValidationCatalogStratum::ALL {
                    self.range(
                        index,
                        ValidationWorkRangeKind::UnselectedStratum { dimension },
                        None,
                    )?;
                }
            } else {
                let summary = strata
                    .test
                    .as_ref()
                    .ok_or_else(|| conflict("validation_work_scope_summary"))?;
                if strata.complete_physical_rows
                    != scope
                        .failed_input_sources
                        .is_empty()
                        .then_some(summary.total.physical.rows.registered)
                {
                    return Err(conflict("validation_work_scope_total").into());
                }
                self.range(index, ValidationWorkRangeKind::Total, Some(&summary.total))?;
                // Actual inventory order, including every unknown/unsupported bucket; never infer
                // category counts from model availability or discard zero-count categories.
                for bucket in &summary.buckets {
                    self.range(
                        index,
                        ValidationWorkRangeKind::Stratum {
                            dimension: bucket.dimension,
                            band: bucket.band,
                        },
                        Some(&bucket.counts),
                    )?;
                }
                for dimension in ValidationCatalogStratum::ALL {
                    if !summary.buckets.iter().any(|b| b.dimension == dimension) {
                        return Err(conflict("validation_work_missing_dimension").into());
                    }
                }
            }
        }
        Ok(())
    }
    fn series_products(&self, series: &[usize]) -> Vec<usize> {
        series
            .iter()
            .map(|i| self.out.series[*i].product_index)
            .collect()
    }
    fn input_groups(&mut self) -> Result<()> {
        let mut available = Vec::new();
        let mut unavailable = Vec::new();
        let mut rows = 0usize;
        let mut pages = 0usize;
        let maximum = ValidationRules::baseline().maximum_total_samples;
        for i in 0..self.out.series.len() {
            let s = &self.out.series[i];
            if s.mathematical_batches == 0 {
                unavailable.push(i);
                if unavailable.len() == 128 {
                    let ids = std::mem::take(&mut unavailable);
                    let p = self.series_products(&ids);
                    self.append(Work::UnavailableStatistics { series: ids }, p)?;
                }
                continue;
            }
            let n = s
                .row_upper_bound
                .ok_or_else(|| conflict("validation_work_rows"))?;
            let groups = self.out.ranges[s.range_index]
                .original_groups
                .ok_or_else(|| conflict("validation_work_groups"))?;
            if available.len() == MAXIMUM_STATISTICS_GROUP_SERIES || rows + n > maximum {
                let ids = std::mem::take(&mut available);
                let p = self.series_products(&ids);
                self.append(
                    Work::StatisticsInputs {
                        series: ids,
                        row_upper_bound: rows,
                        input_pages_upper_bound: pages,
                    },
                    p,
                )?;
                rows = 0;
                pages = 0;
            }
            available.push(i);
            rows += n;
            // The immutable numeric input and bootstrap frame have separate row directories.
            pages += n.div_ceil(128) + groups.div_ceil(128);
        }
        if !available.is_empty() {
            let p = self.series_products(&available);
            self.append(
                Work::StatisticsInputs {
                    series: available,
                    row_upper_bound: rows,
                    input_pages_upper_bound: pages,
                },
                p,
            )?;
        }
        if !unavailable.is_empty() {
            let p = self.series_products(&unavailable);
            self.append(
                Work::UnavailableStatistics {
                    series: unavailable,
                },
                p,
            )?;
        }
        Ok(())
    }
    fn packet(
        &mut self,
        spans: &mut Vec<ValidationWorkBatchSpan>,
        rows: &mut usize,
        batches: &mut usize,
    ) -> Result<()> {
        if spans.is_empty() {
            return Ok(());
        }
        let products =
            self.series_products(&spans.iter().map(|s| s.series_index).collect::<Vec<_>>());
        let work = Work::Resampling {
            spans: std::mem::take(spans),
            replicate_rows_upper_bound: *rows,
            output_pages: batches.div_ceil(4),
        };
        self.out.mathematical_batches += *batches;
        self.out.replicate_rows_upper_bound = self
            .out
            .replicate_rows_upper_bound
            .checked_add(*rows)
            .ok_or_else(|| capacity("validation_work_replicate_rows"))?;
        *rows = 0;
        *batches = 0;
        self.append(work, products)
    }
    fn resampling(&mut self) -> Result<()> {
        let mut spans = Vec::new();
        let mut rows = 0usize;
        let mut batches = 0usize;
        for series_index in 0..self.out.series.len() {
            if self.out.series[series_index].mathematical_batches == 0 {
                continue;
            }
            let per_batch = self.out.series[series_index]
                .row_upper_bound
                .ok_or_else(|| conflict("validation_work_rows"))?
                .checked_mul(32)
                .filter(|n| *n <= MAXIMUM_PACKET_REPLICATE_ROWS)
                .ok_or_else(|| capacity("validation_work_batch_rows"))?;
            let mut first_batch = 0;
            while first_batch < 32 {
                tick(self.visits, self.check)?;
                let slots = (MAXIMUM_EXPANDED_PACKET_BATCHES - batches).min(
                    (MAXIMUM_PACKET_REPLICATE_ROWS - rows)
                        .checked_div(per_batch)
                        .unwrap_or(32),
                );
                if slots == 0 || spans.len() == MAXIMUM_PACKET_SERIES {
                    self.packet(&mut spans, &mut rows, &mut batches)?;
                    continue;
                }
                let n = slots.min(32 - first_batch);
                spans.push(ValidationWorkBatchSpan {
                    series_index,
                    first_batch,
                    batches: n,
                });
                batches += n;
                rows += per_batch * n;
                first_batch += n;
                if first_batch < 32 {
                    self.packet(&mut spans, &mut rows, &mut batches)?;
                }
            }
        }
        self.packet(&mut spans, &mut rows, &mut batches)
    }
    fn intervals(&mut self) -> Result<()> {
        let mut ids = Vec::new();
        let mut observations = 0usize;
        for i in 0..self.out.series.len() {
            if self.out.series[i].mathematical_batches == 0 {
                continue;
            }
            ids.push(i);
            observations += 1024 * self.out.series[i].interval_selections;
            if ids.len() == MAXIMUM_STATISTICS_GROUP_SERIES {
                let series = std::mem::take(&mut ids);
                let p = self.series_products(&series);
                self.append(
                    Work::Intervals {
                        series,
                        observation_rows: observations,
                        output_pages: observations / 128,
                    },
                    p,
                )?;
                observations = 0;
            }
        }
        if !ids.is_empty() {
            let p = self.series_products(&ids);
            self.append(
                Work::Intervals {
                    series: ids,
                    observation_rows: observations,
                    output_pages: observations / 128,
                },
                p,
            )?;
        }
        Ok(())
    }
    fn finish_units(&mut self) -> Result<()> {
        for scope_index in 0..self.layout.scopes.len() {
            self.append(
                Work::ScopeResult {
                    scope_index,
                    threshold_result_unit: self.threshold_results[scope_index],
                },
                vec![self.product(Product::ScopeResult { scope_index })?],
            )?;
        }
        let products = self.layout.products;
        for (holm, p) in products.iter().enumerate() {
            if let Product::HolmFamily { family_index } = p {
                let mut members: Vec<_> = self
                    .layout
                    .products
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| {
                        matches!(p,Product::Hypothesis {family_index:f,..} if f==family_index)
                            .then_some(i)
                    })
                    .collect();
                let hypotheses = members.len();
                if hypotheses == 0 || hypotheses > 64 {
                    return Err(conflict("validation_work_family").into());
                }
                members.push(holm);
                self.append(
                    Work::HypothesesAndHolm {
                        family_index: *family_index,
                        hypotheses,
                    },
                    members,
                )?;
            }
        }
        self.append(
            Work::ReleaseDecision,
            vec![self.product(Product::ReleaseDecision)?],
        )?;
        self.append(Work::Summary, vec![self.product(Product::Summary)?])?;
        if self.out.product_units.iter().any(Vec::is_empty) {
            return Err(conflict("validation_work_unmapped_product").into());
        }
        Ok(())
    }
}

pub(super) fn build(
    identity: &str,
    layout: Layout<'_>,
    capacity: usize,
    held: usize,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<Contents> {
    if capacity == 0 || capacity > ValidationRules::baseline().maximum_work_units {
        return Err(capacity_error());
    }
    let product_count = layout.products.len();
    let scope_count = layout.scopes.len();
    let mut b = Builder {
        identity,
        layout,
        capacity,
        held,
        allocated: 0,
        visits,
        check,
        out: Contents {
            ranges: vec![],
            series: vec![],
            units: vec![],
            product_units: vec![vec![]; product_count],
            mathematical_batches: 0,
            replicate_rows_upper_bound: 0,
        },
        threshold_results: vec![None; scope_count],
    };
    b.charge(
        product_count * std::mem::size_of::<Vec<usize>>()
            + scope_count * std::mem::size_of::<Option<usize>>(),
    )?;
    b.source_units()?;
    b.threshold_units()?;
    b.ranges()?;
    b.input_groups()?;
    b.resampling()?;
    b.intervals()?;
    b.finish_units()?;
    tick(b.visits, b.check)?;
    Ok(b.out)
}
fn capacity_error() -> super::super::error::AppError {
    capacity("validation_work_units").into()
}
