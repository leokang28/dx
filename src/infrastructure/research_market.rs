//! Complete sealed M1 features and receipt evidence, without reading current source rows.
use super::{
    history_runs::typed,
    research_candidates::charge,
    research_receipts::{ResearchReceipts, receipts},
    state_sources::{self, SourceBudget},
};
use crate::{
    application::{
        error::Result,
        history_inputs::{HistoryDaySource, conflict},
        research_market::ResearchMarketEvidence,
    },
    domain::{
        daily_report::{CandidateReport, DailyReportRequest},
        direct_inputs::{InputKey, InputScope},
        episode_contract::digest,
        market_features::{PriceEvidence, SecurityFeature},
        market_result::{FeatureSummary, GraphSummary, MarketOutputManifest},
        market_rules::{MAX_GRAPH_CANDIDATES, MAX_GRAPH_EDGES, MarketCapabilities},
        policy::content_hash,
        research_capabilities::{ResearchCapabilityEvidence, ResearchFeatureFamily},
        research_rules::ResearchRules,
        source_read::exchange_for_code,
        time::TimeEvidence,
    },
};
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

async fn price_references(
    tx: &mut Transaction<'_, Postgres>,
    features: &[(SecurityFeature, String)],
    receipts: &ResearchReceipts,
    request: &DailyReportRequest,
    budget: &mut SourceBudget,
) -> Result<()> {
    let calendar = request.calendar.trading_days()?;
    let previous = calendar
        .iter()
        .copied()
        .rfind(|date| *date < request.session_date);
    let mut wanted: Vec<(&str, &PriceEvidence)> = Vec::new();
    for (feature, _) in features {
        if (feature.source_status == "accepted") != feature.price_context.current.is_some()
            || feature
                .price_context
                .current
                .as_ref()
                .is_some_and(|price| price.date != request.session_date)
            || feature
                .price_context
                .previous_trading_day
                .as_ref()
                .is_some_and(|price| Some(price.date) != previous)
            || content_hash(&feature.price_return.current_reference)?
                != content_hash(
                    &feature
                        .price_context
                        .current
                        .as_ref()
                        .map(|price| &price.reference),
                )?
            || content_hash(&feature.price_return.previous_reference)?
                != content_hash(
                    &feature
                        .price_context
                        .previous_trading_day
                        .as_ref()
                        .map(|price| &price.reference),
                )?
        {
            return Err(conflict("research_market_price_context").into());
        }
        for price in [
            &feature.price_context.current,
            &feature.price_context.previous_trading_day,
        ]
        .into_iter()
        .flatten()
        {
            let metadata = receipts
                .units
                .get(&price.reference.input_unit_id)
                .ok_or_else(|| conflict("research_market_receipt"))?;
            if price.reference.member_ordinal >= metadata.scanned
                || !matches!(&metadata.scope, InputScope::Market(scope) if price.date>=scope.from && price.date<scope.to && scope.securities.as_ref().is_none_or(|codes| codes.contains(&feature.security_id)))
                || metadata.first_read_at < crate::domain::outcome_plan::session_close(price.date)?
                || !digest(&price.reference.source_content_hash)
            {
                return Err(conflict("research_market_receipt").into());
            }
            wanted.push((&feature.security_id, price));
        }
    }
    let unit_ids: Vec<_> = wanted
        .iter()
        .map(|(_, p)| p.reference.input_unit_id)
        .collect();
    let ordinals: Vec<_> = wanted
        .iter()
        .map(|(_, p)| p.reference.member_ordinal as i32)
        .collect();
    let rows = sqlx::query("SELECT k.n,m.source_key,m.key_hash,m.source_content_hash,m.accepted FROM unnest($1::uuid[],$2::int[]) WITH ORDINALITY k(unit_id,ordinal,n) JOIN direct_input_member m USING(unit_id,ordinal) ORDER BY k.n")
        .bind(unit_ids).bind(ordinals).fetch_all(&mut **tx).await?;
    budget.charge((rows.len() * 2048) as i64)?;
    if rows.len() != wanted.len() {
        return Err(conflict("research_market_reference_missing").into());
    }
    for (ordinal, (row, (code, price))) in rows.iter().zip(wanted).enumerate() {
        let key: InputKey = typed(row.try_get("source_key")?)?;
        if row.try_get::<i64, _>("n")? != ordinal as i64 + 1
            || !row.try_get::<bool, _>("accepted")?
            || row.try_get::<String, _>("source_content_hash")?
                != price.reference.source_content_hash
            || row.try_get::<String, _>("key_hash")? != content_hash(&key)?
            || !matches!(key, InputKey::Market(ref key) if key.code==code && key.time.date()==price.date && key.time.time()==chrono::NaiveTime::MIN)
        {
            return Err(conflict("research_market_reference").into());
        }
    }
    Ok(())
}

