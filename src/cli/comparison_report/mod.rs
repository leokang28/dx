//! Offline integrity of complete public comparison exports; no execution authority.
mod input;
mod integrity;
mod models;
mod output;
mod pages;
mod render;
mod render_models;
mod render_pages;
mod render_summary;
mod render_view;
mod summary;
mod wire;
pub use render::render;

use crate::application::{
    comparison_queries::ComparisonView, comparison_work_plan::ComparisonWorkKind,
};
use anyhow::{Result, ensure};
use integrity::{bytes, workspace};
use serde::Serialize;
use std::{collections::BTreeSet, path::Path};
use wire::*;

#[derive(Debug, Default, Serialize)]
pub struct ComparisonReportScan {
    pub models: usize,
    pub pages: usize,
    pub samples: usize,
    pub model_rows: usize,
    pub components: usize,
    pub excluded_samples: usize,
    pub excluded_model_rows: usize,
    pub registered_samples: usize,
    pub partial: bool,
    pub content_hash: String,
}

pub fn read_view(path: &Path) -> Result<ComparisonView> {
    let envelope: input::Envelope<ComparisonDirectoryPayload> =
        input::Reader::default().read(path, "view", 0)?;
    validate_view(&envelope.payload.view)?;
    Ok(envelope.payload.view)
}

fn validate_view(view: &ComparisonView) -> Result<()> {
    view.validate()?;
    use crate::domain::{
        comparison_models::comparison_model_schema, research_capabilities::ResearchBaseline,
    };
    ensure!(
        view.cohorts
            .model_capabilities
            .keys()
            .copied()
            .collect::<Vec<_>>()
            == ResearchBaseline::ALL
            && view.cohorts.models.keys().copied().collect::<Vec<_>>() == ResearchBaseline::ALL,
        "comparison_report_view_models"
    );
    let schema = comparison_model_schema(&view.original.capabilities, &view.configuration.rules)?;
    ensure!(
        schema.content_hash() == view.cohorts.model_schema_hash,
        "comparison_report_view_schema"
    );
    for baseline in ResearchBaseline::ALL {
        ensure!(
            schema.model(baseline).capability() == &view.cohorts.model_capabilities[&baseline],
            "comparison_report_view_capability"
        );
    }
    Ok(())
}

/// Checks all files belonging to this frozen prefix. This is not a database read
/// and never turns downloaded JSON into a model that can predict or publish.
pub fn verify(directory: &Path) -> Result<ComparisonReportScan> {
    walk(directory, |_| Ok(()))
}

