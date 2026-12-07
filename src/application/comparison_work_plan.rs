//! Fixed units over verified complete inputs; receipts and ownership remain persistence concerns.
use super::{
    comparison_cohorts::ComparisonCohortRow,
    comparison_feature_range::ComparisonFeatureRange,
    comparison_request::ComparisonRequest,
    comparison_samples::{ComparisonSampleFeatures, size},
    error::Result,
};
use crate::domain::{
    comparison_rules::ComparisonRules, episode_contract::digest, error::DomainError,
    policy::content_hash, research_capabilities::ResearchBaseline, state_inputs::conflict,
};
use serde::{Deserialize, Serialize};

#[path = "comparison_work_record.rs"]
mod record;
pub use record::ComparisonWorkPlanRecord;

pub const COMPARISON_WORK_VERSION: &str = "m4-comparison-work-plan-v1";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonInputPage {
    pub ordinal: usize,
    pub first_sample: usize,
    pub samples: usize,
    /// Ordered original, numeric and selection roots, bound to the complete range.
    pub content_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ComparisonStatisticsDependency {
    /// B0 freezes its own training label pool, never y² or a feature matrix.
    NotApplicable,
    CompleteBatches {
        batches: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ComparisonWorkKind {
    Statistics {
        batch: usize,
        input_pages: Vec<usize>,
        models: [ResearchBaseline; 6],
    },
    Model {
        baseline: ResearchBaseline,
        statistics: ComparisonStatisticsDependency,
    },
    Prediction {
        input_page: usize,
        models: [ResearchBaseline; 7],
    },
    Summary,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComparisonWorkUnit {
    pub ordinal: usize,
    pub work: ComparisonWorkKind,
    pub content_hash: String,
}

/// Construct only from the actual complete source reader. Serialized plans grant no authority.
///
/// ```compile_fail
/// let _: dx::application::comparison_work_plan::ComparisonWorkPlan =
///     serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn remove_failed_model(plan: &mut dx::application::comparison_work_plan::ComparisonWorkPlan) {
///     plan.units().remove(0);
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ComparisonWorkPlan {
    version: String,
    request_hash: String,
    build_fingerprint: String,
    range_hash: String,
    feature_ledger_hash: String,
    cohort_ledger_hash: String,
    model_schema_hash: String,
    registered_samples: usize,
    input_pages: Vec<ComparisonInputPage>,
    units: Vec<ComparisonWorkUnit>,
    content_hash: String,
}

/// Borrow complete original rows; there is no filtered successful-row representation.
pub struct ComparisonWorkPage<'a> {
    pub features: &'a [ComparisonSampleFeatures],
    pub cohorts: &'a [ComparisonCohortRow],
}

impl ComparisonWorkPlan {
    pub fn new(
        request: &ComparisonRequest,
        range: &ComparisonFeatureRange,
        build: &str,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<Self> {
        Self::new_reserved(request, range, build, 0, check)
    }

    pub(crate) fn new_reserved(
        request: &ComparisonRequest,
        range: &ComparisonFeatureRange,
        build: &str,
        reserved: usize,
        check: &dyn Fn() -> Result<()>,
    ) -> Result<Self> {
        check()?;
        let request_hash = request.business_hash(build)?;
        let features = range.features();
        let cohorts = range.cohorts();
        let count = features.samples.len();
        let rules = &request.rules;
        if features.original != request.original
            || features.request_hash != request_hash
            || cohorts.summary.request_hash != request_hash
            || cohorts.summary.build_fingerprint != build
            || cohorts.summary.feature_ledger_hash != features.content_hash
            || cohorts.summary.model_schema_hash != range.schema().content_hash()
            || features.counts.registered != count
            || cohorts.samples.len() != count
            || request.original.through_batches != count.div_ceil(rules.batch_size)
        {
            return Err(conflict("comparison_work_original").into());
        }
        check_count(count, rules)?;
        // Tuple separators and all still-borrowed range bodies share the same allowance.
        let maximum = shared_allowance(size(range, rules.maximum_frozen_bytes)?, rules)?
            .checked_sub(reserved)
            .ok_or_else(capacity)?;
        let mut plan = Self {
            version: COMPARISON_WORK_VERSION.into(),
            request_hash,
            build_fingerprint: build.into(),
            range_hash: range.content_hash().into(),
            feature_ledger_hash: features.content_hash.clone(),
            cohort_ledger_hash: cohorts.content_hash.clone(),
            model_schema_hash: range.schema().content_hash().into(),
            registered_samples: count,
            input_pages: vec![],
            units: vec![],
            content_hash: "0".repeat(64),
        };
        size(&plan, maximum)?;
        for first in (0..count).step_by(rules.batch_size) {
            check()?;
            let end = (first + rules.batch_size).min(count);
            // Only small references are copied; complete numeric/source bodies stay in range.
            let roots: Vec<_> = features.samples[first..end]
                .iter()
                .zip(&cohorts.samples[first..end])
                .enumerate()
                .map(|(offset, (feature, cohort))| {
                    if feature.original.ordinal != first + offset
                        || cohort.ordinal != first + offset
                        || cohort.original_sample_hash != feature.original.original_sample_hash
                        || cohort.feature_row_hash != feature.content_hash
                        || cohort.selection.sample_id != feature.original.sample_id
                    {
                        return Err(conflict("comparison_work_sample_binding"));
                    }
                    Ok((
                        feature.original.sample_id.as_str(),
                        feature.original.original_sample_hash.as_str(),
                        feature.content_hash.as_str(),
                        cohort.selection.content_hash.as_str(),
                    ))
                })
                .collect::<std::result::Result<_, _>>()?;
            size(&(&plan, &roots), maximum)?;
            let hash = content_hash(&(
                COMPARISON_WORK_VERSION,
                &plan.range_hash,
                &plan.request_hash,
                first,
                &roots,
            ))?;
            drop(roots);
            plan.input_pages.push(ComparisonInputPage {
                ordinal: plan.input_pages.len(),
                first_sample: first,
                samples: end - first,
                content_hash: hash,
            });
            size(&plan, maximum)?;
        }
        // Bind every unit to the same full ordered page inventory and source/build identity.
        let identity = content_hash(&plan)?;
        // The empty plan and new unit vector coexist until the assignment below.
        let units_allowance = maximum
            .checked_sub(size(&plan, maximum)?)
            .and_then(|n| n.checked_sub(3))
            .ok_or_else(capacity)?;
        plan.units = schedule(
            &identity,
            count,
            &plan.input_pages,
            rules,
            units_allowance,
            check,
        )?;
        size(&plan, maximum)?;
        plan.content_hash = content_hash(&plan)?;
        size(&plan, maximum)?;
        check()?;
        Ok(plan)
    }

    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
    pub fn input_pages(&self) -> &[ComparisonInputPage] {
        &self.input_pages
    }
    pub fn units(&self) -> &[ComparisonWorkUnit] {
        &self.units
    }

    /// Position only: the persistence layer must prove this complete committed prefix.
    pub fn next_unit(&self, committed_units: usize) -> Result<Option<&ComparisonWorkUnit>> {
        if committed_units > self.units.len() {
            return Err(conflict("comparison_work_prefix").into());
        }
        Ok(self.units.get(committed_units))
    }

    pub fn input_page<'a>(
        &self,
        range: &'a ComparisonFeatureRange,
        ordinal: usize,
    ) -> Result<ComparisonWorkPage<'a>> {
        if range.content_hash() != self.range_hash {
            return Err(conflict("comparison_work_range").into());
        }
        let page = self
            .input_pages
            .get(ordinal)
            .ok_or_else(|| conflict("comparison_work_page"))?;
        let span = page.first_sample..page.first_sample + page.samples;
        Ok(ComparisonWorkPage {
            features: &range.features().samples[span.clone()],
            cohorts: &range.cohorts().samples[span],
        })
    }
}

fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "comparison_work_plan",
        "complete work plan exceeds registered shared capacity",
    )
}
fn shared_allowance(retained: usize, rules: &ComparisonRules) -> Result<usize> {
    rules
        .maximum_frozen_bytes
        .checked_sub(retained)
        .and_then(|n| n.checked_sub(3))
        .ok_or_else(|| capacity().into())
}
fn check_count(count: usize, rules: &ComparisonRules) -> Result<()> {
    rules.validate()?;
    if count > rules.maximum_samples {
        return Err(capacity().into());
    }
    Ok(())
}

