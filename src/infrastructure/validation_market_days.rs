//! Complete original day windows, reused only inside one read invocation and its RR snapshot.
use super::{
    comparison_market_sources::report_with_prices, research_market, research_market_report,
    state_sources::SourceBudget, validation_history_snapshot::HistorySnapshot,
};
use crate::{
    application::{
        comparison_market_sources::{
            ComparisonMarketReport, ComparisonMarketSourceDay, market_window,
        },
        comparison_price_sources::{ComparisonPriceDay, selection},
        comparison_samples::size,
        comparison_summary_preparation::budget,
        error::{AppError, Result},
        history_inputs::HistoryDaySource,
        research_market_report::ResearchMarketReport,
        validation_input_reads::{ValidationMarketDayVisitor, VerifiedValidationInputs},
        validation_registered_sources::RegistrationSourceCheck,
    },
    domain::{policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules},
};
use serde::Serialize;
use std::{
    collections::BTreeSet,
    time::{Duration, Instant},
};

const SCRATCH: usize = 65536;
const CACHE_LIMIT: usize = 16 * 1024 * 1024;

#[derive(Serialize)]
struct CachedReport {
    key: String,
    price: ResearchMarketReport,
    market: Option<ComparisonMarketReport>,
    #[serde(skip)]
    bytes: usize,
    #[serde(skip)]
    price_bytes: usize,
    #[serde(skip)]
    market_bytes: usize,
}

// JSON array envelopes are counted separately from immutable, already measured full elements.
fn sequence_bytes(count: usize, elements: usize, maximum: usize) -> Result<usize> {
    budget(maximum, &[2, count.saturating_sub(1), elements])
}

fn cache_bytes(cache: &[CachedReport], maximum: usize) -> Result<usize> {
    let elements = cache
        .iter()
        .try_fold(0, |total, entry| budget(maximum, &[total, entry.bytes]))?;
    sequence_bytes(cache.len(), elements, maximum)
}

fn material_bytes(
    prices: (usize, usize),
    markets: (usize, usize),
    maximum: usize,
) -> Result<usize> {
    budget(
        maximum,
        &[
            3,
            sequence_bytes(prices.0, prices.1, maximum)?,
            sequence_bytes(markets.0, markets.1, maximum)?,
        ],
    )
}

// The key commits every original coordinate, clock, root and requested code, not just report_id.
fn key(source: &HistoryDaySource, codes: &BTreeSet<String>) -> Result<String> {
    Ok(content_hash(&(source, codes))?)
}

fn available(maximum: usize, parts: &[usize]) -> Result<usize> {
    Ok(maximum - budget(maximum, parts)?)
}

pub(super) async fn visit(
    snapshot: &HistorySnapshot<'_>,
    inputs: &VerifiedValidationInputs,
    mut reserved: usize,
    visitor: &mut ValidationMarketDayVisitor<'_>,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    let rules = ValidationRules::baseline();
    let meter = &snapshot.meter;
    let original = inputs.original();
    let days = original.research().prepared.source.day_sources.len();
    if days != original.origin().registration().header().days.len() {
        return Err(conflict("validation_market_original_days").into());
    }
    let base = meter.reserved();
    meter.preflight(reserved, 1)?;
    let source_bytes = size(
        &(
            &original.research().prepared.source,
            &original.origin().view().original.context,
        ),
        rules.maximum_frozen_bytes,
    )?;
    // Lexical ownership prevents another operation/session from inheriting a cache or its budget.
    let mut cache = Vec::new();
    for ordinal in 0..days {
        check()?;
        meter.check()?;
        let _caller = meter.retain(reserved)?;
        let deadline = Instant::now() + Duration::from_secs(120);
        let check_day = || {
            check()?;
            meter.check()?;
            if Instant::now() >= deadline {
                return Err(AppError::WorkTimeout);
            }
            Ok(())
        };
        let result = tokio::time::timeout(Duration::from_secs(120), async {
            let pair = read_day(
                snapshot,
                inputs,
                ordinal,
                source_bytes,
                &mut cache,
                &check_day,
            )
            .await?;
            let other = budget(
                rules.maximum_frozen_bytes,
                &[cache_bytes(&cache, rules.maximum_frozen_bytes)?, SCRATCH],
            )?;
            check_day()?;
            let next = visitor(&pair.0, &pair.1, other)?;
            // A growing caller reservation must fit while this day's complete output still lives.
            budget(
                rules.maximum_frozen_bytes,
                &[base, next, other, size(&pair, rules.maximum_frozen_bytes)?],
            )?;
            check_day()?;
            Ok::<_, AppError>(next)
        })
        .await
        .map_err(|_| AppError::WorkTimeout)?;
        reserved = result?;
        tokio::task::yield_now().await;
    }
    check()?;
    meter.check()
}

