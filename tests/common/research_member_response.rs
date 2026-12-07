//! Synthetic prescribed M1 residuals with real source receipts, M2 computation and PostgreSQL.
//! This proves archival/ancestry contracts, not the calibration of market statistics.
use super::{
    research_sources::{drive_to, request, view},
    *,
};
use chrono::Duration;
use dx::{
    application::{
        history_runs::HistoryRepository, market_discovery::*, member_runs::MemberRepository,
        research_inputs::ResearchSourceRepository,
    },
    domain::{
        history_request::HistoryRunRequest,
        market_features::{FitSummary, ResidualPoint, features},
        market_graph::graph,
        market_rules::MarketCapabilities,
        member_reference::ReferenceKind,
        member_request::MemberRunRequest,
        member_rules::MemberRules,
        research_capabilities::ResearchCapabilityEvidence,
        research_request::ResearchRunRequest,
    },
};

async fn day(
    store: &PgStore,
    sources: &DirectSources,
    base: &DailyReportRequest,
    offset: i64,
) -> EpisodeRunRequest {
    day_with_original_news(
        store,
        sources,
        base,
        offset,
        false,
        StateMarketFixture::Original,
    )
    .await
}

#[derive(Clone, Copy)]
enum StateMarketFixture {
    Original,
    Isolated,
    Emerging,
}

async fn day_with_original_news(
    store: &PgStore,
    sources: &DirectSources,
    base: &DailyReportRequest,
    offset: i64,
    include_original_news: bool,
    state_market: StateMarketFixture,
) -> EpisodeRunRequest {
    let mut req = base.clone();
    let variant = if include_original_news {
        "-original-news"
    } else {
        ""
    };
    if offset > 0 {
        req.session_date += Duration::days(offset);
        req.as_of += Duration::days(offset);
        req.intent_key = format!("synthetic-member-response-day-{offset}{variant}");
        req.calendar.from += Duration::days(offset);
        req.calendar.to += Duration::days(offset);
        req.calendar.days = (0..81)
            .map(|i| (req.calendar.from + Duration::days(i), true))
            .collect();
        req.calendar.source_content_hash = content_hash(&req.calendar.days).unwrap();
        req.calendar.version = format!("synthetic-member-response-calendar-{offset}{variant}");
        req.calendar.observed_at = req.as_of;
        let mut units = Vec::new();
        let mut start = req.calendar.from;
        while start < req.calendar.to {
            let end = (start + Duration::days(7)).min(req.calendar.to);
            units.push(InputScope::Market(DailyReadRequest {
                from: start,
                to: end,
                as_of: req.as_of,
                securities: None,
            }));
            start = end;
        }
        // One explicitly historical 24h window when requested. The news run's seven-day
        // total span is unchanged; receipts remain the actual later capture time.
        let news_to = if include_original_news {
            base.as_of
        } else {
            req.as_of
        };
        units.push(InputScope::News(NewsReadRequest {
            from: news_to - Duration::days(1),
            to: news_to,
            as_of: req.as_of,
        }));
        let plan = InputPlan {
            version: "direct-plan-v1".into(),
            as_of: req.as_of,
            mode: req.mode,
            units,
        };
        let input = store
            .create_manifest(
                &format!("synthetic-member-response-input-{offset}{variant}"),
                &plan,
            )
            .await
            .unwrap();
        for (i, scope) in plan.units.iter().enumerate() {
            persist_unit(store, input.id, i, &sources.capture(scope).await.unwrap())
                .await
                .unwrap();
        }
        store.seal_manifest(input.id).await.unwrap();
        req.input_manifest_id = input.id;
    }
    let job = store.create_report_job(&req).await.unwrap();
    let market = req.market_request(job.id);
    let run = store.create_market_run(&market).await.unwrap();
    let actual = read_market_input(store, sources, &market).await.unwrap();
    let mut material = features(&actual, &market.rules, &market.return_policy).unwrap();
    for row in &mut material.features {
        if !matches!(state_market, StateMarketFixture::Original) {
            // Explicit synthetic graph selection: keep the news episode isolated from
            // market-group merges, so this test can exercise one fixed two-day window.
            // Original member response reports still use their complete prescribed graph.
            row.graph_qualified = false;
        }
        if ["000005.SZ", "000006.SZ", "000007.SZ", "000008.SZ"].contains(&row.security_id.as_str())
        {
            row.residuals = (0..20)
                .map(|i| {
                    let date = req.session_date - Duration::days(19 - i);
                    // Integer-derived exact 3dp values, deliberately prescribed for this fixture.
                    let ticks = (i * 17) % 23 - 11;
                    ResidualPoint {
                        date,
                        status: "normal".into(),
                        residual: Some(format!(
                            "{}{}.{:03}",
                            if ticks < 0 { "-" } else { "" },
                            ticks.abs() / 1000,
                            ticks.abs() % 1000
                        )),
                        z: Some("0".into()),
                        fit: Some(FitSummary {
                            training_from: date - Duration::days(60),
                            training_to: date - Duration::days(1),
                            observations: 60,
                            intercept: "0".into(),
                            market_slope: "1".into(),
                            residual_center: "0".into(),
                            residual_scale: "0.001".into(),
                            training_hash: content_hash(&("synthetic-prescribed-residuals", date))
                                .unwrap(),
                        }),
                    }
                })
                .collect();
            if matches!(state_market, StateMarketFixture::Emerging) {
                // A declared synthetic positive state signal, not fitted/calibrated statistics.
                let last = row.residuals.last_mut().unwrap();
                last.residual = Some("0.01".into());
                last.z = Some("3".into());
            }
        }
    }
    let graph = graph(&material, &market.rules, market.session_date, || false).unwrap();
    for page in material.features.chunks(128) {
        store.stage_features(run.id, page).await.unwrap();
    }
    store.stage_graph(run.id, &graph).await.unwrap();
    store
        .seal_market_run(
            run.id,
            &material,
            &graph,
            &MarketCapabilities::observed_daily(true),
        )
        .await
        .unwrap();
    source(
        store,
        sources,
        &req,
        &format!("synthetic-member-response-source-{offset}{variant}"),
    )
    .await
}

