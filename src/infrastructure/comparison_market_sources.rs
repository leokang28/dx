//! Complete current-day physical rosters and streamed original M1 feature bodies.
use super::{
    facts::PgStore, research_batch_reads, research_input_pages, research_market, research_queries,
    research_receipts, state_sources::SourceBudget,
};
use crate::{
    application::{
        comparison_market_sources::{
            ComparisonMarketReport, ComparisonMarketRepository, ComparisonMarketRosterEntry,
            ComparisonMarketSourceDay, market_window,
        },
        comparison_price_sources::{ComparisonPriceDay, selection},
        comparison_request::ComparisonRequest,
        error::{AppError, Result},
        history_inputs::HistoryDaySource,
        research_market_report::ResearchMarketReport,
    },
    domain::{
        comparison_market_features::ComparisonMarketObservation,
        direct_inputs::{InputKey, InputScope},
        error::DomainError,
        market_features::SecurityFeature,
        market_rules::ReturnPolicy,
        market_series::MarketReference,
        policy::content_hash,
        state_inputs::conflict,
    },
};
use serde::Serialize;
use sqlx::{Postgres, Transaction};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

#[derive(Serialize)]
struct RosterMember {
    reference: MarketReference,
    rejection: Option<DomainError>,
}

fn project(
    feature: SecurityFeature,
    roster: &mut BTreeMap<String, RosterMember>,
    remaining: &mut usize,
) -> Result<Option<ComparisonMarketRosterEntry>> {
    let Some(member) = roster.remove(&feature.security_id) else {
        if feature.source_status != "missing_current"
            || feature.source_error.is_some()
            || feature.price_context.current.is_some()
            || feature.price_return.status != "missing_current"
            || feature.price_return.adjusted_change.is_some()
        {
            return Err(conflict("comparison_market_absent_row").into());
        }
        return Ok(None);
    };
    let expected_status = if member.rejection.is_some() {
        "rejected_current"
    } else {
        "accepted"
    };
    if feature.source_status != expected_status
        || content_hash(&feature.source_error)? != content_hash(&member.rejection)?
        || (member.rejection.is_some()
            && (feature.price_context.current.is_some()
                || feature.price_return.status != "missing_current"
                || feature.price_return.adjusted_change.is_some()))
        || (member.rejection.is_none()
            && feature.price_context.current.as_ref().is_none_or(|p| {
                p.reference.input_unit_id != member.reference.input_unit_id
                    || p.reference.member_ordinal != member.reference.member_ordinal
                    || p.reference.source_content_hash != member.reference.source_content_hash
            }))
    {
        return Err(conflict("comparison_market_roster_projection").into());
    }
    let entry = ComparisonMarketRosterEntry {
        observation: ComparisonMarketObservation {
            security_id: feature.security_id,
            return_status: feature.price_return.status,
            adjusted_change: feature.price_return.adjusted_change,
        },
        reference: member.reference,
        rejection: member.rejection,
    };
    research_market::retain(&entry, remaining)?;
    Ok(Some(entry))
}

