use super::*;
use crate::application::{
    comparison_feature_range::ComparisonFeatureDayReceipt,
    comparison_queries::{ComparisonReadContext, ComparisonUnitIndex},
    comparison_request::ComparisonRequest,
    comparison_work_plan::ComparisonInputPage,
    research_capability_sources::ResearchCapabilityInventory,
    research_queries::ResearchReadContext,
    research_samples::ResearchSampleCounts,
    validation_dependency_inventory::ValidationDependencyScenarioBinding as Binding,
    validation_manifest::{ValidationModelAlternative, ValidationScenarioKind},
    validation_parent_plan::ValidationParentStageKind,
    validation_registered_sources::candidates,
    validation_sensitivity::assessment,
    validation_sensitivity_source::{registered, registered_validation_model_rules},
    validation_sources::ValidationSourceSelection,
};
use crate::domain::{
    comparison_models::comparison_model_schema,
    policy::content_hash,
    research_candidates::ResearchCandidateCounts,
    research_capabilities::{ResearchBaseline, derive_capabilities},
    research_request::ResearchRunRequest,
};
use uuid::Uuid;

fn selected(kind: &ValidationScenarioKind) -> Option<&ValidationSourceSelection> {
    match kind {
        ValidationScenarioKind::Main { source }
        | ValidationScenarioKind::TrainingWindow { source, .. }
        | ValidationScenarioKind::ModelVersion {
            alternative: ValidationModelAlternative::Selected { source },
            ..
        } => Some(source),
        _ => None,
    }
}
pub(super) fn verify(
    body: &Value,
    request: &ValidationProtocolRequest,
    parent: &ValidationParentPlan,
    mode: &str,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    let sources = array(&body["sources"])?;
    if sources.len() + 1 != parent.total_stages() {
        return Err(conflict("validation_preparation_document_sources").into());
    }
    let mut physical = 0;
    let mut logical = 0;
    for (index, source) in sources.iter().enumerate() {
        check()?;
        let ValidationParentStageKind::Source {
            scenario_id,
            fold_id,
            selection_hash,
            ..
        } = &parent.stages()[index].work
        else {
            return Err(conflict("validation_preparation_document_source_stage").into());
        };
        let declaration = request
            .manifest
            .scenarios
            .iter()
            .find(|s| &s.scenario_id == scenario_id)
            .and_then(|s| selected(&s.evaluation))
            .ok_or_else(|| conflict("validation_preparation_document_source_selection"))?;
        if number(&source["source_index"])? != index
            || source["scenario_id"] != *scenario_id
            || source["fold_id"] != *fold_id
            || !digest(string(&source["source_index_hash"])?)
            || typed::<Uuid>(&source["first_manifest_id"])?.is_nil()
        {
            return Err(conflict("validation_preparation_document_source_anchor").into());
        }
        let observed = match declaration {
            ValidationSourceSelection::RegisteredRun {
                research,
                research_build_fingerprint,
                ..
            } if mode == "registered_run" => {
                keys(
                    source,
                    &[
                        "source_index",
                        "scenario_id",
                        "fold_id",
                        "selection_hash",
                        "source_index_hash",
                        "first_manifest_id",
                        "capabilities",
                        "candidates",
                    ],
                )?;
                if source["selection_hash"] != content_hash(declaration)? {
                    return Err(conflict("validation_preparation_document_selection_hash").into());
                }
                capabilities(
                    &source["capabilities"],
                    research,
                    research_build_fingerprint,
                    check,
                )?;
                let counts: ResearchCandidateCounts = typed(&source["candidates"])?;
                if json(&counts)? != source["candidates"] {
                    return Err(conflict("validation_preparation_document_candidates").into());
                }
                counts.registered_samples
            }
            ValidationSourceSelection::RetrospectiveReview { comparison }
                if mode == "retrospective_review" =>
            {
                keys(
                    source,
                    &[
                        "source_index",
                        "scenario_id",
                        "fold_id",
                        "selection_hash",
                        "source_index_hash",
                        "research_preparation_hash",
                        "first_manifest_id",
                        "capabilities",
                        "parameters",
                        "registered_rules",
                        "planning",
                    ],
                )?;
                if source["selection_hash"] != *selection_hash {
                    return Err(conflict("validation_preparation_document_selection_hash").into());
                }
                retrospective(source, comparison, request, scenario_id, check)?
            }
            _ => return Err(conflict("validation_preparation_document_source_mode").into()),
        };
        let aliases = parent.scenarios().iter().filter(|s| matches!(s.binding,
            Binding::Actual {source_index} | Binding::ReusedMain {source_index} if source_index == index)).count();
        (physical, logical) = candidates(physical, logical, observed, aliases)?;
    }
    if mode == "registered_run" {
        if number(&body["observed_physical_candidates"])? != physical
            || number(&body["observed_scenario_candidates"])? != logical
        {
            return Err(conflict("validation_preparation_document_population").into());
        }
    } else {
        retrospective_inventory(body, request, parent, physical, logical, check)?;
    }
    Ok(())
}
fn capabilities(
    value: &Value,
    research: &ResearchRunRequest,
    build: &str,
    check: RegistrationSourceCheck<'_>,
) -> Result<ResearchCapabilityInventory> {
    check()?;
    let caps: ResearchCapabilityInventory = typed(value)?;
    let rules = &research.rules;
    let history = &value["history"];
    if json(&caps)? != *value
        || caps.content_hash != caps.fingerprint(rules)?
        || caps.history.request_hash != research.business_hash(build)?
        || caps.history.content_hash
            != hash(
                &(
                    "research-history-index-v1",
                    &history["request_hash"],
                    &history["sources"],
                    &history["days"],
                ),
                check,
            )?
        || caps.days.len() != caps.history.days.len()
    {
        return Err(conflict("validation_preparation_document_capabilities").into());
    }
    for (index, day) in caps.days.iter().enumerate() {
        check()?;
        if day.ordinal != index || day.content_hash != day.fingerprint(rules)? {
            return Err(conflict("validation_preparation_document_capability_day").into());
        }
    }
    if caps.matrix
        != derive_capabilities(
            caps.days.iter().map(|d| d.day.clone()).collect(),
            &research.target.response,
            &research.random_seed,
            rules,
        )?
    {
        return Err(conflict("validation_preparation_document_capability_matrix").into());
    }
    Ok(caps)
}
fn retrospective(
    source: &Value,
    selected: &ComparisonReadContext,
    request: &ValidationProtocolRequest,
    scenario_id: &str,
    check: RegistrationSourceCheck<'_>,
) -> Result<usize> {
    let planning = &source["planning"];
    keys(
        planning,
        &[
            "version",
            "manifest_hash",
            "scenario_id",
            "source_hash",
            "original",
            "comparison",
            "original_counts",
            "comparison_plan_hash",
            "model_set_hash",
            "directory",
            "days",
            "content_hash",
        ],
    )?;
    root(planning, "m4-validation-planning-source-v1", check)?;
    let original: ResearchReadContext = typed(&planning["original"])?;
    let comparison: ComparisonReadContext = typed(&planning["comparison"])?;
    original.validate()?;
    comparison.validate()?;
    if &comparison != selected
        || planning["manifest_hash"] != content_hash(&request.manifest)?
        || planning["scenario_id"] != scenario_id
        || original.source_index_hash != source["source_index_hash"]
        || original.preparation_hash != source["research_preparation_hash"]
    {
        return Err(conflict("validation_preparation_document_original_context").into());
    }
    keys(&source["parameters"], &["research", "comparison", "schema"])?;
    let research: ResearchRunRequest = typed(&source["parameters"]["research"])?;
    let compare: ComparisonRequest = typed(&source["parameters"]["comparison"])?;
    research.validate()?;
    compare.validate()?;
    if compare.original != original
        || research.business_hash(&original.build_fingerprint)? != original.business_hash
        || compare.business_hash(&comparison.build_fingerprint)? != comparison.business_hash
    {
        return Err(conflict("validation_preparation_document_original_parameters").into());
    }
    let caps = capabilities(
        &source["capabilities"],
        &research,
        &original.build_fingerprint,
        check,
    )?;
    let schema = comparison_model_schema(&caps.matrix, &compare.rules)?;
    let model_rules = registered(
        &research.rules,
        &compare.rules,
        schema.model_fields_version(),
        schema.feature_version(),
    )?;
    if json(&schema)? != source["parameters"]["schema"]
        || json(&model_rules)? != source["registered_rules"]
    {
        return Err(conflict("validation_preparation_document_original_rules").into());
    }
    let count = complete::<ResearchSampleCounts>(&planning["original_counts"])?.registered;
    for name in [
        "manifest_hash",
        "source_hash",
        "comparison_plan_hash",
        "model_set_hash",
    ] {
        if !digest(string(&planning[name])?) {
            return Err(conflict("validation_preparation_document_publication_hash").into());
        }
    }
    let directory = &planning["directory"];
    keys(directory, &["pages", "models", "summary"])?;
    let pages = array(&directory["pages"])?;
    let models = array(&directory["models"])?;
    publication(&directory["summary"], &comparison)?;
    if pages.len() != count.div_ceil(request.rules.batch_size)
        || models.len() != 7
        || directory["summary"]["unit"]["work"]["kind"] != "summary"
        || number(&directory["summary"]["unit"]["ordinal"])? + 1 != comparison.through_units
    {
        return Err(conflict("validation_preparation_document_publications").into());
    }
    for (n, page) in pages.iter().enumerate() {
        check()?;
        keys(page, &["input", "prediction"])?;
        let input: ComparisonInputPage = complete(&page["input"])?;
        if !digest(&input.content_hash) {
            return Err(conflict("validation_preparation_document_publication_hash").into());
        }
        publication(&page["prediction"], &comparison)?;
        if number(&page["input"]["ordinal"])? != n
            || number(&page["input"]["first_sample"])? != n * request.rules.batch_size
            || number(&page["input"]["samples"])?
                != (count - n * request.rules.batch_size).min(request.rules.batch_size)
            || number(&page["prediction"]["unit"]["work"]["input_page"])? != n
        {
            return Err(conflict("validation_preparation_document_pages").into());
        }
    }
    for (n, model) in models.iter().enumerate() {
        check()?;
        publication(model, &comparison)?;
        if model["unit"]["work"]["kind"] != "model"
            || model["unit"]["work"]["baseline"] != json(&ResearchBaseline::ALL[n])?
        {
            return Err(conflict("validation_preparation_document_models").into());
        }
    }
    for (n, day) in array(&planning["days"])?.iter().enumerate() {
        check()?;
        let receipt: ComparisonFeatureDayReceipt = complete(day)?;
        receipt.context.validate()?;
        if receipt.ordinal != n
            || !digest(&receipt.candidate_day_hash)
            || !digest(&receipt.content_hash)
            || receipt.source_material_hashes.values().any(|h| !digest(h))
        {
            return Err(conflict("validation_preparation_document_days").into());
        }
    }
    Ok(count)
}

