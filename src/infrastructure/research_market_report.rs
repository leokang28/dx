//! Complete root and receipt verification for explicit original report inputs.
use super::{research_market, research_receipts::receipts, state_sources::SourceBudget};
use crate::{
    application::{
        error::Result, history_inputs::conflict, research_market_report::ResearchMarketReport,
    },
    domain::{
        daily_report::{CandidateReport, DailyReportRequest},
        market_features::SecurityFeature,
    },
};
use sqlx::{Postgres, Transaction};
use std::collections::BTreeSet;

pub(super) async fn report_material(
    tx: &mut Transaction<'_, Postgres>,
    report: CandidateReport,
    request: DailyReportRequest,
    codes: BTreeSet<String>,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<ResearchMarketReport> {
    let mut budget = SourceBudget::with_remaining(*remaining);
    research_market::report_root(tx, &report, &mut budget).await?;
    *remaining = budget.remaining();
    let receipt = receipts(
        tx,
        report.input_manifest_id,
        &report.summary.input_content_hash,
        remaining,
    )
    .await?;
    if receipt.plan.as_of != report.as_of || receipt.plan.mode != report.mode {
        return Err(conflict("research_member_market_manifest").into());
    }
    budget = SourceBudget::with_remaining(*remaining);
    let mut selection = research_market::SelectedFeatures {
        codes: &codes,
        rows: Vec::new(),
        remaining: retained,
    };
    let material = research_market::market_material(
        tx,
        &report,
        &request,
        &receipt,
        &mut budget,
        Some(&mut selection),
    )
    .await?;
    *remaining = budget.remaining();
    let features = selection.rows;
    finish_report(report, request, codes, material, features, retained)
}

/// Both consumers have already verified the complete body and charged retained features.
pub(super) fn finish_report(
    report: CandidateReport,
    request: DailyReportRequest,
    codes: BTreeSet<String>,
    material: research_market::MarketMaterial,
    features: Vec<SecurityFeature>,
    retained: &mut usize,
) -> Result<ResearchMarketReport> {
    let found: BTreeSet<_> = features.iter().map(|f| f.security_id.as_str()).collect();
    let missing_securities: Vec<_> = codes
        .iter()
        .filter(|code| !found.contains(code.as_str()))
        .cloned()
        .collect();
    let market_request = request.market_request(report.id);
    let selected_securities: Vec<_> = codes.into_iter().collect();
    // Feature bodies have already spent the same retained allowance before insertion.
    research_market::retain(
        &(
            &report,
            &market_request,
            &material.output.material_hash,
            material.received,
            material.complete_market_scope,
            &material.feature_hashes,
            &selected_securities,
            &missing_securities,
        ),
        retained,
    )?;
    Ok(ResearchMarketReport {
        report,
        market_request,
        market_material_hash: material.output.material_hash,
        latest_received_at: material.received,
        complete_market_scope: material.complete_market_scope,
        feature_hashes: material.feature_hashes,
        selected_securities,
        missing_securities,
        features,
    })
}