enum ReportItem<'a> {
    View(&'a ComparisonView),
    Model(&'a ComparisonView, &'a ComparisonModelPayload),
    Summary(&'a ComparisonSummaryPayload),
    Page(
        &'a ComparisonPredictionPayload,
        &'a ComparisonExclusionPayload,
    ),
}

/// The renderer borrows only the checked current item. Output remains provisional
/// until the entire prefix, including the final summary chain, has passed.
fn walk(
    directory: &Path,
    mut consume: impl FnMut(ReportItem<'_>) -> Result<()>,
) -> Result<ComparisonReportScan> {
    let mut reader = input::Reader::default();
    let envelope: input::Envelope<ComparisonDirectoryPayload> =
        reader.read(&directory.join("view.json"), "view", 0)?;
    let view = &envelope.payload.view;
    validate_view(view)?;
    let held = bytes(&envelope)? + 2048;
    consume(ReportItem::View(view))?;
    let names: Vec<_> = view
        .units
        .iter()
        .filter_map(|u| match u.unit.work {
            ComparisonWorkKind::Model { baseline, .. } => Some(format!("{baseline:?}.json")),
            _ => None,
        })
        .collect();
    directory_entries(&directory.join("models"), &names)?;
    let mut models = models::Models::default();
    for name in &names {
        let reserved = held + bytes(&models)?;
        let payload: input::Envelope<ComparisonModelPayload> =
            reader.read(&directory.join("models").join(name), "model", reserved)?;
        workspace(reserved, bytes(&payload)?)?;
        models.accept(view, &payload.payload)?;
        consume(ReportItem::Model(view, &payload.payload))?;
    }
    let mut summary = if view.partial {
        ensure!(
            !directory.join("summary.json").try_exists()?,
            "comparison_report_unpublished_summary"
        );
        None
    } else {
        let reserved = held + bytes(&models)?;
        let payload: input::Envelope<ComparisonSummaryPayload> =
            reader.read(&directory.join("summary.json"), "summary", reserved)?;
        workspace(reserved, bytes(&payload)?)?;
        let checked = summary::SummaryCheck::new(view, &models, &payload.payload)?;
        consume(ReportItem::Summary(&payload.payload))?;
        Some(checked)
    };
    let pages = pages::visible_pages(view);
    directory_entries(
        &directory.join("pages"),
        &(0..pages).map(|n| format!("{n:03}")).collect::<Vec<_>>(),
    )?;
    let mut result = ComparisonReportScan {
        models: names.len(),
        registered_samples: view.original.counts.registered,
        partial: view.partial,
        ..Default::default()
    };
    let mut points = Vec::new();
    let mut model_set_hash = summary.as_ref().map(|s| s.model_set_hash.clone());
    let mut last_id: Option<String> = None;
    for ordinal in 0..pages {
        let directory = directory.join(format!("pages/{ordinal:03}"));
        directory_entries(
            &directory,
            &["prediction.json".into(), "exclusions.json".into()],
        )?;
        let reserved = held + bytes(&(&models, &summary, &points, &model_set_hash, &last_id))?;
        let prediction: input::Envelope<ComparisonPredictionPayload> =
            reader.read(&directory.join("prediction.json"), "prediction", reserved)?;
        let exclusions: input::Envelope<ComparisonExclusionPayload> = reader.read(
            &directory.join("exclusions.json"),
            "exclusions",
            reserved + bytes(&prediction)?,
        )?;
        workspace(reserved, bytes(&(&prediction, &exclusions))?)?;
        pages::validate(
            view,
            &models,
            ordinal,
            &prediction.payload,
            &exclusions.payload,
            last_id.as_deref(),
        )?;
        let body = &prediction.payload.prediction;
        ensure!(
            model_set_hash
                .as_ref()
                .is_none_or(|h| h == &body.model_set_hash),
            "comparison_report_model_set_changed"
        );
        model_set_hash = Some(body.model_set_hash.clone());
        workspace(
            reserved + body.samples.len() * 256,
            bytes(&(&prediction, &exclusions))?,
        )?;
        for sample in &body.samples {
            let first = &sample.triggers[0];
            if let Some(check) = &mut summary {
                check.accept(sample)?;
                points.push(summary::SamplePoint {
                    sample_id: first.original_isolation.interval.sample_id.clone(),
                    trigger_at: first.context.trigger_at,
                });
            }
            last_id = Some(first.original_isolation.interval.sample_id.clone());
            result.samples += 1;
            result.model_rows += sample.triggers.len();
            result.components += sample
                .triggers
                .iter()
                .map(|r| r.components.len())
                .sum::<usize>();
        }
        result.pages += 1;
        result.excluded_samples += exclusions.payload.samples.len();
        result.excluded_model_rows += exclusions
            .payload
            .samples
            .iter()
            .map(|r| r.triggers.len())
            .sum::<usize>();
        // Retained compact points and the current page still share the allowance.
        workspace(
            held + bytes(&(&models, &summary, &points, &model_set_hash, &last_id))?,
            bytes(&(&prediction, &exclusions))?,
        )?;
        consume(ReportItem::Page(&prediction.payload, &exclusions.payload))?;
    }
    ensure!(
        result.samples == view.published_prediction_samples
            && result.model_rows == result.samples * 7
            && result.components == result.samples * 8,
        "comparison_report_incomplete_population"
    );
    if let Some(summary) = summary {
        summary.finish(&points)?;
    }
    result.content_hash = reader.content_hash().to_owned();
    Ok(result)
}

fn directory_entries(path: &Path, names: &[String]) -> Result<()> {
    if names.is_empty() && !path.try_exists()? {
        return Ok(());
    }
    let expected: BTreeSet<_> = names.iter().map(String::as_str).collect();
    let mut seen = BTreeSet::new();
    for entry in std::fs::read_dir(path)? {
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("comparison_report_file_name"))?;
        ensure!(
            expected.contains(name.as_str()) && seen.insert(name),
            "comparison_report_unexpected_file"
        );
    }
    ensure!(
        seen.len() == expected.len(),
        "comparison_report_missing_file"
    );
    Ok(())
}

#[cfg(test)]
mod wire_tests;