// These bodies are not market baseline features. Their complete hash inventory
// binds the M1 manifest; group/edge feature consumers must verify their own bodies.
async fn other_hashes(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    edges: bool,
    expected: usize,
    budget: &mut SourceBudget,
) -> Result<Vec<String>> {
    let maximum = if edges {
        MAX_GRAPH_EDGES
    } else {
        MAX_GRAPH_CANDIDATES
    };
    if expected > maximum {
        return Err(conflict("research_market_inventory").into());
    }
    let mut hashes = Vec::new();
    let mut after = (String::new(), String::new());
    loop {
        let rows = if edges {
            sqlx::query("SELECT CASE WHEN octet_length(left_security)<=16 THEN left_security END AS first,CASE WHEN octet_length(right_security)<=16 THEN right_security END AS second,CASE WHEN octet_length(content_hash)=64 THEN content_hash END AS hash FROM candidate_edge WHERE run_id=$1 AND (left_security COLLATE \"C\",right_security COLLATE \"C\")>($2,$3) ORDER BY left_security COLLATE \"C\",right_security COLLATE \"C\" LIMIT 128")
                .bind(id).bind(&after.0).bind(&after.1).fetch_all(&mut **tx).await?
        } else {
            sqlx::query("SELECT CASE WHEN octet_length(id)=64 THEN id END AS first,''::text AS second,CASE WHEN octet_length(content_hash)=64 THEN content_hash END AS hash FROM candidate_group WHERE run_id=$1 AND id COLLATE \"C\">$2 ORDER BY id COLLATE \"C\" LIMIT 128")
                .bind(id).bind(&after.0).fetch_all(&mut **tx).await?
        };
        if rows.is_empty() {
            break;
        }
        if hashes.len() + rows.len() > expected {
            return Err(conflict("research_market_inventory").into());
        }
        budget.charge((rows.len() * 160) as i64)?;
        for row in rows {
            let first: Option<String> = row.try_get("first")?;
            let second: Option<String> = row.try_get("second")?;
            let hash: Option<String> = row.try_get("hash")?;
            let (Some(first), Some(second), Some(hash)) = (first, second, hash) else {
                return Err(conflict("research_market_inventory").into());
            };
            if !digest(&hash) || (!edges && !digest(&first)) {
                return Err(conflict("research_market_inventory").into());
            }
            if edges {
                exchange_for_code(&first)?;
                exchange_for_code(&second)?;
            }
            after = (first, second);
            hashes.push(hash);
        }
    }
    if hashes.len() != expected {
        return Err(conflict("research_market_inventory").into());
    }
    Ok(hashes)
}

pub(super) struct MarketMaterial {
    pub output: MarketOutputManifest,
    pub feature_hashes: Vec<(String, String)>,
    pub current_prices: usize,
    pub previous_prices: usize,
    pub current_amounts: usize,
    pub adjusted_returns: usize,
    pub complete_market_scope: bool,
    pub received: chrono::DateTime<chrono::Utc>,
}