/// Actual bootstrap response before a state freeze; all products remain explicitly synthetic.
pub(super) async fn state_bootstrap_fixture(
    pool: &PgPool,
    core: bool,
) -> (PgStore, ResearchRunRequest) {
    state_response_window_fixture(pool, core, false).await
}

pub(super) async fn state_response_window_fixture(
    pool: &PgPool,
    core: bool,
    expires_in_window: bool,
) -> (PgStore, ResearchRunRequest) {
    let (store, sources, base) = m1::fixture_with_news(
        pool,
        Some(if core {
            "000005.SZ签订订单。000006.SZ签订订单。000007.SZ签订订单。000008.SZ签订订单。"
        } else {
            "000005.SZ、000006.SZ、000007.SZ、000008.SZ今日股价波动。"
        }),
    )
    .await;
    sqlx::query("INSERT INTO stock_daily SELECT time+n*interval '1 day',code,open,high,low,close,volume,openinterest,amount,adj_factor,turnover,totalcapital,floatcapital,pe_ttm,pe,pb FROM stock_daily CROSS JOIN generate_series(1,21) n WHERE time=$1")
        .bind(base.session_date.and_hms_opt(0,0,0).unwrap()).execute(pool).await.unwrap();
    let original = day(&store, &sources, &base, 0).await;
    let evidence = store.theme_run(original.evidence_run_id).await.unwrap();
    let theme: String = sqlx::query_scalar("SELECT theme_id FROM theme_link WHERE run_id=$1 AND security_id='000005.SZ' AND link_kind='news_link' ORDER BY id LIMIT 1")
        .bind(evidence.id).fetch_one(pool).await.unwrap();
    let evaluation = day(&store, &sources, &base, 20).await;
    let report = store.theme_run(evaluation.evidence_run_id).await.unwrap();
    let member: MemberRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-state-bootstrap-members", "evidence_run_id":evidence.id,
        "theme_id":theme, "freeze_report_id":evidence.report_id,
        "evaluation_report_id":report.report_id, "evaluation_context":evaluation.context,
        "rules":MemberRules::baseline(), "numeric_environment":env!("DX_NUMERIC_ENV"),
    }))
    .unwrap();
    let member = store.create_member_job(&member).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, member.id).await;
    let mut selected = Vec::new();
    if expires_in_window {
        // Same exchange date, strictly after the member evaluation: Core is still age 20.
        let mut later = base.clone();
        later.as_of += Duration::hours(1);
        let first = day_with_original_news(
            &store,
            &sources,
            &later,
            20,
            true,
            StateMarketFixture::Isolated,
        )
        .await;
        selected.push(serde_json::json!({"evidence_run_id":first.evidence_run_id,"as_of":first.context.as_of}));
    }
    let current = day_with_original_news(
        &store,
        &sources,
        &base,
        21,
        true,
        if expires_in_window {
            StateMarketFixture::Isolated
        } else {
            StateMarketFixture::Original
        },
    )
    .await;
    selected.push(serde_json::json!({"evidence_run_id":current.evidence_run_id,"as_of":current.context.as_of}));
    let report = store.theme_run(current.evidence_run_id).await.unwrap();
    let calendar = store
        .report_request(report.report_id)
        .await
        .unwrap()
        .calendar;
    let history: HistoryRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-state-bootstrap-history",
        "sources":selected,
        "prior_member_run_ids":[member.id], "calendar":calendar,
    }))
    .unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, selected.len()).await;
    let req = request(&[view(&store, parent, selected.len() - 1, current.context.as_of).await]);
    (store, req)
}