async fn report_material(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<ComparisonMarketReport> {
    Ok(report_with_prices(tx, source, None, remaining, retained)
        .await?
        .0)
}

pub(super) async fn report_with_prices(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    price_codes: Option<&BTreeSet<String>>,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<(ComparisonMarketReport, Option<ResearchMarketReport>)> {
    let mut budget = SourceBudget::with_remaining(*remaining);
    let (report, request) = research_market::report(tx, source, &mut budget).await?;
    *remaining = budget.remaining();
    let receipts = research_receipts::receipts(
        tx,
        report.input_manifest_id,
        &report.summary.input_content_hash,
        remaining,
    )
    .await?;
    if receipts.plan.as_of != report.as_of
        || receipts.plan.mode != report.mode
        || request.return_policy != ReturnPolicy::source_verified()?
    {
        return Err(conflict("comparison_market_receipts").into());
    }
    let mut roster = BTreeMap::new();
    let mut temporary = *retained;
    for (unit, metadata) in &receipts.units {
        let InputScope::Market(scope) = &metadata.scope else {
            continue;
        };
        if report.session_date < scope.from || report.session_date >= scope.to {
            continue;
        }
        research_input_pages::visit_unit(
            tx,
            *unit,
            metadata,
            remaining,
            "comparison_market_input_page",
            |ordinal, member| {
                let InputKey::Market(key) = member.key else {
                    return Err(conflict("comparison_market_input_key").into());
                };
                if key.time.date() != report.session_date {
                    return Ok(());
                }
                if roster.len() >= 10000 {
                    return Err(crate::application::history_inputs::capacity(
                        "comparison_market_roster",
                    )
                    .into());
                }
                let value = RosterMember {
                    reference: MarketReference {
                        input_unit_id: *unit,
                        member_ordinal: ordinal,
                        source_content_hash: member.source_content_hash,
                    },
                    rejection: member.rejection,
                };
                research_market::retain(&(&key.code, &value), &mut temporary)?;
                if roster.insert(key.code, value).is_some() {
                    return Err(conflict("comparison_market_duplicate_key").into());
                }
                Ok(())
            },
        )
        .await?;
    }
    budget = SourceBudget::with_remaining(*remaining);
    let mut rows = Vec::with_capacity(roster.len());
    let mut price_features = Vec::new();
    let material = research_market::market_material_with_features(
        tx,
        &report,
        &request,
        &receipts,
        &mut budget,
        |feature| {
            if price_codes.is_some_and(|codes| codes.contains(&feature.security_id)) {
                research_market::retain(&feature, &mut temporary)?;
                price_features.push(feature.clone());
            }
            if let Some(row) = project(feature, &mut roster, &mut temporary)? {
                rows.push(row);
            }
            Ok(())
        },
    )
    .await?;
    *remaining = budget.remaining();
    research_market::retain(&material.output, &mut temporary)?;
    let coverage = material
        .output
        .feature_summary
        .coverage
        .iter()
        .find(|d| d.date == report.session_date)
        .ok_or_else(|| conflict("comparison_market_coverage"))?
        .clone();
    if !roster.is_empty()
        || coverage.observed_rows != rows.len()
        || coverage.valid_returns
            != rows
                .iter()
                .filter(|r| r.observation.adjusted_change.is_some())
                .count()
        || coverage.valid_returns != material.adjusted_returns
    {
        return Err(conflict("comparison_market_coverage").into());
    }
    let previous_session = request
        .calendar
        .trading_days()?
        .into_iter()
        .rfind(|d| *d < report.session_date)
        .ok_or_else(|| conflict("comparison_market_previous_session"))?;
    let received = material.received;
    let complete_market_scope = material.complete_market_scope;
    let (price, report, market_material_hash, feature_hashes) = if let Some(codes) = price_codes {
        // Market rows and selected price bodies already share `temporary`. Reserve
        // the duplicated root/header before copying it into the second projection.
        research_market::retain(
            &(
                &report,
                &material.output.material_hash,
                &material.feature_hashes,
            ),
            &mut temporary,
        )?;
        let shared = (
            report.clone(),
            material.output.material_hash.clone(),
            material.feature_hashes.clone(),
        );
        let price = super::research_market_report::finish_report(
            report,
            request,
            codes.clone(),
            material,
            price_features,
            &mut temporary,
        )?;
        (Some(price), shared.0, shared.1, shared.2)
    } else {
        (
            None,
            report,
            material.output.material_hash,
            material.feature_hashes,
        )
    };
    let result = ComparisonMarketReport {
        report,
        market_material_hash,
        latest_received_at: received,
        previous_session,
        complete_market_scope,
        feature_hashes,
        coverage,
        roster: rows,
    };
    if let Some(price) = &price {
        research_market::retain(&(&result, price), retained)?;
    } else {
        research_market::retain(&result, retained)?;
    }
    Ok((result, price))
}

/// Same original window, one complete body scan for dates used by both families.
/// The price-only oldest day remains outside the market window.
pub(super) async fn read_price_market_material(
    tx: &mut Transaction<'_, Postgres>,
    plan: &crate::application::comparison_price_sources::PriceSelection,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<(Vec<ResearchMarketReport>, Vec<ComparisonMarketReport>)> {
    let selected: BTreeSet<_> = market_window(plan)?.iter().map(|s| s.report_id).collect();
    let maximum = *retained;
    let mut prices = Vec::new();
    let mut markets = Vec::new();
    for source in &plan.window {
        let mut available = maximum;
        research_market::retain(&(&prices, &markets), &mut available)?;
        if selected.contains(&source.report_id) {
            let (market, price) =
                report_with_prices(tx, source, Some(&plan.codes), remaining, &mut available)
                    .await?;
            prices.push(price.ok_or_else(|| conflict("comparison_shared_price_projection"))?);
            markets.push(market);
        } else {
            let mut budget = SourceBudget::with_remaining(*remaining);
            let (report, request) = research_market::report(tx, source, &mut budget).await?;
            *remaining = budget.remaining();
            prices.push(
                super::research_market_report::report_material(
                    tx,
                    report,
                    request,
                    plan.codes.clone(),
                    remaining,
                    &mut available,
                )
                .await?,
            );
        }
        // Reconcile complete live projections, including both vector envelopes.
        let mut available = maximum;
        research_market::retain(&(&prices, &markets), &mut available)?;
        tokio::task::yield_now().await;
    }
    *retained = maximum;
    research_market::retain(&(&prices, &markets), retained)?;
    Ok((prices, markets))
}

/// Read the same original bodies inside the caller's snapshot and shared allowances.
pub(super) async fn read_material(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    plan: &crate::application::comparison_price_sources::PriceSelection,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<Vec<ComparisonMarketReport>> {
    let mut reports = Vec::new();
    for source in market_window(plan)? {
        reports.push(report_material(tx, source, remaining, retained).await?);
        tokio::task::yield_now().await;
    }
    Ok(reports)
}

impl ComparisonMarketRepository for PgStore {
    async fn comparison_price_market_day<'a>(
        &'a self,
        request: &'a ComparisonRequest,
        ordinal: usize,
    ) -> Result<(ComparisonPriceDay, ComparisonMarketSourceDay)> {
        request.validate()?;
        tokio::time::timeout(Duration::from_secs(120), async {
            let (view, registration) =
                research_queries::registered_view(self, &request.original.request()?).await?;
            request.validate_original(&view)?;
            let price_plan = selection(&view, &registration, ordinal)?;
            let market_plan = selection(&view, &registration, ordinal)?;
            let mut remaining = request.rules.maximum_source_bytes;
            research_market::retain(&registration, &mut remaining)?;
            research_market::retain(&view, &mut remaining)?;
            drop(registration);
            let mut retained = request.rules.maximum_frozen_bytes;
            research_market::retain(&view, &mut retained)?;
            let after_view = retained;
            research_market::retain(&(&price_plan, &market_plan), &mut retained)?;
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            research_batch_reads::limits(&mut tx).await?;
            // Both projections retain the entire original publication check.
            for expected in &view.batches {
                let batch = research_batch_reads::read_batch(
                    &mut tx,
                    view.context.job_id,
                    expected.plan.ordinal,
                )
                .await?;
                research_market::retain(&batch, &mut remaining)?;
                let mut transient = retained;
                research_market::retain(&batch, &mut transient)?;
                if batch.content_hash != expected.plan.content_hash
                    || batch.preparation_hash != view.context.preparation_hash
                    || batch.source_index_hash != view.context.source_index_hash
                {
                    return Err(conflict("comparison_market_original_batch").into());
                }
            }
            let (prices, markets) =
                read_price_market_material(&mut tx, &price_plan, &mut remaining, &mut retained)
                    .await?;
            let price = ComparisonPriceDay::from_verified(price_plan, prices, retained)?;
            // Reseat the allowance after consuming the price material: the complete
            // price result remains live while the market projection is constructed.
            retained = after_view;
            research_market::retain(&(&price, &market_plan, &markets), &mut retained)?;
            let market = ComparisonMarketSourceDay::from_verified(market_plan, markets, retained)?;
            retained = after_view;
            research_market::retain(&(&price, &market), &mut retained)?;
            tx.commit().await?;
            Ok((price, market))
        })
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }

    async fn comparison_market_day(
        &self,
        request: &ComparisonRequest,
        ordinal: usize,
    ) -> Result<ComparisonMarketSourceDay> {
        request.validate()?;
        tokio::time::timeout(Duration::from_secs(120), async {
            let (view, registration) =
                research_queries::registered_view(self, &request.original.request()?).await?;
            request.validate_original(&view)?;
            let plan = selection(&view, &registration, ordinal)?;
            let mut remaining = request.rules.maximum_source_bytes;
            research_market::retain(&registration, &mut remaining)?;
            research_market::retain(&view, &mut remaining)?;
            drop(registration);
            let mut retained = request.rules.maximum_frozen_bytes;
            research_market::retain(&view, &mut retained)?;
            research_market::retain(&plan, &mut retained)?;
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            research_batch_reads::limits(&mut tx).await?;
            for expected in &view.batches {
                let batch = research_batch_reads::read_batch(
                    &mut tx,
                    view.context.job_id,
                    expected.plan.ordinal,
                )
                .await?;
                research_market::retain(&batch, &mut remaining)?;
                let mut transient = retained;
                research_market::retain(&batch, &mut transient)?;
                if batch.content_hash != expected.plan.content_hash
                    || batch.preparation_hash != view.context.preparation_hash
                    || batch.source_index_hash != view.context.source_index_hash
                {
                    return Err(conflict("comparison_market_original_batch").into());
                }
            }
            let reports = read_material(&mut tx, &plan, &mut remaining, &mut retained).await?;
            tx.commit().await?;
            ComparisonMarketSourceDay::from_verified(plan, reports, retained)
        })
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::market_features::{PriceContext, PriceEvidence};
    use crate::domain::market_series::{ActivityFeature, ReturnPoint};

    fn feature(code: &str) -> (SecurityFeature, RosterMember) {
        let reference = MarketReference {
            input_unit_id: uuid::Uuid::from_u128(1),
            member_ordinal: 0,
            source_content_hash: "a".repeat(64),
        };
        let date = "2026-10-08".parse().unwrap();
        (
            SecurityFeature {
                security_id: code.into(),
                session_date: date,
                source_status: "accepted".into(),
                source_error: None,
                activity: ActivityFeature {
                    status: "synthetic".into(),
                    current_amount: Some("10".into()),
                    historical_count: 0,
                    median_amount: None,
                    ratio: None,
                    anomaly: false,
                    history_hash: "b".repeat(64),
                },
                price_return: ReturnPoint {
                    status: "qualified".into(),
                    adjusted_change: Some("0".into()),
                    raw_close_change: Some("0".into()),
                    previous_reference: None,
                    current_reference: Some(reference.clone()),
                },
                price_context: PriceContext {
                    current: Some(PriceEvidence {
                        date,
                        raw_close: "10".into(),
                        adj_factor: Some("1".into()),
                        reference: reference.clone(),
                    }),
                    previous_trading_day: None,
                },
                residuals: vec![],
                graph_qualified: false,
                candidate: false,
            },
            RosterMember {
                reference,
                rejection: None,
            },
        )
    }

    #[test]
    fn comparison_market_compact_rows_share_one_retained_allowance() {
        let (first, member) = feature("000001.SZ");
        let mut unlimited = 1_000_000;
        let entry = project(
            first.clone(),
            &mut BTreeMap::from([(first.security_id.clone(), member)]),
            &mut unlimited,
        )
        .unwrap()
        .unwrap();
        let bytes = serde_json::to_vec(&entry).unwrap().len();
        let mut shared = bytes * 2 - 1;
        for (index, code) in ["000001.SZ", "000002.SZ"].into_iter().enumerate() {
            let (value, member) = feature(code);
            let result = project(
                value,
                &mut BTreeMap::from([(code.into(), member)]),
                &mut shared,
            );
            if index == 0 {
                assert!(result.is_ok());
            } else {
                assert_eq!(result.unwrap_err().code(), "capacity_exceeded");
            }
        }
        assert_eq!(shared, bytes - 1);
    }

    #[test]
    fn comparison_market_projection_requires_actual_rejection_and_reference() {
        for variant in 0..4 {
            let (mut value, mut member) = feature("000001.SZ");
            match variant {
                0 => member.reference.member_ordinal += 1,
                1 => value.source_error = Some(DomainError::invalid("synthetic", "foreign")),
                2 => member.rejection = Some(DomainError::invalid("synthetic", "rejected")),
                _ => value.source_status = "missing_current".into(),
            }
            assert!(
                project(
                    value,
                    &mut BTreeMap::from([("000001.SZ".into(), member)]),
                    &mut 10000
                )
                .is_err()
            );
        }
        let (mut value, _) = feature("000001.SZ");
        assert!(project(value.clone(), &mut BTreeMap::new(), &mut 10000).is_err());
        value.source_status = "missing_current".into();
        value.price_context.current = None;
        value.price_return.status = "missing_current".into();
        value.price_return.adjusted_change = None;
        assert!(
            project(value, &mut BTreeMap::new(), &mut 10000)
                .unwrap()
                .is_none()
        );
    }
}