fn schedule(
    identity: &str,
    count: usize,
    pages: &[ComparisonInputPage],
    rules: &ComparisonRules,
    maximum: usize,
    check: &dyn Fn() -> Result<()>,
) -> Result<Vec<ComparisonWorkUnit>> {
    check_count(count, rules)?;
    if !digest(identity) || pages.len() != count.div_ceil(rules.batch_size) {
        return Err(conflict("comparison_work_pages").into());
    }
    for (ordinal, page) in pages.iter().enumerate() {
        let first = ordinal * rules.batch_size;
        if page.ordinal != ordinal
            || page.first_sample != first
            || page.samples != (count - first).min(rules.batch_size)
            || !digest(&page.content_hash)
        {
            return Err(conflict("comparison_work_pages").into());
        }
    }
    let statistics = count.div_ceil(rules.statistics_batch_size);
    let total = statistics + ResearchBaseline::ALL.len() + pages.len() + 1;
    if pages.len() > rules.maximum_batches
        || statistics > rules.maximum_statistics_batches
        || total > rules.maximum_work_units
    {
        return Err(capacity().into());
    }
    let mut units = Vec::with_capacity(total);
    let mut bytes = 2usize;
    size(&units, maximum)?;
    let mut append = |work| -> Result<()> {
        check()?;
        let ordinal = units.len();
        let hash = content_hash(&(COMPARISON_WORK_VERSION, identity, ordinal, &work))?;
        let unit = ComparisonWorkUnit {
            ordinal,
            work,
            content_hash: hash,
        };
        bytes = bytes
            .checked_add(size(&unit, maximum)? + usize::from(ordinal > 0))
            .filter(|n| *n <= maximum)
            .ok_or_else(capacity)?;
        units.push(unit);
        Ok(())
    };
    for batch in 0..statistics {
        append(ComparisonWorkKind::Statistics {
            batch,
            input_pages: (batch * 2..((batch + 1) * 2).min(pages.len())).collect(),
            models: ResearchBaseline::ALL[1..]
                .try_into()
                .expect("six linear models"),
        })?;
    }
    for baseline in ResearchBaseline::ALL {
        append(ComparisonWorkKind::Model {
            baseline,
            statistics: if baseline == ResearchBaseline::B0 {
                ComparisonStatisticsDependency::NotApplicable
            } else {
                ComparisonStatisticsDependency::CompleteBatches {
                    batches: statistics,
                }
            },
        })?;
    }
    for input_page in 0..pages.len() {
        append(ComparisonWorkKind::Prediction {
            input_page,
            models: ResearchBaseline::ALL,
        })?;
    }
    append(ComparisonWorkKind::Summary)?;
    Ok(units)
}

#[cfg(test)]
#[path = "comparison_work_plan_tests.rs"]
mod tests;
