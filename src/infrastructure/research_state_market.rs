//! All original state market windows, sharing the inventory's transfer and retention bounds.
use super::{
    research_market::{report_header, retain},
    research_market_report::report_material,
    state_sources::SourceBudget,
};
use crate::{
    application::{
        error::Result,
        research_market_report::ResearchMarketReport,
        research_state_market::{ResearchStateMarketInputs, verify_market_projection},
        research_states::ResearchStateInventory,
    },
    domain::{
        policy::content_hash, research_rules::ResearchRules, state_inputs::conflict, time::Mode,
    },
};
use chrono::{DateTime, NaiveDate, Utc};
use sqlx::{Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

struct Selection {
    hash: String,
    as_of: DateTime<Utc>,
    date: NaiveDate,
    mode: Mode,
    codes: BTreeSet<String>,
}

pub(super) async fn market_inputs(
    tx: &mut Transaction<'_, Postgres>,
    inventory: ResearchStateInventory,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchStateMarketInputs> {
    if inventory.content_hash != inventory.fingerprint(rules)? {
        return Err(conflict("research_state_market_inventory").into());
    }
    let mut retained = rules.maximum_frozen_bytes;
    retain(&inventory, &mut retained)?;
    let reports = market_reports(tx, &inventory, remaining, &mut retained).await?;
    let mut result = ResearchStateMarketInputs {
        inventory,
        reports,
        content_hash: "0".repeat(64),
    };
    result.content_hash = result.fingerprint(rules)?;
    Ok(result)
}

pub(super) async fn market_reports(
    tx: &mut Transaction<'_, Postgres>,
    inventory: &ResearchStateInventory,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<Vec<ResearchMarketReport>> {
    let mut wanted = BTreeMap::<Uuid, Selection>::new();
    for run in &inventory.runs {
        for day in &run.input.input.days {
            let selected = wanted.entry(day.report_id).or_insert_with(|| Selection {
                hash: day.report_hash.clone(),
                as_of: day.as_of,
                date: day.session_date,
                mode: run.input.input.mode,
                codes: BTreeSet::new(),
            });
            if selected.hash != day.report_hash
                || selected.as_of != day.as_of
                || selected.date != day.session_date
                || selected.mode != run.input.input.mode
            {
                return Err(conflict("research_state_market_selection").into());
            }
            selected
                .codes
                .extend(run.input.input.pool.iter().map(|m| m.security_id.clone()));
        }
    }
    let mut reports = BTreeMap::new();
    for (id, selected) in wanted {
        let mut budget = SourceBudget::with_remaining(*remaining);
        let (report, request) = report_header(tx, id, &mut budget).await?;
        if report.content_hash != selected.hash
            || report.as_of != selected.as_of
            || report.mode != selected.mode
            || report.session_date != selected.date
        {
            return Err(conflict("research_state_market_context").into());
        }
        *remaining = budget.remaining();
        let material =
            report_material(tx, report, request, selected.codes, remaining, retained).await?;
        // The generic reader proves every feature, including securities outside the state pool.
        for feature in &material.features {
            let entry = material
                .feature_hashes
                .binary_search_by(|(code, _)| code.cmp(&feature.security_id))
                .map_err(|_| conflict("research_state_market_feature"))?;
            if material.feature_hashes[entry].1 != content_hash(feature)? {
                return Err(conflict("research_state_market_feature").into());
            }
        }
        reports.insert(id, material);
        tokio::task::yield_now().await;
    }
    for run in &inventory.runs {
        verify_market_projection(run, &reports)?;
        tokio::task::yield_now().await;
    }
    Ok(reports.into_values().collect())
}
