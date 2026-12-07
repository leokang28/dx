//! Compact planning facts from a complete original publication, not caller-supplied counts.
use super::{
    comparison_feature_range::ComparisonFeatureDayReceipt,
    comparison_queries::{ComparisonReadContext, ComparisonUnitIndex},
    comparison_samples::size,
    comparison_summary_preparation::budget,
    comparison_work_plan::{ComparisonInputPage, ComparisonWorkKind},
    error::Result,
    history_inputs::capacity,
    research_queries::ResearchReadContext,
    research_samples::ResearchSampleCounts,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_manifest::ValidationManifest,
};
use crate::domain::{
    policy::content_hash, research_capabilities::ResearchBaseline, state_inputs::conflict,
    validation_rules::ValidationRules,
};
use serde::Serialize;

const VERSION: &str = "m4-validation-planning-source-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

#[derive(Debug, Serialize)]
pub struct ValidationPlanningPage {
    pub input: ComparisonInputPage,
    pub prediction: ComparisonUnitIndex,
}
#[derive(Debug, Serialize)]
struct Directory {
    pages: Vec<ValidationPlanningPage>,
    models: Vec<ComparisonUnitIndex>,
    summary: ComparisonUnitIndex,
}

/// Original publication references only. Page-body freezing and child failures are separate facts.
/// ```compile_fail
/// let _: dx::application::validation_planning_source::ValidationPlanningSource = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn remove_page(p: &mut dx::application::validation_planning_source::ValidationPlanningSource) {
///     p.pages().remove(0);
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationPlanningSource {
    version: &'static str,
    manifest_hash: String,
    scenario_id: String,
    source_hash: String,
    original: ResearchReadContext,
    comparison: ComparisonReadContext,
    original_counts: ResearchSampleCounts,
    comparison_plan_hash: String,
    model_set_hash: String,
    directory: Directory,
    days: Vec<ComparisonFeatureDayReceipt>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}

fn tick(visits: &mut usize, check: Check<'_>) -> Result<()> {
    check()?;
    *visits = visits
        .checked_add(1)
        .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
        .ok_or_else(|| capacity("validation_planning_source_visits"))?;
    Ok(())
}

impl ValidationPlanningSource {
    /// Reservation includes other live inputs; source-owned reservation is charged separately.
    pub fn capture(
        manifest: &ValidationManifest,
        source: &ValidationEvaluationSource<'_>,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_>,
    ) -> Result<Self> {
        let mut visits = previous_visits;
        tick(&mut visits, check)?;
        let rules = ValidationRules::baseline();
        let maximum = rules.maximum_frozen_bytes;
        let declaration = size(manifest, rules.maximum_request_bytes)?;
        let held = budget(
            maximum,
            &[
                reserved,
                source.reserved,
                source.retained_bytes(),
                source.retained_bytes(),
                declaration,
                declaration,
                declaration,
                declaration,
                SCRATCH,
            ],
        )?;
        let manifest = manifest.normalized()?;
        // Also rejects threshold aliases and changed declarations with the same scenario name.
        source.verify_dependency_manifest(&manifest, check)?;
        let manifest_hash = content_hash(&manifest)?;
        let view = source.view();
        let days = &source.origin.registration().header().days;
        let original_bytes = size(
            &(
                &view.context,
                &view.original.context,
                &view.original.counts,
                view.plan.input_pages(),
                &view.units,
                days,
            ),
            maximum,
        )?;
        // Admitted before copies and hashing; small new field names/identities fit SCRATCH.
        budget(
            maximum,
            &[
                held,
                original_bytes,
                original_bytes,
                original_bytes,
                SCRATCH,
            ],
        )?;
        let directory = directory(
            view.original.counts.registered,
            view.plan.input_pages(),
            &view.units,
            &mut visits,
            check,
        )?;
        for (ordinal, day) in days.iter().enumerate() {
            tick(&mut visits, check)?;
            if day.ordinal != ordinal {
                return Err(conflict("validation_planning_source_days").into());
            }
        }
        let mut out = Self {
            version: VERSION,
            manifest_hash,
            scenario_id: source.scenario_id().into(),
            source_hash: source.content_hash().into(),
            original: view.original.context.clone(),
            comparison: view.context.clone(),
            original_counts: view.original.counts.clone(),
            comparison_plan_hash: view.plan.content_hash().into(),
            model_set_hash: source.models.content_hash().into(),
            directory,
            days: days.clone(),
            content_hash: String::new(),
            retained: 0,
            reference_visits: 0,
        };
        let output_bytes = size(&out, maximum)?;
        budget(
            maximum,
            &[held, output_bytes, output_bytes, output_bytes, SCRATCH],
        )?;
        tick(&mut visits, check)?;
        out.content_hash = content_hash(&(VERSION, &out))?;
        out.retained = budget(maximum, &[size(&out, maximum)?, SCRATCH])?;
        out.reference_visits = visits;
        budget(maximum, &[held, out.retained])?;
        check()?;
        Ok(out)
    }
    pub fn manifest_hash(&self) -> &str {
        &self.manifest_hash
    }
    pub fn scenario_id(&self) -> &str {
        &self.scenario_id
    }
    pub fn source_hash(&self) -> &str {
        &self.source_hash
    }
    pub fn original_context(&self) -> &ResearchReadContext {
        &self.original
    }
    pub fn comparison_context(&self) -> &ComparisonReadContext {
        &self.comparison
    }
    pub fn original_counts(&self) -> &ResearchSampleCounts {
        &self.original_counts
    }
    pub fn pages(&self) -> &[ValidationPlanningPage] {
        &self.directory.pages
    }
    pub fn models(&self) -> &[ComparisonUnitIndex] {
        &self.directory.models
    }
    pub fn summary(&self) -> &ComparisonUnitIndex {
        &self.directory.summary
    }
    pub fn days(&self) -> &[ComparisonFeatureDayReceipt] {
        &self.days
    }
    pub fn comparison_plan_hash(&self) -> &str {
        &self.comparison_plan_hash
    }
    pub fn model_set_hash(&self) -> &str {
        &self.model_set_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.reference_visits
    }
}

