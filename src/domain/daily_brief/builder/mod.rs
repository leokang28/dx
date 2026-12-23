//! Point-in-time daily post-close linkage brief assembly engine (modular 6-stage pipeline).
mod board_catalyst;
mod board_stats;
mod board_stocks;
mod board_traps;
mod news_linkage;
mod pulse;
mod rankings_and_clues;
mod sentiment_assemble;
mod sentiment_scan;
mod snapshots;
mod summary;
mod theme_resolve;
mod theme_scoring;

use crate::domain::{
    daily_brief::DailyLinkageBrief,
    error::{DomainError, Result},
    market_catalog::{
        CompactDailyBar, ConceptBoardDef, EnrichedNewsArticle, IndexDailyBar, SecurityMeta,
    },
    microstructure::StockMicrostructure,
    news_enrichment::NewsEnrichmentRecord,
    policy_config::DxPolicyConfig,
};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use std::collections::HashMap;

#[allow(clippy::too_many_arguments)]
pub fn build_daily_linkage_brief(
    report_date: NaiveDate,
    market_session_date: NaiveDate,
    as_of: DateTime<Utc>,
    open_days: &[NaiveDate],
    securities: Vec<SecurityMeta>,
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
    index_bars: &HashMap<String, HashMap<NaiveDate, IndexDailyBar>>,
    cls_boards: Vec<ConceptBoardDef>,
    articles: &[EnrichedNewsArticle],
    enrichments: &HashMap<String, NewsEnrichmentRecord>,
) -> Result<DailyLinkageBrief> {
    build_daily_linkage_brief_with_microstructure(
        report_date,
        market_session_date,
        as_of,
        open_days,
        securities,
        bars_by_sec,
        index_bars,
        cls_boards,
        articles,
        enrichments,
        &HashMap::new(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_daily_linkage_brief_with_microstructure(
    report_date: NaiveDate,
    market_session_date: NaiveDate,
    as_of: DateTime<Utc>,
    open_days: &[NaiveDate],
    securities: Vec<SecurityMeta>,
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
    index_bars: &HashMap<String, HashMap<NaiveDate, IndexDailyBar>>,
    cls_boards: Vec<ConceptBoardDef>,
    articles: &[EnrichedNewsArticle],
    enrichments: &HashMap<String, NewsEnrichmentRecord>,
    microstructures: &HashMap<String, StockMicrostructure>,
) -> Result<DailyLinkageBrief> {
    build_daily_linkage_brief_with_policy(
        report_date,
        market_session_date,
        as_of,
        open_days,
        securities,
        bars_by_sec,
        index_bars,
        cls_boards,
        articles,
        enrichments,
        microstructures,
        &DxPolicyConfig::default(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_daily_linkage_brief_with_policy(
    report_date: NaiveDate,
    market_session_date: NaiveDate,
    as_of: DateTime<Utc>,
    open_days: &[NaiveDate],
    securities: Vec<SecurityMeta>,
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
    index_bars: &HashMap<String, HashMap<NaiveDate, IndexDailyBar>>,
    cls_boards: Vec<ConceptBoardDef>,
    articles: &[EnrichedNewsArticle],
    enrichments: &HashMap<String, NewsEnrichmentRecord>,
    microstructures: &HashMap<String, StockMicrostructure>,
    policy: &DxPolicyConfig,
) -> Result<DailyLinkageBrief> {
    let Some(t0_pos) = open_days.iter().position(|&d| d == market_session_date) else {
        return Err(DomainError::invalid(
            "market_session_date",
            "market_session_date not present in open_days",
        ));
    };
    let is_trading_day = report_date == market_session_date;
    let as_of_sh = as_of.with_timezone(&chrono_tz::Asia::Shanghai);
    let as_of_shanghai = as_of_sh.format("%Y-%m-%d %H:%M:%S").to_string();

    // Time boundary separating daytime catalysis vs post-close evening news:
    //   daytime_catalyst: (prev_trading_day 15:00 Shanghai) .. (market_session_date 15:00 Shanghai)
    //   evening_after_close: (market_session_date 15:00 Shanghai) .. as_of
    let market_close_cutoff = chrono_tz::Asia::Shanghai
        .from_local_datetime(
            &market_session_date
                .and_hms_opt(15, 0, 0)
                .expect("valid close time"),
        )
        .single()
        .expect("shanghai")
        .with_timezone(&Utc);
    let prev_close_start = if t0_pos > 0 {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(
                &open_days[t0_pos - 1]
                    .and_hms_opt(15, 0, 0)
                    .expect("valid close time"),
            )
            .single()
            .expect("shanghai")
            .with_timezone(&Utc)
    } else {
        market_close_cutoff - chrono::Duration::hours(24)
    };
    // Rolling 3-session PIT lookback strictly for emerging dark-line news co-mention memory
    // (preserves T-1/T-2 theme identity when stocks lock one-word limit-up on T with no intraday flash).
    let darkline_news_start = if t0_pos >= 3 {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(
                &open_days[t0_pos - 3]
                    .and_hms_opt(15, 0, 0)
                    .expect("valid close time"),
            )
            .single()
            .expect("shanghai")
            .with_timezone(&Utc)
    } else if let Some(&first_d) = open_days.first() {
        chrono_tz::Asia::Shanghai
            .from_local_datetime(&first_d.and_hms_opt(0, 0, 0).expect("valid"))
            .single()
            .expect("shanghai")
            .with_timezone(&Utc)
            .min(prev_close_start)
    } else {
        prev_close_start - chrono::Duration::days(4)
    };

    let snap = snapshots::compute_market_snapshots(
        market_session_date,
        t0_pos,
        open_days,
        &securities,
        bars_by_sec,
        index_bars,
        microstructures,
    );

    let news_stage = news_linkage::build_indices_and_scan_news(
        market_session_date,
        t0_pos,
        as_of,
        market_close_cutoff,
        prev_close_start,
        darkline_news_start,
        open_days,
        securities,
        cls_boards,
        articles,
        enrichments,
    );

    let board_ctx = board_traps::BoardBuildContext {
        market_session_date,
        t0_pos,
        open_days,
        bars_by_sec,
        index_bars,
        stock_snaps: &snap.stock_snaps,
        bench_day_rets: &snap.bench_day_rets,
        recent5_start: snap.recent5_start,
        eq_mean_5d: snap.eq_mean_5d,
        total_amount_cny: snap.total_amount_cny,
        stock_relevance_map: &news_stage.stock_relevance_map,
        mentioned_stocks_today: &news_stage.mentioned_stocks_today,
        policy_backing_by_board: &news_stage.policy_backing_by_board,
        policy,
    };
    let mut cls_all = board_traps::build_board_snaps(
        &board_ctx,
        &news_stage.cls_index,
        &news_stage.cls_news_map,
        snap.eq_mean,
    );
    let mut sw_all = board_traps::build_board_snaps(
        &board_ctx,
        &news_stage.sw_index,
        &news_stage.sw_news_map,
        snap.csi_all_ret,
    );

    let stock_attr_map = theme_resolve::compute_dynamic_attributions(
        &news_stage.cls_index,
        &cls_all,
        &news_stage.stock_cls_memberships,
        &snap.stock_snaps,
        &news_stage.stock_board_news_co,
    );
    theme_resolve::attach_board_row_attributions(&mut cls_all, &stock_attr_map);
    theme_resolve::attach_board_row_attributions(&mut sw_all, &stock_attr_map);

    let sent_scan = sentiment_scan::scan_sentiment_stocks(&snap.stock_snaps, &stock_attr_map);
    let sentiment = sentiment_assemble::assemble_market_sentiment(
        sent_scan,
        &cls_all,
        &snap.market_pulse,
        snap.previous_stage_opt,
        snap.csi300_ret,
        snap.gz2000_ret,
        snap.dividend_ret,
    );

    let views = rankings_and_clues::build_ranked_views_and_quadrants(
        cls_all,
        sw_all,
        &news_stage.cls_index,
        &news_stage.stock_cls_memberships,
        &snap.stock_snaps,
        &sentiment,
        &news_stage.stock_news_titles_today,
        &news_stage.stock_news_titles_recent,
    );

    summary::synthesize_summary_and_seal_brief(
        report_date,
        market_session_date,
        is_trading_day,
        as_of,
        as_of_shanghai,
        news_stage.total_news_scanned,
        news_stage.daytime_news_total,
        news_stage.evening_news_total,
        snap.market_pulse,
        sentiment,
        views,
    )
}