/// Four real Core confirmations over explicitly synthetic facts and prescribed market inputs.
pub(super) async fn state_independent_label_fixture(
    pool: &PgPool,
) -> (PgStore, ResearchRunRequest) {
    let (store, sources, base) = m1::fixture_with_news(
        pool,
        Some("000005.SZ签订订单。000006.SZ签订订单。000007.SZ签订订单。000008.SZ签订订单。"),
    )
    .await;
    sqlx::query("INSERT INTO stock_daily SELECT time+interval '1 day',code,open,high,low,close,volume,openinterest,amount,adj_factor,turnover,totalcapital,floatcapital,pe_ttm,pe,pb FROM stock_daily WHERE time=$1")
        .bind(base.session_date.and_hms_opt(0,0,0).unwrap()).execute(pool).await.unwrap();
    let original = day(&store, &sources, &base, 0).await;
    let evidence = store.theme_run(original.evidence_run_id).await.unwrap();
    let theme: String = sqlx::query_scalar("SELECT theme_id FROM theme_link WHERE run_id=$1 AND security_id='000005.SZ' AND link_kind='news_link' ORDER BY id LIMIT 1")
        .bind(evidence.id).fetch_one(pool).await.unwrap();
    let mut member: MemberRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-state-independent-prior", "evidence_run_id":evidence.id,
        "theme_id":theme, "freeze_report_id":evidence.report_id,
        "evaluation_report_id":evidence.report_id, "evaluation_context":original.context,
        "rules":MemberRules::baseline(), "numeric_environment":env!("DX_NUMERIC_ENV"),
    }))
    .unwrap();
    let prior = store.create_member_job(&member).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, prior.id).await;
    let current = day_with_original_news(
        &store,
        &sources,
        &base,
        1,
        true,
        StateMarketFixture::Emerging,
    )
    .await;
    let report = store.theme_run(current.evidence_run_id).await.unwrap();
    member.intent_key = "synthetic-state-independent-current".into();
    member.freeze_report_id = report.report_id;
    member.evaluation_report_id = report.report_id;
    member.evaluation_context = current.context.clone();
    member.previous_member_run_id = Some(prior.id);
    let selected = store.create_member_job(&member).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, selected.id).await;
    let calendar = store
        .report_request(report.report_id)
        .await
        .unwrap()
        .calendar;
    let history: HistoryRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-state-independent-history",
        "sources":[{"evidence_run_id":current.evidence_run_id,"as_of":current.context.as_of,"member_run_ids":[selected.id]}],
        "prior_member_run_ids":[prior.id], "calendar":calendar,
    })).unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, current.context.as_of).await]);
    (store, req)
}