async fn read_day(
    snapshot: &HistorySnapshot<'_>,
    inputs: &VerifiedValidationInputs,
    ordinal: usize,
    source_bytes: usize,
    cache: &mut Vec<CachedReport>,
    check: RegistrationSourceCheck<'_>,
) -> Result<Box<(ComparisonPriceDay, ComparisonMarketSourceDay)>> {
    let meter = &snapshot.meter;
    let maximum = meter.allowance()?;
    let original = inputs.original();
    let research = original.research();
    let view = &original.origin().view().original;
    let cache_limit = CACHE_LIMIT.min(maximum / 8);
    while cache_bytes(cache, ValidationRules::baseline().maximum_frozen_bytes)? > cache_limit
        && !cache.is_empty()
    {
        cache.remove(0);
    }
    // Selection temporarily indexes the original membership and copies its bounded window.
    budget(
        maximum,
        &[cache_bytes(cache, maximum)?, source_bytes * 4, SCRATCH],
    )?;
    let price_plan = selection(view, research, ordinal)?;
    let market_plan = selection(view, research, ordinal)?;
    let plan_bytes = size(&(&price_plan, &market_plan), maximum)?;
    let keys = price_plan
        .window
        .iter()
        .map(|s| key(s, &price_plan.codes))
        .collect::<Result<Vec<_>>>()?;
    // Different code unions may alternate between adjacent original days. Keep their complete
    // projections while the original report remains in this window; the full key still gates use.
    meter.charge(0, cache.len())?;
    cache.retain(|entry| {
        price_plan
            .window
            .iter()
            .any(|source| source.report_id == entry.price.report.id)
    });
    let selected: BTreeSet<_> = market_window(&price_plan)?
        .iter()
        .map(|s| s.report_id)
        .collect();
    let metadata = size(&(&keys, &selected), maximum)?;
    let mut prices = Vec::new();
    let mut markets = Vec::new();
    let mut price_bytes = 0;
    let mut market_bytes = 0;
    let mut tx = snapshot.tx.lock().await;
    for (source, key) in price_plan.window.iter().zip(keys.iter()) {
        check()?;
        meter.charge(0, 1)?;
        let market_needed = selected.contains(&source.report_id);
        let held = budget(
            maximum,
            &[
                plan_bytes,
                metadata,
                SCRATCH,
                cache_bytes(cache, maximum)?,
                material_bytes(
                    (prices.len(), price_bytes),
                    (markets.len(), market_bytes),
                    maximum,
                )?,
            ],
        )?;
        let (pair, price_size, market_size) = if let Some(entry) = cache
            .iter()
            .find(|entry| entry.key == *key && (!market_needed || entry.market.is_some()))
        {
            // Reserve the entire clone before allocating; the cached bodies remain live.
            budget(maximum, &[held, entry.bytes])?;
            (
                (
                    entry.price.clone(),
                    market_needed.then(|| entry.market.clone()).flatten(),
                ),
                entry.price_bytes,
                if market_needed { entry.market_bytes } else { 0 },
            )
        } else {
            let initial = ValidationRules::baseline()
                .maximum_source_bytes
                .checked_sub(meter.totals()?.0)
                .ok_or_else(|| conflict("validation_market_source_budget"))?;
            let mut remaining = initial;
            let mut retained = maximum - held;
            let result = if market_needed {
                report_with_prices(
                    &mut tx,
                    source,
                    Some(&price_plan.codes),
                    &mut remaining,
                    &mut retained,
                )
                .await
                .and_then(|(market, price)| {
                    Ok((
                        price.ok_or_else(|| conflict("comparison_shared_price_projection"))?,
                        Some(market),
                    ))
                })
            } else {
                let mut source_budget = SourceBudget::with_remaining(remaining);
                let report = research_market::report(&mut tx, source, &mut source_budget).await;
                remaining = source_budget.remaining();
                match report {
                    Ok((report, request)) => research_market_report::report_material(
                        &mut tx,
                        report,
                        request,
                        price_plan.codes.clone(),
                        &mut remaining,
                        &mut retained,
                    )
                    .await
                    .map(|price| (price, None)),
                    Err(error) => Err(error),
                }
            };
            // Failed reads retain all source charges reported by the original material readers.
            meter.charge(initial - remaining, 0)?;
            let pair = result?;
            let price_size = size(&pair.0, maximum)?;
            let market_size = pair
                .1
                .as_ref()
                .map(|market| size(market, maximum))
                .transpose()?
                .unwrap_or(0);
            let pair_size = budget(
                maximum,
                &[
                    3,
                    price_size,
                    if pair.1.is_some() { market_size } else { 4 },
                ],
            )?;
            let new_bytes = budget(maximum, &[pair_size, size(key, maximum)?, 128])?;
            if new_bytes <= cache_limit.saturating_sub(cache_bytes(cache, maximum)?)
                && new_bytes <= available(maximum, &[held, pair_size])?
            {
                // Never replace complete physical checks with a cached numerical projection.
                let mut entry = CachedReport {
                    key: key.clone(),
                    price: pair.0.clone(),
                    market: pair.1.clone(),
                    bytes: 0,
                    price_bytes: price_size,
                    market_bytes: market_size,
                };
                entry.bytes = size(&entry, new_bytes)?;
                cache.push(entry);
            }
            (pair, price_size, market_size)
        };
        // Full inventory/selected-feature/roster traversal remains cumulative even on cache hits.
        meter.charge(
            0,
            budget(
                ValidationRules::baseline().maximum_visits,
                &[
                    pair.0.feature_hashes.len(),
                    pair.0.features.len(),
                    pair.1
                        .as_ref()
                        .map_or(0, |m| m.feature_hashes.len() + m.roster.len()),
                ],
            )?,
        )?;
        prices.push(pair.0);
        price_bytes = budget(maximum, &[price_bytes, price_size])?;
        if let Some(market) = pair.1 {
            markets.push(market);
            market_bytes = budget(maximum, &[market_bytes, market_size])?;
        }
        budget(
            maximum,
            &[
                plan_bytes,
                metadata,
                SCRATCH,
                cache_bytes(cache, maximum)?,
                material_bytes(
                    (prices.len(), price_bytes),
                    (markets.len(), market_bytes),
                    maximum,
                )?,
            ],
        )?;
        tokio::task::yield_now().await;
    }
    drop(tx);
    let other = budget(maximum, &[cache_bytes(cache, maximum)?, metadata, SCRATCH])?;
    let material = material_bytes(
        (prices.len(), price_bytes),
        (markets.len(), market_bytes),
        maximum,
    )?;
    // Reconcile the complete arrays once, rather than serializing every prefix in every iteration.
    if material != size(&(&prices, &markets), maximum)?
        || cache_bytes(cache, maximum)? != size(cache, maximum)?
    {
        return Err(conflict("validation_market_workspace_accounting").into());
    }
    let retained = available(maximum, &[other, plan_bytes, material])?;
    let prices = ComparisonPriceDay::from_verified(price_plan, prices, retained)?;
    let retained = available(
        maximum,
        &[other, size(&(&prices, &market_plan, &markets), maximum)?],
    )?;
    let markets = ComparisonMarketSourceDay::from_verified(market_plan, markets, retained)?;
    budget(maximum, &[other, size(&(&prices, &markets), maximum)?])?;
    check()?;
    meter.check()?;
    Ok(Box::new((prices, markets)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{DateTime, Duration, Utc};
    use serde_json::json;
    use uuid::Uuid;

    #[test]
    fn counted_full_array_bytes_match_serialization_and_keep_the_exact_joint_limit() {
        let values = [
            json!(null),
            json!("中文\n\"\\"),
            json!({"price":"0.00000001","rows":[1,2,3]}),
            json!([]),
        ];
        for left in 0..=values.len() {
            for right in 0..=values.len() {
                let prices = &values[..left];
                let markets = &values[..right];
                let elements = |v: &[serde_json::Value]| {
                    v.iter()
                        .map(|row| serde_json::to_vec(row).unwrap().len())
                        .sum()
                };
                let price_sum = elements(prices);
                let market_sum = elements(markets);
                let expected = serde_json::to_vec(&(prices, markets)).unwrap().len();
                assert_eq!(
                    material_bytes((left, price_sum), (right, market_sum), expected).unwrap(),
                    expected
                );
                assert_eq!(
                    material_bytes((left, price_sum), (right, market_sum), expected - 1)
                        .unwrap_err()
                        .code(),
                    "capacity_exceeded"
                );
            }
        }
        assert!(sequence_bytes(2, usize::MAX, usize::MAX).is_err());
    }

    #[test]
    fn same_report_id_cannot_reuse_changed_source_clock_root_or_code_union() {
        let at: DateTime<Utc> = "2026-10-08T08:00:00Z".parse().unwrap();
        let date = at.date_naive();
        let days = std::collections::BTreeMap::from([(date, true)]);
        let h = "a".repeat(64);
        let id = Uuid::from_u128(9);
        let calendar = json!({"version":"synthetic-v1","source":"synthetic",
            "source_content_hash":content_hash(&days).unwrap(),"observed_at":at,
            "from":date,"to":date.succ_opt().unwrap(),"days":days});
        let source: HistoryDaySource = serde_json::from_value(json!({
            "evidence_run_id":id,"evidence_hash":h,"evidence_business_hash":h,"report_id":id,"report_hash":h,
            "input_manifest_id":id,"input_manifest_hash":h,"as_of":at,"session_date":date,
            "mode":"exploratory","provenance":"synthetic","policy_hash":h,"numeric_environment":"synthetic",
            "calendar":calendar,"calendar_hash":content_hash(&calendar).unwrap(),"return_policy_hash":h,"residual_contract_hash":h,
            "observations":0,"links":0,"projected_observations":0,"projection_hash":h,
            "current_event_ids":[],"relation_hashes":[],"members":[]
        })).unwrap();
        source.calendar.validate().unwrap();
        let codes = BTreeSet::from(["000001.SZ".into()]);
        let expected = key(&source, &codes).unwrap();
        assert_eq!(expected, key(&source.clone(), &codes.clone()).unwrap());
        for variant in 0..7 {
            let mut changed = source.clone();
            match variant {
                0 => changed.report_hash = "b".repeat(64),
                1 => changed.as_of += Duration::seconds(1),
                2 => changed.input_manifest_id = Uuid::from_u128(10),
                3 => changed.input_manifest_hash = "b".repeat(64),
                4 => changed.calendar.observed_at += Duration::seconds(1),
                5 => changed.current_event_ids.push("synthetic-event".into()),
                _ => changed.numeric_environment.push_str("-changed"),
            }
            assert_eq!(changed.report_id, source.report_id);
            assert_ne!(
                expected,
                key(&changed, &codes).unwrap(),
                "variant {variant}"
            );
        }
        for changed in [
            BTreeSet::new(),
            BTreeSet::from(["000002.SZ".into()]),
            BTreeSet::from(["000001.SZ".into(), "000002.SZ".into()]),
        ] {
            assert_ne!(expected, key(&source, &changed).unwrap());
        }
    }
}
