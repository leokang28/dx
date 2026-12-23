//! Per-board linkage, stock rank, news catalyst, trap analysis, and top-level `DailyLinkageBrief` DTOs.
use super::{MainlineFamily, MarketPulse, MarketSentiment, is_false, is_zero};
use crate::domain::{
    darkline::EmergingDarkLineClue,
    market_catalog::SectorTrack,
    news_scoring::{AuthorityTier, CatalystHorizon, CatalystNovelty, NoticeFlag},
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BoardStockRankRow {
    pub rank: usize,
    pub security_id: String,
    pub security_name: String,
    pub is_core: bool,
    pub close: f64,
    pub daily_ret: Option<f64>,
    pub excess_ret: Option<f64>,
    pub ret_3d: Option<f64>,
    pub ret_5d: Option<f64>,
    pub amount_billion_cny: f64,
    pub amount_ratio_20d: Option<f64>,
    pub is_limit_up_approx: bool,
    pub news_mentioned_today: bool,
    pub assoc_desc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub news_relevance_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_news_title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streak_days: Option<usize>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_one_word: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub touched_limit_up_broken: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anomaly_10d_dev: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anomaly_30d_dev: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anomaly_next_headroom: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anomaly_status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub float_cap_yi: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turnover_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub amount_vs_prev: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turnover_health: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seal_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seal_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_board_count: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub late_session_amt_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intraday_rebound_amp: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vwap_support_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underwater_time_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal_quality: Option<String>,
    /// Actionable carrier hint based on >=2-board height-setting one-word anchor or early safe streak core:
    /// `"2板一字锚·仅观望"` | `"高位一字锚·防一致"` | `"一字锚·次强换手"` | `"早盘核心换手"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carrier_note: Option<String>,
    /// Today's dynamic primary driving theme (5-dimension causal & pure-peer attribution).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_theme_code: Option<String>,
    /// Independent secondary co-resonating theme(s) when genuine dual-line resonance is detected.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub co_themes: Vec<String>,
    /// `"news_peer"` | `"news_direct"` | `"dual_resonance"` | `"time_peer"` | `"peer_resonance"` | `"independent"`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_evidence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_evidence_detail: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BoardNewsItem {
    pub public_id: String,
    pub published_at: DateTime<Utc>,
    pub published_at_shanghai: String,
    /// `"daytime_catalyst"` (prev_close 15:00 .. today 15:00) or `"evening_after_close"` (>= 15:00).
    pub session_phase: String,
    pub level: String,
    pub primary_topic: String,
    pub matched_keyword: String,
    pub title: String,
    pub content_excerpt: String,
    pub mentioned_stocks: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_method: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub match_score: Option<f64>,
    /// `"hard"` | `"soft"` | `"risk"`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalyst_quality: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authority_tier: Option<AuthorityTier>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub horizon: Option<CatalystHorizon>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub novelty: Option<CatalystNovelty>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice_flag: Option<NoticeFlag>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal_reason: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrapFlag {
    pub code: String,
    pub label: String,
    pub severity: String,
    pub detail: String,
}

/// Transparent white-box detector for one-day-trip pulses, intraday fade dumps,
/// bear-trend counter-rallies, and microcap-only noise (zero black-box model).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BoardTrapAnalysis {
    /// `"clean"` | `"caution"` | `"healthy_divergence"` | `"trap_warning"`
    pub verdict: String,
    pub label: String,
    pub broken_limit_up_count: usize,
    pub broken_board_rate: Option<f64>,
    pub fade_amt_ratio: f64,
    pub limit_up_median_amt_yi: Option<f64>,
    pub ret_20d: Option<f64>,
    pub above_ma20_ratio: Option<f64>,
    pub has_afternoon_surprise_news: bool,
    pub soft_news_only: bool,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub one_word_limit_up_count: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub max_streak_in_board: usize,
    /// True when the board carries a `>=3`-board non-ST leader while broad/tail members still show
    /// trap/fade divergence — keeps trap flags intact and surfaces both sides honestly.
    #[serde(default, skip_serializing_if = "is_false")]
    pub high_streak_divergence: bool,
    pub flags: Vec<TrapFlag>,
}