async fn fixture(pool: &PgPool, core: bool) -> (PgStore, ResearchRunRequest) {
    let body = if core {
        "000005.SZ签订订单。000006.SZ签订订单。000007.SZ签订订单。000008.SZ签订订单。"
    } else {
        "000005.SZ、000006.SZ、000007.SZ、000008.SZ今日股价波动。"
    };
    let (store, sources, base) = m1::fixture_with_news(pool, Some(body)).await;
    sqlx::query("INSERT INTO stock_daily SELECT time+n*interval '1 day',code,open,high,low,close,volume,openinterest,amount,adj_factor,turnover,totalcapital,floatcapital,pe_ttm,pe,pb FROM stock_daily CROSS JOIN generate_series(1,41) n WHERE time=$1")
        .bind(base.session_date.and_hms_opt(0,0,0).unwrap()).execute(pool).await.unwrap();
    let original = day(&store, &sources, &base, 0).await;
    let evidence = store.theme_run(original.evidence_run_id).await.unwrap();
    let theme:String=sqlx::query_scalar("SELECT theme_id FROM theme_link WHERE run_id=$1 AND security_id='000005.SZ' AND link_kind='news_link' ORDER BY id LIMIT 1")
        .bind(evidence.id).fetch_one(pool).await.unwrap();
    let parent_evaluation = if core {
        original.clone()
    } else {
        day(&store, &sources, &base, 20).await
    };
    let parent_report = store
        .theme_run(parent_evaluation.evidence_run_id)
        .await
        .unwrap()
        .report_id;
    let mut member:MemberRunRequest=serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-member-response-parent","evidence_run_id":evidence.id,"theme_id":theme,
        "freeze_report_id":evidence.report_id,"evaluation_report_id":parent_report,"evaluation_context":parent_evaluation.context,
        "rules":MemberRules::baseline(),"numeric_environment":env!("DX_NUMERIC_ENV"),
    })).unwrap();
    let parent = store.create_member_job(&member).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, parent.id).await;
    let freeze = day(&store, &sources, &base, if core { 1 } else { 21 }).await;
    let evaluation = day(&store, &sources, &base, if core { 21 } else { 41 }).await;
    member.intent_key = "synthetic-member-response-child".into();
    member.freeze_report_id = store
        .theme_run(freeze.evidence_run_id)
        .await
        .unwrap()
        .report_id;
    member.evaluation_report_id = store
        .theme_run(evaluation.evidence_run_id)
        .await
        .unwrap()
        .report_id;
    member.evaluation_context = evaluation.context.clone();
    member.previous_member_run_id = Some(parent.id);
    let child = store.create_member_job(&member).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, child.id).await;
    let calendar = store
        .report_request(member.evaluation_report_id)
        .await
        .unwrap()
        .calendar;
    let history:HistoryRunRequest=serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-member-response-history",
        "sources":[{"evidence_run_id":evaluation.evidence_run_id,"as_of":evaluation.context.as_of,"member_run_ids":[child.id]}],"calendar":calendar,
    })).unwrap();
    let history = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, history, 1).await;
    let req = request(&[view(&store, history, 0, evaluation.context.as_of).await]);
    (store, req)
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_response_actual_bootstrap_parent_does_not_gain_independence_from_prior_label(
    pool: PgPool,
) {
    let (store, req) = tokio::spawn(async move { fixture(&pool, false).await })
        .await
        .unwrap();
    let result = store.research_member_evidence(&req, 0).await.unwrap();
    let current = result
        .proofs
        .iter()
        .find(|p| result.selected_runs.contains(&p.run_id))
        .unwrap();
    assert_eq!(current.reference_kind, ReferenceKind::PriorValidated);
    assert_eq!(current.members.len(), 4);
    assert!(current.members.iter().all(|m| !m.confirmations.is_empty()));
    assert!(current.references.iter().all(|r| !r.independent));
    assert_eq!(result.counts.unknown_members, 4);
    assert_eq!(result.counts.complete_confirmed_members, None);
    assert!(matches!(
        result.capability,
        ResearchCapabilityEvidence::Missing { .. }
    ));
    assert_comparison(&store, &req, &result).await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_response_actual_core_parent_supports_complete_independent_response(
    pool: PgPool,
) {
    let (store, req) = tokio::spawn(async move { fixture(&pool, true).await })
        .await
        .unwrap();
    let result = store.research_member_evidence(&req, 0).await.unwrap();
    assert_eq!(result.counts.selected_pool_rows, 4);
    assert_eq!(result.counts.confirmed_members, 4);
    assert_eq!(result.counts.complete_response_trials, 4);
    assert_eq!(result.counts.passed_response_trials, 4);
    assert_eq!(result.counts.complete_confirmed_members, Some(4));
    assert!(matches!(
        result.capability,
        ResearchCapabilityEvidence::Available { .. }
    ));
    assert_eq!(
        result.content_hash,
        store
            .research_member_evidence(&req, 0)
            .await
            .unwrap()
            .content_hash
    );
    assert_comparison(&store, &req, &result).await;
}

async fn assert_comparison(
    store: &PgStore,
    req: &ResearchRunRequest,
    original: &dx::application::research_member_evidence::ResearchMemberEvidence,
) {
    use dx::application::comparison_member_sources::ComparisonMemberRepository;
    let view = super::comparison_link_sources::register(store, req).await;
    let request = super::comparison_samples::request(&view);
    let day = store.comparison_member_day(&request, 0).await.unwrap();
    assert_eq!(day.material().evidence.content_hash, original.content_hash);
    assert_eq!(day.proofs().len(), 2);
    assert_eq!(day.material().evidence.counts.selected_pool_rows, 4);
    assert_eq!(
        day.schema().definitions().len(),
        usize::from(matches!(
            original.capability,
            ResearchCapabilityEvidence::Available { .. }
        ))
    );
    for candidate in day.candidates() {
        let result = day.features(&candidate.sample_id).unwrap();
        // Only an identical original origin may use the selected predecessor chain.
        let run = day.material().inventory.runs.iter().find(|r| {
            day.material().inventory.selected_runs.contains(&r.run.id)
                && r.run.frozen_context.origin == candidate.observation.origin
        });
        assert_eq!(
            result.selected.as_ref().map(|s| s.run_id),
            run.map(|r| r.run.id)
        );
    }
    assert_eq!(
        day.content_hash(),
        store
            .comparison_member_day(&request, 0)
            .await
            .unwrap()
            .content_hash()
    );
}