/// Bound retained inputs independently of total source transfer, across all member reports.
pub(super) fn retain(value: &impl serde::Serialize, remaining: &mut usize) -> Result<()> {
    crate::domain::state_inputs::bounded_encoding(value, *remaining)?;
    let size = serde_json::to_vec(value)
        .map_err(|_| conflict("research_member_market_encoding"))?
        .len();
    *remaining = remaining.checked_sub(size).ok_or_else(|| {
        crate::application::history_inputs::capacity("research_member_market_bytes")
    })?;
    Ok(())
}

pub(super) struct SelectedFeatures<'a> {
    pub codes: &'a BTreeSet<String>,
    pub rows: Vec<SecurityFeature>,
    pub remaining: &'a mut usize,
}

/// Same sealed M1 root proof for both fixed history days and explicit member report references.
pub(super) async fn market_material(
    tx: &mut Transaction<'_, Postgres>,
    report: &CandidateReport,
    request: &DailyReportRequest,
    receipts: &ResearchReceipts,
    budget: &mut SourceBudget,
    mut selected: Option<&mut SelectedFeatures<'_>>,
) -> Result<MarketMaterial> {
    market_material_with_features(tx, report, request, receipts, budget, |feature| {
        if let Some(selection) = selected.as_mut()
            && selection.codes.contains(&feature.security_id)
        {
            retain(&feature, selection.remaining)?;
            selection.rows.push(feature);
        }
        Ok(())
    })
    .await
}