/// White-box 5-dimension short-term heat & strength breakdown for a sector board.
/// Explicitly exploratory & uncalibrated (`0.0..=100.0` cross-sectional percentile scores).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BoardHeatBreakdown {
    pub composite_score: f64,
    pub deviation_score: f64,
    pub capital_score: f64,
    pub leader_score: f64,
    pub resilience_score: f64,
    pub catalyst_score: f64,
    pub weighted_board_ret: Option<f64>,
    pub weighted_excess_ret: Option<f64>,
    pub excess_ret_5d: Option<f64>,
    pub down_day_alpha_5d: Option<f64>,
    pub amount_ratio_3d_avg: Option<f64>,
    pub market_amount_share: f64,
    pub active_big_cap_count: usize,
    pub top3_ret_5d: Option<f64>,
    pub high_20d_amt_ratio: Option<f64>,
    pub core_close_pos: Option<f64>,
    pub high_pos_support_ratio: Option<f64>,
    pub big_loss_amt_ratio: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub catalyst_weighted_raw: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_backing_score: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BoardLinkageSnapshot {
    pub rank: usize,
    pub track: SectorTrack,
    pub board_code: String,
    pub board_name: String,
    /// `"news_and_price_resonance"` | `"pure_capital_surge"` | `"news_without_price_lift"`
    /// | `"evening_fermenting"` | `"fading_pullback"` | `"neutral"`
    pub linkage_type: String,
    pub traded_members: usize,
    pub up_count: usize,
    pub up_ratio: Option<f64>,
    pub limit_up_count: usize,
    pub strong_5pct_count: usize,
    pub board_ret: Option<f64>,
    pub excess_ret: Option<f64>,
    pub pre_ret_3d: Option<f64>,
    pub pre_ret_5d: Option<f64>,
    pub board_amount_billion_cny: f64,
    pub board_amount_ratio_20d: Option<f64>,
    pub front_run_risk: bool,
    pub daytime_news_count: usize,
    pub daytime_b_count: usize,
    pub evening_news_count: usize,
    pub evening_b_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daytime_catalyst_weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evening_catalyst_weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_backing_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_backing_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_authority_tier: Option<AuthorityTier>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub clarification_count: usize,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub notice_risk_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub heat: Option<BoardHeatBreakdown>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trap: Option<BoardTrapAnalysis>,
    /// `"core_mainline"` | `"mid_branch"` | `"micro_branch"`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capacity_tier: Option<String>,
    /// Chronologically earliest-sealed non-ST limit-up leaders inside this board (when minute data exists).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignition_leaders: Vec<String>,
    pub top_stocks: Vec<BoardStockRankRow>,
    pub weak_stocks: Vec<BoardStockRankRow>,
    pub latest_news: Vec<BoardNewsItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct QuadrantBoardPill {
    pub track: SectorTrack,
    pub board_code: String,
    pub board_name: String,
    pub board_ret: Option<f64>,
    pub excess_ret: Option<f64>,
    pub pre_ret_3d: Option<f64>,
    pub limit_up_count: usize,
    pub daytime_news_count: usize,
    pub evening_news_count: usize,
    pub evening_b_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evening_catalyst_weight: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_authority_tier: Option<AuthorityTier>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy_backing_label: Option<String>,
    pub front_run_risk: bool,
    pub top_stock_summary: String,
    pub headline_excerpt: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LinkageQuadrants {
    /// News + Market resonance leaders (daytime news >= 1 & board_ret >= +1.5%).
    pub resonance_leaders: Vec<QuadrantBoardPill>,
    /// Pure capital movers (no daytime news & board_ret >= +1.5%).
    pub pure_capital_movers: Vec<QuadrantBoardPill>,
    /// Heavy daytime B-level news but muted/negative market reaction.
    pub news_silent_or_fade: Vec<QuadrantBoardPill>,
    /// Post-close 15:00..as_of fresh news fermentation for next session watch.
    pub evening_watch: Vec<QuadrantBoardPill>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DailyLinkageBrief {
    pub version: String,
    pub report_date: NaiveDate,
    pub market_session_date: NaiveDate,
    pub is_trading_day: bool,
    pub as_of: DateTime<Utc>,
    pub as_of_shanghai: String,
    pub total_news_scanned: usize,
    pub daytime_news_total: usize,
    pub evening_news_total: usize,
    pub market_pulse: MarketPulse,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sentiment: Option<MarketSentiment>,
    pub quadrants: LinkageQuadrants,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mainline_families: Vec<MainlineFamily>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub emerging_clues: Vec<EmergingDarkLineClue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concept_catalog_updated_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top_hot_concepts: Vec<BoardLinkageSnapshot>,
    pub top_strong_concepts: Vec<BoardLinkageSnapshot>,
    pub top_weak_concepts: Vec<BoardLinkageSnapshot>,
    pub all_sw_industries: Vec<BoardLinkageSnapshot>,
    pub evening_buzz_concepts: Vec<BoardLinkageSnapshot>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub silent_news_concepts: Vec<BoardLinkageSnapshot>,
    pub summary_bullets: Vec<String>,
    pub disclosures: Vec<String>,
    pub content_hash: String,
}
