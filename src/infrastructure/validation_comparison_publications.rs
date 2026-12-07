//! Verify all non-model bodies inside the original comparison history snapshot.
use super::validation_history_snapshot::HistorySnapshot;
use crate::{
    application::{
        comparison_body_queries::read_comparison_summary_from_origin,
        comparison_model_restoration::restore_comparison_models,
        comparison_prediction_preparation::prepare_comparison_prediction,
        comparison_prediction_publication::ComparisonPredictionReadRepository,
        comparison_queries::ComparisonReadOrigin,
        comparison_samples::size,
        comparison_statistics_restoration::{
            restore_comparison_statistics, restore_comparison_training,
        },
        comparison_work_plan::ComparisonWorkKind,
        error::Result,
        validation_comparison_publications::{self as project, ValidationComparisonPublications},
        validation_registered_sources::RegistrationSourceCheck,
        validation_research_input_history::space,
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};

pub(super) async fn read(
    snapshot: &HistorySnapshot<'_>,
    origin: &ComparisonReadOrigin,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationComparisonPublications> {
    check()?;
    let mut result = ValidationComparisonPublications::empty();
    let view = origin.view();
    let reg = origin.registration();
    let meter = &snapshot.meter;
    if view.units.is_empty() {
        return Ok(result);
    }
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    result.training = Some(Box::new(
        Box::pin(restore_comparison_training(
            snapshot,
            reg,
            meter.reserved(),
            check,
        ))
        .await?,
    ));
    for index in &view.units {
        if matches!(index.unit.work, ComparisonWorkKind::Statistics { .. }) {
            check()?;
            let bytes = size(&result, maximum)?;
            let _held = meter.retain(space(&[bytes, bytes, bytes])?)?;
            let training = result
                .training
                .as_ref()
                .ok_or_else(|| conflict("validation_history_training"))?;
            let value = Box::pin(restore_comparison_statistics(
                snapshot,
                reg,
                training,
                index.unit.ordinal,
                meter.reserved(),
                check,
            ))
            .await?;
            meter.preflight(size(&value, maximum)?, 3)?;
            let projected = project::statistics(origin, index, &value)?;
            meter.charge(0, 1)?;
            check()?;
            result.statistics.push(projected);
        }
    }
    if view
        .units
        .iter()
        .any(|i| matches!(i.unit.work, ComparisonWorkKind::Prediction { .. }))
    {
        let bytes = size(&result, maximum)?;
        let models = {
            let _held = meter.retain(space(&[bytes, bytes, bytes])?)?;
            Box::pin(restore_comparison_models(
                snapshot,
                reg,
                meter.reserved(),
                check,
            ))
            .await?
        };
        let _models = meter.retain(size(&models, maximum)?)?;
        if models.training().publication() != result.training.as_ref().unwrap().publication() {
            return Err(conflict("validation_history_training").into());
        }
        for index in &view.units {
            if matches!(index.unit.work, ComparisonWorkKind::Prediction { .. }) {
                check()?;
                let bytes = size(&result, maximum)?;
                let _held = meter.retain(space(&[bytes, bytes, bytes])?)?;
                let value = Box::pin(prepare_comparison_prediction(
                    snapshot,
                    reg,
                    &models,
                    index.unit.ordinal,
                    meter.reserved(),
                    check,
                ))
                .await?;
                let receipt = snapshot
                    .comparison_prediction_publication(reg, &models, &value, meter.reserved())
                    .await?;
                meter.preflight(size(&value, maximum)?, 3)?;
                let projected = project::prediction(origin, index, &value, receipt)?;
                meter.charge(0, value.samples().len())?;
                check()?;
                result.predictions.push(projected);
            }
        }
    }
    if view
        .units
        .iter()
        .any(|i| matches!(i.unit.work, ComparisonWorkKind::Summary))
    {
        let bytes = size(&result, maximum)?;
        let _held = meter.retain(space(&[bytes, bytes, bytes])?)?;
        let value = Box::pin(read_comparison_summary_from_origin(
            snapshot,
            origin,
            meter.reserved(),
            check,
        ))
        .await?;
        meter.preflight(value.summary.retained_bytes(maximum)?, 3)?;
        result.summary = Some(Box::new(project::summary(origin, &value)?));
        meter.charge(0, 1)?;
    }
    check()?;
    let bytes = size(&result, maximum)?;
    space(&[meter.reserved(), bytes, bytes, bytes])?;
    Ok(result)
}