/// Stream verified bodies to the concrete consumer, retaining the same complete root proof.
pub(super) async fn market_material_with_features(
    tx: &mut Transaction<'_, Postgres>,
    report: &CandidateReport,
    request: &DailyReportRequest,
    receipts: &ResearchReceipts,
    budget: &mut SourceBudget,
    mut consume: impl FnMut(SecurityFeature) -> Result<()>,
) -> Result<MarketMaterial> {
    let size: i64 = sqlx::query_scalar("SELECT octet_length(to_jsonb(r)::text)::bigint FROM market_discovery_run r WHERE id=$1 AND sealed")
        .bind(report.market_run_id).fetch_optional(&mut **tx).await?.ok_or_else(|| conflict("research_market_run"))?;
    let mut limit = budget.remaining();
    charge(&mut limit, size, 2 * 1024 * 1024)?;
    *budget = SourceBudget::with_remaining(limit);
    let row = sqlx::query("SELECT * FROM market_discovery_run WHERE id=$1 AND sealed")
        .bind(report.market_run_id)
        .fetch_one(&mut **tx)
        .await?;
    let feature_summary: FeatureSummary = typed(row.try_get("feature_summary")?)?;
    let graph_summary: GraphSummary = typed(row.try_get("graph_summary")?)?;
    let capabilities: MarketCapabilities = typed(row.try_get("capabilities")?)?;
    let build: String = row.try_get("build_fingerprint")?;
    let request_hash = content_hash(&(
        request.input_manifest_id,
        request.session_date,
        request.as_of,
        request.mode,
        &request.market_rules,
        &request.return_policy,
        &request.calendar,
        &request.numeric_environment,
        &build,
    ))?;
    if !digest(&build) || row.try_get::<String, _>("request_hash")? != request_hash {
        return Err(conflict("research_market_build_context").into());
    }
    let expected = usize::try_from(row.try_get::<i32, _>("expected_securities")?)
        .map_err(|_| conflict("research_market_inventory"))?;
    let codes: Vec<Option<String>> = sqlx::query_scalar("SELECT CASE WHEN octet_length(security_id)<=16 THEN security_id END FROM daily_security_feature WHERE run_id=$1 ORDER BY security_id COLLATE \"C\" LIMIT 10001")
        .bind(report.market_run_id).fetch_all(&mut **tx).await?;
    let codes: Vec<String> = codes
        .into_iter()
        .map(|code| code.ok_or_else(|| conflict("research_market_codes")))
        .collect::<std::result::Result<_, _>>()?;
    if codes.len() != expected || expected > 10000 {
        return Err(conflict("research_market_inventory").into());
    }
    for code in &codes {
        exchange_for_code(code)?;
    }
    let mut feature_hashes = Vec::new();
    let mut current_prices = 0;
    let mut previous_prices = 0;
    let mut current_amounts = 0;
    let mut adjusted_returns = 0;
    let mut after = String::new();
    loop {
        let page = state_sources::feature_page(tx, report, &after, &codes, budget).await?;
        if page.is_empty() {
            break;
        }
        if feature_hashes.len() + page.len() > expected {
            return Err(conflict("research_market_inventory").into());
        }
        price_references(tx, &page, receipts, request, budget).await?;
        for (feature, hash) in page {
            if feature.security_id != codes[feature_hashes.len()] {
                return Err(conflict("research_market_order").into());
            }
            current_prices += usize::from(feature.price_context.current.is_some());
            previous_prices += usize::from(feature.price_context.previous_trading_day.is_some());
            current_amounts += usize::from(
                feature.source_status == "accepted" && feature.activity.current_amount.is_some(),
            );
            adjusted_returns += usize::from(
                feature.price_return.status == "qualified"
                    && feature.price_return.adjusted_change.is_some(),
            );
            after = feature.security_id.clone();
            feature_hashes.push((feature.security_id.clone(), hash));
            consume(feature)?;
        }
    }
    if feature_hashes.len() != expected {
        return Err(conflict("research_market_inventory").into());
    }
    let edge_count = usize::try_from(row.try_get::<i32, _>("edge_count")?)
        .map_err(|_| conflict("research_market_inventory"))?;
    let group_count = usize::try_from(row.try_get::<i32, _>("group_count")?)
        .map_err(|_| conflict("research_market_inventory"))?;
    let edges = other_hashes(tx, report.market_run_id, true, edge_count, budget).await?;
    let groups = other_hashes(tx, report.market_run_id, false, group_count, budget).await?;
    let hashes: Vec<_> = feature_hashes
        .iter()
        .map(|(_, hash)| hash.clone())
        .collect();
    let material_hash = content_hash(&(
        "market-output-v1",
        &hashes,
        &edges,
        &groups,
        &feature_summary,
        &graph_summary,
        &capabilities,
    ))?;
    let output = MarketOutputManifest {
        feature_hashes: hashes,
        edge_hashes: edges,
        group_hashes: groups,
        feature_summary,
        graph_summary,
        capabilities,
        material_hash,
    };
    output.validate()?;
    if content_hash(&(
        row.try_get::<String, _>("request_hash")?,
        &output.material_hash,
    ))? != report.summary.market_content_hash
        || row.try_get::<String, _>("content_hash")? != report.summary.market_content_hash
        || output.feature_summary.rule_hash != request.market_rules.fingerprint()?
    {
        return Err(conflict("research_market_output_manifest").into());
    }
    let mut days = BTreeSet::new();
    let mut complete_market_scope = true;
    for scope in &receipts.plan.units {
        if let InputScope::Market(scope) = scope {
            complete_market_scope &= scope.securities.is_none();
            let mut date = scope.from;
            while date < scope.to {
                days.insert(date);
                date = date
                    .succ_opt()
                    .ok_or_else(|| conflict("research_market_calendar"))?;
            }
        }
    }
    if days.iter().ne(request.calendar.days.keys())
        || output
            .feature_summary
            .coverage
            .iter()
            .map(|day| day.date)
            .ne(request.calendar.trading_days()?)
    {
        return Err(conflict("research_market_calendar").into());
    }
    let mut expected_capabilities = MarketCapabilities::observed_daily(true);
    if !complete_market_scope {
        expected_capabilities.factor_level = "unsupported_partial_market_scope".into();
    }
    if output.capabilities != expected_capabilities
        || output.feature_summary.factor_level != expected_capabilities.factor_level
    {
        return Err(conflict("research_market_capabilities").into());
    }
    let received = receipts
        .latest_market
        .ok_or_else(|| conflict("research_market_receipt"))?;
    Ok(MarketMaterial {
        output,
        feature_hashes,
        current_prices,
        previous_prices,
        current_amounts,
        adjusted_returns,
        complete_market_scope,
        received,
    })
}