fn publication(value: &Value, comparison: &ComparisonReadContext) -> Result<()> {
    let entry: ComparisonUnitIndex = complete(value)?;
    crate::domain::time::validate_timestamp(
        entry.available_at,
        "validation_preparation_publication_time",
    )?;
    if !digest(&entry.content_hash)
        || !digest(&entry.unit.content_hash)
        || entry.available_at < comparison.registered_at
        || entry.available_at > comparison.read_as_of
        || entry.unit.ordinal >= comparison.through_units
    {
        return Err(conflict("validation_preparation_document_publication").into());
    }
    Ok(())
}

fn retrospective_inventory(
    body: &Value,
    request: &ValidationProtocolRequest,
    parent: &ValidationParentPlan,
    physical: usize,
    logical: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    let sources = array(&body["sources"])?;
    let scenarios = array(&body["scenarios"])?;
    if scenarios.len() != request.manifest.scenarios.len() {
        return Err(conflict("validation_preparation_document_scenarios").into());
    }
    let registry = registered_validation_model_rules()?.len();
    let mut unselected = 0;
    for ((original, binding), stored) in request
        .manifest
        .scenarios
        .iter()
        .zip(parent.scenarios())
        .zip(scenarios)
    {
        check()?;
        let index = match binding.binding {
            Binding::Actual { source_index } | Binding::ReusedMain { source_index } => {
                Some(source_index)
            }
            Binding::NoAlternativeSelected => {
                unselected += 1;
                None
            }
        };
        let main_id = match &original.evaluation {
            ValidationScenarioKind::Main { .. } => &original.scenario_id,
            ValidationScenarioKind::Threshold {
                main_scenario_id, ..
            }
            | ValidationScenarioKind::TrainingWindow {
                main_scenario_id, ..
            }
            | ValidationScenarioKind::ModelVersion {
                main_scenario_id, ..
            } => main_scenario_id,
        };
        let main = sources
            .iter()
            .position(|s| s["scenario_id"] == *main_id)
            .ok_or_else(|| conflict("validation_preparation_document_main"))?;
        let different = index
            .is_some_and(|i| sources[i]["registered_rules"] != sources[main]["registered_rules"]);
        let (assessment, reasons) =
            assessment(&original.evaluation, false, false, different, registry);
        if *stored
            != serde_json::json!({"scenario_id":original.scenario_id,"fold_id":original.fold_id,"source_index":index,"main_source_index":main,"assessment":assessment,"reasons":reasons})
        {
            return Err(conflict("validation_preparation_document_diagnostics").into());
        }
    }
    let expected = serde_json::json!({"actual_sources":sources.len(),"declared_scenarios":scenarios.len(),"unselected_scenarios":unselected,
        "physical":{"published_samples":physical,"failed_scopes":0,"total_samples":physical},
        "logical":{"published_samples":logical,"failed_scopes":0,"total_samples":logical}});
    if body["coverage"] != expected {
        return Err(conflict("validation_preparation_document_coverage").into());
    }
    // Keys are deliberately lexical for streaming canonical hashing without copying source trees.
    #[derive(Serialize)]
    struct Published<'a> {
        kind: &'static str,
        source: &'a Value,
    }
    #[derive(Serialize)]
    struct Inventory<'a> {
        content_hash: &'static str,
        coverage: &'a Value,
        manifest_hash: String,
        parent: &'a Value,
        sources: Vec<Published<'a>>,
        version: &'static str,
    }
    let input = Inventory {
        content_hash: "",
        coverage: &body["coverage"],
        manifest_hash: content_hash(&request.manifest)?,
        parent: &body["parent"],
        sources: sources
            .iter()
            .map(|s| Published {
                kind: "published",
                source: &s["planning"],
            })
            .collect(),
        version: "m4-validation-planning-inventory-v1",
    };
    if hash(&(input.version, &input), check)? != body["planning_inventory_hash"] {
        return Err(conflict("validation_preparation_document_inventory_root").into());
    }
    Ok(())
}
