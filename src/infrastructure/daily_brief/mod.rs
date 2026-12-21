//! PostgreSQL persistence (`dx_v2.daily_brief`), upstream read-only loaders, query paths,
//! Markdown export, and 21:00 Asia/Shanghai scheduled daemon for Daily Post-Close Linkage Briefs.
mod loaders;
mod queries;
mod runner;
#[cfg(test)]
mod tests;

use crate::{
    application::error::Result,
    domain::{
        daily_brief::{DailyLinkageBrief, render_daily_brief_markdown},
        error::DomainError,
        scorecard::extract_scorecard_day_summary,
    },
};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{
    PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::path::{Path, PathBuf};

fn resolve_source_env_file_for_read() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("DX_SOURCE_ENV_FILE") {
        let pb = PathBuf::from(p.trim());
        if pb.is_file() {
            return Some(pb);
        }
    }
    for candidate in ["/run/dx/source.env", ".env"] {
        let pb = PathBuf::from(candidate);
        if pb.is_file() {
            return Some(pb);
        }
    }
    None
}

async fn connect_readonly_pool(
    options: PgConnectOptions,
    max_conns: u32,
    stmt_timeout_sql: &'static str,
) -> Result<PgPool> {
    Ok(PgPoolOptions::new()
        .max_connections(max_conns)
        .acquire_timeout(std::time::Duration::from_secs(15))
        .idle_timeout(std::time::Duration::from_secs(180))
        .max_lifetime(std::time::Duration::from_secs(900))
        .test_before_acquire(true)
        .after_connect(move |connection, _| {
            Box::pin(async move {
                sqlx::query("SET default_transaction_read_only=on")
                    .execute(&mut *connection)
                    .await?;
                sqlx::query(stmt_timeout_sql)
                    .execute(&mut *connection)
                    .await?;
                sqlx::query("SET lock_timeout='2s'")
                    .execute(&mut *connection)
                    .await?;
                Ok(())
            })
        })
        .connect_with(options)
        .await?)
}

async fn connect_readonly_fast(options: PgConnectOptions) -> Result<PgPool> {
    connect_readonly_pool(options, 1, "SET statement_timeout='45s'").await
}