pub(super) async fn report_header(
    tx: &mut Transaction<'_, Postgres>,
    report_id: Uuid,
    budget: &mut SourceBudget,
) -> Result<(CandidateReport, DailyReportRequest)> {
    let bytes: i64 = sqlx::query_scalar("SELECT octet_length(to_jsonb(r)::text)::bigint FROM candidate_report r WHERE id=$1 AND sealed")
        .bind(report_id).fetch_optional(&mut **tx).await?.ok_or_else(|| conflict("research_market_report"))?;
    if bytes > 2 * 1024 * 1024 {
        return Err(conflict("research_market_report_bytes").into());
    }
    budget.charge(bytes)?;
    let (report, request) = state_sources::report_source(tx, report_id, budget).await?;
    state_sources::market_parent(tx, &report, &request).await?;
    Ok((report, request))
}

pub(super) async fn report_root(
    tx: &mut Transaction<'_, Postgres>,
    report: &CandidateReport,
    budget: &mut SourceBudget,
) -> Result<()> {
    let mut after = -1_i32;
    let mut contexts = Vec::new();
    loop {
        let rows = sqlx::query("SELECT ordinal,CASE WHEN octet_length(content_hash)=64 THEN content_hash END AS hash FROM report_news_context WHERE report_id=$1 AND ordinal>$2 ORDER BY ordinal LIMIT 128")
            .bind(report.id).bind(after).fetch_all(&mut **tx).await?;
        if rows.is_empty() {
            break;
        }
        if contexts.len() + rows.len() > 10000 {
            return Err(conflict("research_report_inventory").into());
        }
        budget.charge((rows.len() * 72) as i64)?;
        for row in rows {
            after = row.try_get("ordinal")?;
            let hash: Option<String> = row.try_get("hash")?;
            let hash = hash
                .filter(|value| digest(value))
                .ok_or_else(|| conflict("research_report_inventory"))?;
            if after as usize != contexts.len() {
                return Err(conflict("research_report_inventory").into());
            }
            contexts.push(hash);
        }
    }
    let business: String =
        sqlx::query_scalar("SELECT business_hash FROM candidate_report_intent WHERE job_id=$1")
            .bind(report.id)
            .fetch_one(&mut **tx)
            .await?;
    if contexts.len() != report.summary.counts.news_candidates
        || content_hash(&(business, contexts, &report.summary))? != report.content_hash
    {
        return Err(conflict("research_report_manifest").into());
    }
    Ok(())
}

pub(super) async fn report(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    budget: &mut SourceBudget,
) -> Result<(CandidateReport, DailyReportRequest)> {
    let (report, request) = report_header(tx, source.report_id, budget).await?;
    if report.content_hash != source.report_hash
        || report.as_of != source.as_of
        || report.mode != source.mode
        || report.session_date != source.session_date
        || report.input_manifest_id != source.input_manifest_id
        || report.summary.input_content_hash != source.input_manifest_hash
        || content_hash(&request.calendar)? != source.calendar_hash
        || content_hash(&request.return_policy)? != source.return_policy_hash
        || request.numeric_environment != source.numeric_environment
    {
        return Err(conflict("research_market_report").into());
    }
    report_root(tx, &report, budget).await?;
    Ok((report, request))
}