// Pure directory projection. Only capture, with an opaque actual source, can create the outer proof.
fn directory(
    count: usize,
    pages: &[ComparisonInputPage],
    publications: &[ComparisonUnitIndex],
    visits: &mut usize,
    check: Check<'_>,
) -> Result<Directory> {
    let rules = ValidationRules::baseline();
    if count > rules.maximum_samples
        || pages.len() != count.div_ceil(rules.batch_size)
        || publications.len() > rules.maximum_work_units
    {
        return Err(capacity("validation_planning_source_directory").into());
    }
    let mut out = Vec::with_capacity(pages.len());
    let mut models = Vec::with_capacity(7);
    let mut summary = None;
    for (ordinal, entry) in publications.iter().enumerate() {
        tick(visits, check)?;
        if entry.unit.ordinal != ordinal {
            return Err(conflict("validation_planning_source_publication_order").into());
        }
        match &entry.unit.work {
            ComparisonWorkKind::Statistics { .. } => {}
            ComparisonWorkKind::Model { baseline, .. } => {
                if ResearchBaseline::ALL.get(models.len()) != Some(baseline) {
                    return Err(conflict("validation_planning_source_models").into());
                }
                models.push(entry.clone());
            }
            ComparisonWorkKind::Prediction {
                input_page,
                models: used,
            } => {
                let page = pages
                    .get(out.len())
                    .ok_or_else(|| conflict("validation_planning_source_extra_page"))?;
                if *input_page != out.len()
                    || page.ordinal != *input_page
                    || page.first_sample != input_page * rules.batch_size
                    || page.samples != (count - page.first_sample).min(rules.batch_size)
                    || used != &ResearchBaseline::ALL
                {
                    return Err(conflict("validation_planning_source_page").into());
                }
                out.push(ValidationPlanningPage {
                    input: page.clone(),
                    prediction: entry.clone(),
                });
            }
            ComparisonWorkKind::Summary => {
                if summary.is_some() || ordinal + 1 != publications.len() {
                    return Err(conflict("validation_planning_source_summary").into());
                }
                summary = Some(entry.clone());
            }
        }
    }
    if out.len() != pages.len() || models.len() != ResearchBaseline::ALL.len() {
        return Err(conflict("validation_planning_source_complete").into());
    }
    Ok(Directory {
        pages: out,
        models,
        summary: summary.ok_or_else(|| conflict("validation_planning_source_summary"))?,
    })
}

#[cfg(test)]
#[path = "validation_planning_source_tests.rs"]
mod tests;