#[derive(Debug)]
pub enum TradingDayBriefOutcome {
    /// Real trading day with landed post-close daily bars; persisted & exported.
    Generated(Box<DailyLinkageBrief>),
    /// `report_date` is a weekend or statutory exchange holiday (not in `public.tradingdays`).
    SkippedNonTradingDay { report_date: NaiveDate },
    /// `report_date` IS an open trading day, but post-close `stock_daily` bars have not landed yet.
    AwaitingMarketBars {
        report_date: NaiveDate,
        latest_bar_day: NaiveDate,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TradingSessionGate {
    Ready,
    SkippedNonTradingDay,
    AwaitingMarketBars { latest_bar_day: NaiveDate },
}

fn evaluate_trading_session_gate(
    report_date: NaiveDate,
    open_days_up_to_report: &[NaiveDate],
    latest_bar_day: NaiveDate,
) -> TradingSessionGate {
    if matches!(
        report_date.weekday(),
        chrono::Weekday::Sat | chrono::Weekday::Sun
    ) || open_days_up_to_report.last().copied() != Some(report_date)
    {
        return TradingSessionGate::SkippedNonTradingDay;
    }
    if latest_bar_day < report_date {
        return TradingSessionGate::AwaitingMarketBars { latest_bar_day };
    }
    TradingSessionGate::Ready
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DailyBriefBackfillReport {
    pub from_date: NaiveDate,
    pub to_date: NaiveDate,
    pub total_trading_days: usize,
    pub skipped_days: usize,
    pub generated_days: usize,
    pub minute_days: usize,
    pub elapsed_secs: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DailyBriefListItem {
    pub report_date: NaiveDate,
    pub market_session_date: NaiveDate,
    pub is_trading_day: bool,
    pub as_of_shanghai: String,
    pub up_count: usize,
    pub down_count: usize,
    pub limit_up_approx_count: usize,
    pub total_amount_billion_cny: f64,
    pub top_concept: Option<String>,
    pub evening_news_total: usize,
    pub generated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RotationDayPulse {
    pub date: NaiveDate,
    pub up_count: usize,
    pub down_count: usize,
    pub limit_up_count: usize,
    #[serde(default)]
    pub limit_down_count: Option<usize>,
    pub equal_weight_ret: Option<f64>,
    pub total_amount_billion_cny: f64,
    pub top_concept: Option<String>,
    #[serde(default)]
    pub max_limit_up_streak: Option<usize>,
    #[serde(default)]
    pub broken_limit_up_count: Option<usize>,
    #[serde(default)]
    pub broken_board_rate: Option<f64>,
    #[serde(default)]
    pub big_loss_count: Option<usize>,
    #[serde(default)]
    pub prev_limit_up_open_premium: Option<f64>,
    #[serde(default)]
    pub prev_limit_up_close_ret: Option<f64>,
    #[serde(default)]
    pub prev_continuous_close_ret: Option<f64>,
    #[serde(default)]
    pub first_to_second_rate: Option<f64>,
    #[serde(default)]
    pub top30_amount_avg_ret: Option<f64>,
    #[serde(default)]
    pub sentiment_stage: Option<String>,
    #[serde(default)]
    pub inflection_node: Option<String>,
    #[serde(default)]
    pub style_regime: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RotationLeaderChip {
    pub security_id: String,
    pub security_name: String,
    pub daily_ret: Option<f64>,
    pub ret_5d: Option<f64>,
    pub amount_billion_cny: f64,
    pub is_limit_up: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RotationDayCell {
    pub rank: usize,
    pub heat_score: f64,
    pub weighted_excess_ret: Option<f64>,
    pub board_ret: Option<f64>,
    pub amount_billion_cny: f64,
    pub amount_ratio_20d: Option<f64>,
    pub limit_up_count: usize,
    #[serde(default)]
    pub broken_limit_up_count: Option<usize>,
    #[serde(default)]
    pub broken_board_rate: Option<f64>,
    #[serde(default)]
    pub max_streak: Option<usize>,
    #[serde(default)]
    pub up_count: Option<usize>,
    #[serde(default)]
    pub traded_members: Option<usize>,
    pub news_count: usize,
    pub top3_ret_5d: Option<f64>,
    #[serde(default)]
    pub trap_verdict: Option<String>,
    #[serde(default)]
    pub trap_label: Option<String>,
    pub leaders: Vec<RotationLeaderChip>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RotationBoardRow {
    pub board_code: String,
    pub board_name: String,
    pub active_days: usize,
    pub top10_days: usize,
    pub top3_days: usize,
    pub max_consecutive_days: usize,
    pub current_streak_days: usize,
    pub is_fan_churn: bool,
    pub one_day_trip_count: usize,
    pub one_day_trip_rate: Option<f64>,
    pub trap_days: usize,
    pub latest_rank: Option<usize>,
    pub latest_heat: Option<f64>,
    pub peak_heat: f64,
    pub avg_heat: f64,
    pub cells: Vec<Option<RotationDayCell>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MainlineRotationResponse {
    pub days_requested: usize,
    pub dates: Vec<RotationDayPulse>,
    pub boards: Vec<RotationBoardRow>,
}

/// Build compact multi-day rotation & stock-hit projection stored inline on `daily_brief`
/// so list, rotation matrix, and stock X-Ray queries never decompress the full `brief_json`.
pub fn build_rotation_summary(brief: &DailyLinkageBrief) -> serde_json::Value {
    let items: Vec<serde_json::Value> = brief
        .top_hot_concepts
        .iter()
        .map(|b| {
            let mut sorted_stocks = b.top_stocks.clone();
            sorted_stocks.sort_by(|a, c| {
                c.ret_5d
                    .unwrap_or(-99.0)
                    .total_cmp(&a.ret_5d.unwrap_or(-99.0))
                    .then_with(|| c.amount_billion_cny.total_cmp(&a.amount_billion_cny))
            });
            let leaders: Vec<serde_json::Value> = sorted_stocks
                .into_iter()
                .take(3)
                .map(|s| {
                    serde_json::json!({
                        "security_id": s.security_id,
                        "security_name": s.security_name,
                        "daily_ret": s.daily_ret,
                        "ret_5d": s.ret_5d,
                        "amount_billion_cny": s.amount_billion_cny,
                        "is_limit_up": s.is_limit_up_approx,
                    })
                })
                .collect();
            let compact_stocks: Vec<serde_json::Value> = b
                .top_stocks
                .iter()
                .map(|s| {
                    serde_json::json!({
                        "security_id": s.security_id,
                        "daily_ret": s.daily_ret,
                        "ret_5d": s.ret_5d,
                        "amount_billion_cny": s.amount_billion_cny,
                        "is_limit_up_approx": s.is_limit_up_approx,
                        "streak_days": s.streak_days,
                    })
                })
                .collect();
            serde_json::json!({
                "board_code": b.board_code,
                "board_name": b.board_name,
                "rank": b.rank,
                "heat_score": b.heat.as_ref().map(|h| h.composite_score).unwrap_or(0.0),
                "weighted_excess_ret": b.heat.as_ref().and_then(|h| h.weighted_excess_ret),
                "board_ret": b.board_ret,
                "amount_billion_cny": b.board_amount_billion_cny,
                "amount_ratio_20d": b.board_amount_ratio_20d,
                "limit_up_count": b.limit_up_count,
                "broken_limit_up_count": b.trap.as_ref().map(|t| t.broken_limit_up_count),
                "broken_board_rate": b.trap.as_ref().and_then(|t| t.broken_board_rate),
                "max_streak": b.trap.as_ref().map(|t| t.max_streak_in_board),
                "up_count": b.up_count,
                "traded_members": b.traded_members,
                "news_count": b.daytime_news_count + b.evening_news_count,
                "top3_ret_5d": b.heat.as_ref().and_then(|h| h.top3_ret_5d),
                "trap_verdict": b.trap.as_ref().map(|t| t.verdict.as_str()),
                "trap_label": b.trap.as_ref().map(|t| t.label.as_str()),
                "leaders": leaders,
                "top_stocks": compact_stocks,
            })
        })
        .collect();
    serde_json::Value::Array(items)
}

/// Build compact scalar sentiment pulse + compact scorecard summary stored inline on
/// `daily_brief.sentiment_summary` (zero schema migration, avoids ~1 GB TOAST reads on 2-year queries).
pub fn build_sentiment_summary(brief: &DailyLinkageBrief) -> serde_json::Value {
    let scorecard = extract_scorecard_day_summary(brief);
    match &brief.sentiment {
        Some(s) => serde_json::json!({
            "limit_down_count": brief.market_pulse.limit_down_approx_count,
            "max_limit_up_streak": s.max_limit_up_streak,
            "first_board_count": s.first_board_count,
            "continuous_board_count": s.continuous_board_count,
            "broken_limit_up_count": s.broken_limit_up_count,
            "broken_board_rate": s.broken_board_rate,
            "big_loss_count": s.big_loss_count,
            "prev_limit_up_open_premium": s.prev_limit_up_open_premium,
            "prev_limit_up_close_ret": s.prev_limit_up_close_ret,
            "prev_continuous_close_ret": s.prev_continuous_close_ret,
            "first_to_second_rate": s.first_to_second_rate,
            "top30_amount_avg_ret": s.top30_amount_avg_ret,
            "sentiment_stage": s.sentiment_stage,
            "inflection_node": s.inflection_node,
            "style_regime": s.style_split.as_ref().map(|sp| sp.style_regime.as_str()),
            "scorecard": scorecard,
        }),
        None => serde_json::json!({
            "limit_down_count": brief.market_pulse.limit_down_approx_count,
            "scorecard": scorecard,
        }),
    }
}

fn write_brief_markdown(dir: &Path, brief: &DailyLinkageBrief, update_latest: bool) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(|_| {
        DomainError::new(
            "storage_io",
            "out_dir",
            "cannot create daily brief output dir",
        )
    })?;
    let md = render_daily_brief_markdown(brief);
    let dated_path = dir.join(format!("{}.md", brief.report_date));
    std::fs::write(&dated_path, &md).map_err(|_| {
        DomainError::new("storage_io", "out_dir", "cannot write dated brief markdown")
    })?;
    if update_latest {
        let latest_path = dir.join("latest.md");
        std::fs::write(&latest_path, &md).map_err(|_| {
            DomainError::new(
                "storage_io",
                "out_dir",
                "cannot write latest brief markdown",
            )
        })?;
    }
    Ok(())
}