pub(super) async fn market_evidence(
    tx: &mut Transaction<'_, Postgres>,
    source: &HistoryDaySource,
    rules: &ResearchRules,
    remaining: &mut usize,
) -> Result<ResearchMarketEvidence> {
    let receipts = receipts(
        tx,
        source.input_manifest_id,
        &source.input_manifest_hash,
        remaining,
    )
    .await?;
    if receipts.plan.as_of != source.as_of || receipts.plan.mode != source.mode {
        return Err(conflict("research_market_manifest").into());
    }
    let mut budget = SourceBudget::with_remaining(*remaining);
    let (report, request) = report(tx, source, &mut budget).await?;
    let MarketMaterial {
        output,
        feature_hashes,
        current_prices,
        previous_prices,
        current_amounts,
        adjusted_returns,
        complete_market_scope,
        received,
    } = market_material(tx, &report, &request, &receipts, &mut budget, None).await?;
    let source_hash = content_hash(&(
        source.report_id,
        &source.report_hash,
        report.market_run_id,
        &report.summary.market_content_hash,
        &source.input_manifest_hash,
        &feature_hashes,
    ))?;
    let available =
        |rule_hash: String, limitations: Vec<String>| ResearchCapabilityEvidence::Available {
            source_ref_hash: source_hash.clone(),
            rule_hash,
            known_at: TimeEvidence::Unverified {
                at: source.as_of,
                reason: "sealed_derived_daily_features_with_unverified_publication_time".into(),
            },
            received_at: received,
            limitations,
        };
    let missing = |reason: &str| ResearchCapabilityEvidence::Missing {
        reason: reason.into(),
    };
    use ResearchFeatureFamily::*;
    let mut families = BTreeMap::new();
    families.insert(
        PriceHistory,
        if current_prices + previous_prices > 0 {
            available(
                source.return_policy_hash.clone(),
                vec![
                    "only_selected_history_day_price_points; warmup_and_per_security_gaps_require_sample_checks".into(),
                    "raw_prices_and_factors_are_preserved; analysis_coordinate_not_total_return".into(),
                ],
            )
        } else {
            missing("no_frozen_price_points")
        },
    );
    families.insert(
        TurnoverHistory,
        if current_amounts > 0 {
            available(
                request.market_rules.fingerprint()?,
                vec![
                    "CNY_traded_amount_and_frozen_median; not_verified_free_float_turnover".into(),
                    "warmup_and_per_security_gaps_require_sample_checks".into(),
                ],
            )
        } else {
            missing("no_frozen_traded_amount_points")
        },
    );
    families.insert(
        MarketProxy,
        if complete_market_scope && adjusted_returns > 0 {
            available(
                content_hash(&(
                    "research-observed-market-proxy-v1",
                    &source.return_policy_hash,
                    request.market_rules.fingerprint()?,
                ))?,
                vec![
                    "observed_daily_cross_section_only; per_sample_proxy_coverage_requires_checks"
                        .into(),
                    "market_proxy_not_index_total_return".into(),
                ],
            )
        } else {
            missing(if !complete_market_scope {
                "partial_market_scope"
            } else {
                "no_valid_cross_sectional_returns"
            })
        },
    );
    families.insert(HistoricalIndustry, missing(&output.capabilities.industry));
    families.insert(HistoricalStyle, missing(&output.capabilities.style));
    families.insert(
        HistoricalConcept,
        missing("no_registered_historical_concept_membership_source"),
    );
    let mut evidence = ResearchMarketEvidence {
        source_day_hash: content_hash(source)?,
        report_id: source.report_id,
        report_hash: source.report_hash.clone(),
        market_run_id: report.market_run_id,
        market_hash: report.summary.market_content_hash,
        input_manifest_hash: source.input_manifest_hash.clone(),
        latest_received_at: received,
        complete_market_scope,
        feature_hashes,
        current_prices,
        previous_prices,
        current_amounts,
        adjusted_returns,
        families,
        content_hash: String::new(),
    };
    evidence.content_hash = evidence.fingerprint(rules)?;
    *remaining = budget.remaining();
    Ok(evidence)
}

#[cfg(test)]
mod tests {
    use super::retain;

    #[test]
    fn research_member_market_retention_counts_escaped_bytes_cumulatively() {
        // Each JSON string encodes to four bytes, regardless of Rust character count.
        let mut remaining = 8;
        retain(&"\n", &mut remaining).unwrap();
        retain(&"é", &mut remaining).unwrap();
        assert_eq!(remaining, 0);
        assert!(retain(&0, &mut remaining).is_err());
        let mut too_small = 3;
        assert!(retain(&"\n", &mut too_small).is_err());
        assert_eq!(too_small, 3);
    }
}
