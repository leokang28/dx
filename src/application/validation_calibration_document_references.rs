use super::*;
use crate::{
    application::{
        comparison_queries::ComparisonReadContext, research_samples::ResearchSampleCounts,
        validation_input_preparation::SCAN_VERSION,
    },
    domain::{time::validate_timestamp, validation_scope::validate_id},
};
use chrono::{DateTime, Utc};
use uuid::Uuid;

fn timestamp(value: &Value) -> Result<DateTime<Utc>> {
    let result: DateTime<Utc> = complete(value)?;
    validate_timestamp(result, "validation_calibration_document_time")?;
    Ok(result)
}
pub(super) fn verify(v: &Value, check: RegistrationSourceCheck<'_>) -> Result<()> {
    let id: Uuid = complete(&v["protocol_id"])?;
    let rules = ValidationRules::baseline();
    if id.is_nil()
        || number(&v["source_index"])? >= rules.maximum_work_units
        || number(&v["unit_ordinal"])? >= rules.maximum_work_units
    {
        return Err(conflict("validation_calibration_document_unit").into());
    }
    for field in ["statistics_hash", "plan_hash", "unit_hash"] {
        require_hash(&v[field])?;
    }
    let input = &v["input"];
    keys(
        input,
        &[
            "identity",
            "comparison",
            "source_recorded_at",
            "pages",
            "scan_hash",
            "scan_generation",
            "scan_recorded_at",
        ],
    )?;
    let identity = &input["identity"];
    keys(
        identity,
        &[
            "protocol_id",
            "protocol_hash",
            "parent_plan_hash",
            "source_index",
            "scenario_id",
            "source_hash",
            "dependency_hash",
        ],
    )?;
    for field in [
        "protocol_hash",
        "parent_plan_hash",
        "source_hash",
        "dependency_hash",
    ] {
        require_hash(&identity[field])?;
    }
    validate_id(
        string(&identity["scenario_id"])?,
        "validation_calibration_document_scenario",
    )?;
    if identity["protocol_id"] != v["protocol_id"] || identity["source_index"] != v["source_index"]
    {
        return Err(conflict("validation_calibration_document_identity").into());
    }
    let comparison: ComparisonReadContext = complete(&input["comparison"])?;
    comparison.validate()?;
    let scan = &v["calibration"]["scan"];
    keys(
        scan,
        &[
            "source_hash",
            "pages",
            "original_counts",
            "model_rows",
            "components",
            "page_chain_hash",
        ],
    )?;
    require_hash(&scan["source_hash"])?;
    require_hash(&scan["page_chain_hash"])?;
    let counts: ResearchSampleCounts = complete(&scan["original_counts"])?;
    if counts.registered > rules.maximum_samples
        || counts.population.checked_add(counts.outside_population) != Some(counts.registered)
        || counts.outside_partitions > counts.registered
    {
        return Err(conflict("validation_calibration_document_original_counts").into());
    }
    let mut stage_total = 0usize;
    if counts.stages.len() != 4 {
        return Err(conflict("validation_calibration_document_original_stages").into());
    }
    for (stage, purpose) in [
        (
            crate::domain::research_partitions::ResearchStage::Train,
            "train_diagnostic",
        ),
        (
            crate::domain::research_partitions::ResearchStage::Tune,
            "tune_diagnostic",
        ),
        (
            crate::domain::research_partitions::ResearchStage::Calibration,
            "calibration_fit",
        ),
        (
            crate::domain::research_partitions::ResearchStage::Test,
            "test_evaluation",
        ),
    ] {
        check()?;
        let c = counts
            .stages
            .get(&stage)
            .ok_or_else(|| conflict("validation_calibration_document_original_stages"))?;
        if c.registered > counts.registered
            || c.population > c.registered
            || c.partition_eligible > c.registered
            || c.known_labels.checked_add(c.unknown_labels) != Some(c.registered)
            || c.registered != number(&v["calibration"]["purposes"][purpose]["registered"])?
        {
            return Err(conflict("validation_calibration_document_stage_counts").into());
        }
        stage_total = stage_total
            .checked_add(c.registered)
            .filter(|n| *n <= counts.registered)
            .ok_or_else(|| conflict("validation_calibration_document_stage_total"))?;
    }
    if stage_total.checked_add(counts.outside_partitions) != Some(counts.registered)
        || counts.outside_partitions
            != number(&v["calibration"]["purposes"]["outside_registered_intervals"]["registered"])?
    {
        return Err(conflict("validation_calibration_document_stage_total").into());
    }
    let pages = number(&scan["pages"])?;
    if identity["source_hash"] != scan["source_hash"]
        || pages != counts.registered.div_ceil(rules.batch_size)
        || number(&scan["model_rows"])? != counts.registered * 7
        || number(&scan["components"])? != counts.registered * 8
    {
        return Err(conflict("validation_calibration_document_complete_scan").into());
    }
    let source_at = timestamp(&input["source_recorded_at"])?;
    let scan_at = timestamp(&input["scan_recorded_at"])?;
    let generation = number(&input["scan_generation"])?;
    if generation == 0 || i64::try_from(generation).is_err() || source_at > scan_at {
        return Err(conflict("validation_calibration_document_scan_clock").into());
    }
    let original_pages = array(&input["pages"])?;
    if original_pages.len() != pages {
        return Err(conflict("validation_calibration_document_page_count").into());
    }
    let mut previous_unit = None;
    for (i, page) in original_pages.iter().enumerate() {
        check()?;
        keys(
            page,
            &[
                "page_ordinal",
                "unit_ordinal",
                "unit_hash",
                "content_hash",
                "generation",
                "recorded_at",
            ],
        )?;
        let unit = number(&page["unit_ordinal"])?;
        let at = timestamp(&page["recorded_at"])?;
        let page_generation = number(&page["generation"])?;
        if number(&page["page_ordinal"])? != i
            || unit >= number(&v["unit_ordinal"])?
            || previous_unit.is_some_and(|n| n >= unit)
            || page_generation == 0
            || page_generation > generation
            || at < source_at
            || at > scan_at
        {
            return Err(conflict("validation_calibration_document_page_order").into());
        }
        require_hash(&page["unit_hash"])?;
        require_hash(&page["content_hash"])?;
        previous_unit = Some(unit);
    }
    if require_hash(&input["scan_hash"])? != hash(&(SCAN_VERSION, identity, scan), check)? {
        return Err(conflict("validation_calibration_document_scan_root").into());
    }
    check()?;
    Ok(())
}
