//! Verify actual member report references without inventing an M3 history day.
use super::{research_market, state_sources::SourceBudget};
use crate::{
    application::{
        error::Result,
        history_inputs::conflict,
        research_member_market::{ResearchMemberMarketInputs, ResearchMemberMarketReport},
        research_members::{ResearchMemberInventory, ResearchMemberRun},
    },
    domain::{
        daily_report::ReportReadContext, member_window::residual_contract, policy::content_hash,
        research_rules::ResearchRules,
    },
};
use chrono::NaiveDate;
use sqlx::{Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

struct Selection {
    hash: String,
    context: ReportReadContext,
    date: NaiveDate,
    numeric: String,
    codes: BTreeSet<String>,
}

async fn read_report(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    selected: Selection,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<ResearchMemberMarketReport> {
    let mut budget = SourceBudget::with_remaining(*remaining);
    let (report, request) = research_market::report_header(tx, id, &mut budget).await?;
    if report.id != id
        || report.content_hash != selected.hash
        || report.as_of != selected.context.as_of
        || report.mode != selected.context.mode
        || report.input_manifest_id != selected.context.input_manifest_id
        || report.session_date != selected.date
        || request.numeric_environment != selected.numeric
    {
        return Err(conflict("research_member_market_context").into());
    }
    *remaining = budget.remaining();
    super::research_market_report::report_material(
        tx,
        report,
        request,
        selected.codes,
        remaining,
        retained,
    )
    .await
}

pub(super) async fn member_market_inputs(
    tx: &mut Transaction<'_, Postgres>,
    inventory: ResearchMemberInventory,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchMemberMarketInputs> {
    if inventory.content_hash != inventory.fingerprint(rules)? {
        return Err(conflict("research_member_market_inventory").into());
    }
    let mut retained = rules.maximum_frozen_bytes;
    research_market::retain(&inventory, &mut retained)?;
    let reports = member_market_reports(tx, &inventory.runs, remaining, &mut retained).await?;
    let mut result = ResearchMemberMarketInputs {
        inventory,
        reports,
        content_hash: String::new(),
    };
    result.content_hash = result.fingerprint(rules)?;
    Ok(result)
}

/// Same material reader for combined proof, sharing retained and transfer budgets.
pub(super) async fn member_market_reports(
    tx: &mut Transaction<'_, Postgres>,
    runs: &[ResearchMemberRun],
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<Vec<ResearchMemberMarketReport>> {
    let mut wanted: BTreeMap<Uuid, Selection> = BTreeMap::new();
    for item in runs {
        let run = &item.run;
        for (id, hash, context, date) in [
            (
                run.freeze_report_id,
                &run.frozen_context.freeze_report_hash,
                &run.frozen_context.freeze_context,
                run.frozen_context.window.freeze_date,
            ),
            (
                run.evaluation_report_id,
                &run.frozen_context.evaluation_report_hash,
                &run.context,
                run.frozen_context.window.evaluation_date,
            ),
        ] {
            let selected = wanted.entry(id).or_insert_with(|| Selection {
                hash: hash.clone(),
                context: context.clone(),
                date,
                numeric: item.request.numeric_environment.clone(),
                codes: BTreeSet::new(),
            });
            if selected.hash != *hash
                || content_hash(&selected.context)? != content_hash(context)?
                || selected.date != date
                || selected.numeric != item.request.numeric_environment
            {
                return Err(conflict("research_member_market_selection").into());
            }
            selected
                .codes
                .extend(item.rows.frozen.iter().map(|p| p.security_id.clone()));
        }
    }
    let mut reports = BTreeMap::new();
    for (id, selected) in wanted {
        let report = read_report(tx, id, selected, remaining, retained).await?;
        reports.insert(id, report);
        tokio::task::yield_now().await;
    }
    for item in runs {
        let freeze = &reports[&item.run.freeze_report_id];
        let evaluation = &reports[&item.run.evaluation_report_id];
        let window = &item.run.frozen_context.window;
        if freeze.market_request.return_policy != evaluation.market_request.return_policy
            || residual_contract(&freeze.market_request.rules)?
                != residual_contract(&evaluation.market_request.rules)?
            || window.residual_contract_hash != residual_contract(&evaluation.market_request.rules)?
            || window.return_policy_hash != content_hash(&evaluation.market_request.return_policy)?
            || window.calendar_hash != content_hash(&evaluation.market_request.calendar)?
        {
            return Err(conflict("research_member_market_coordinates").into());
        }
        // Hash None means the original frozen pool saw no row. Verify against the full
        // root-bound inventory, so filtering out a present row cannot manufacture absence.
        let freeze_hashes: BTreeMap<_, _> =
            freeze.feature_hashes.iter().map(|(s, h)| (s, h)).collect();
        let evaluation_hashes: BTreeMap<_, _> = evaluation
            .feature_hashes
            .iter()
            .map(|(s, h)| (s, h))
            .collect();
        for row in &item.rows.frozen {
            if freeze_hashes.get(&row.security_id).copied() != row.freeze_feature_hash.as_ref()
                || evaluation_hashes.get(&row.security_id).copied()
                    != row.evaluation_feature_hash.as_ref()
            {
                return Err(conflict("research_member_market_feature").into());
            }
        }
    }
    Ok(reports.into_values().collect())
}
