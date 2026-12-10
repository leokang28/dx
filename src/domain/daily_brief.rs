//! Daily 21:00 Post-Close Stock-Sector-News Linkage Analysis Domain Engine.
//! Strictly point-in-time (`<= as_of`): distinguishes daytime catalysis (`prev_close 15:00 .. 15:00`)
//! from evening post-close fermentation (`15:00 .. 21:00`), ranks strongest & weakest CLS concepts
//! and all 31 official Shenwan industries, ranks top & laggard stocks inside every ranked board,
//! classifies 4 linkage quadrants, flags front-run risk (`pre_ret_3d >= +6%`), and renders Markdown.
use super::{
    anomaly::{
        StockAnomalyMonitor, approx_limit_threshold, benchmark_for_stock,
        classify_news_catalyst_quality, compute_stock_anomaly,
    },
    error::{DomainError, Result},
    market_catalog::{
        BoardKeywordIndex, CompactDailyBar, ConceptBoardDef, ConceptMemberInfo,
        EnrichedNewsArticle, EntityIndex, IndexDailyBar, SectorTrack, SecurityMeta,
        official_sw_industry_specs,
    },
    news_enrichment::{MatchMethod, NewsEnrichmentRecord, is_recap_or_digest_title},
    policy::content_hash,
};
use chrono::{DateTime, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};

pub const DAILY_BRIEF_VERSION: &str = "dx-daily-brief-v1";

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MajorIndexQuote {
    pub code: String,
    pub name: String,
    pub close: f64,
    pub daily_ret: Option<f64>,
    pub amount_billion_cny: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MarketPulse {
    pub traded_stocks: usize,
    pub up_count: usize,
    pub down_count: usize,
    pub flat_count: usize,
    pub limit_up_approx_count: usize,
    pub limit_down_approx_count: usize,
    pub strong_5pct_count: usize,
    pub weak_5pct_count: usize,
    pub equal_weight_mean_ret: Option<f64>,
    pub median_ret: Option<f64>,
    pub total_amount_billion_cny: f64,
    pub major_indices: Vec<MajorIndexQuote>,
}

fn is_false(v: &bool) -> bool {
    !*v
}

fn is_zero(v: &usize) -> bool {
    *v == 0
}

/// Fixed, exhaustive partition of the 31 official Shenwan Level-1 industries into
/// 7 canonical A-share macro camps (purely standard classification, zero ad-hoc tuning).
pub fn macro_camp_for_sw_industry(industry: &str) -> &'static str {
    match industry {
        "计算机" | "电子" | "通信" | "传媒" => "TMT·大科技",
        "食品饮料" | "家用电器" | "社会服务" | "商贸零售" | "农林牧渔" | "轻工制造"
        | "纺织服饰" | "美容护理" => "大消费",
        "机械设备" | "汽车" | "电力设备" | "国防军工" => "高端制造",
        "有色金属" | "石油石化" | "煤炭" | "基础化工" | "钢铁" | "建筑材料" => {
            "资源周期"
        }
        "银行" | "非银金融" | "房地产" => "大金融地产",
        "医药生物" => "医药生物",
        "公用事业" | "交通运输" | "建筑装饰" | "环保" | "综合" => "公用基建交运",
        _ => "其他",
    }
}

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
    /// `"clean"` | `"caution"` | `"trap_warning"`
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConsecutiveBoardStock {
    pub security_id: String,
    pub security_name: String,
    pub streak_days: usize,
    pub daily_ret: Option<f64>,
    pub amount_billion_cny: f64,
    pub concepts: Vec<String>,
    pub is_broken_today: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_one_word: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sw_industry: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_theme_code: Option<String>,
    /// `"news_peer"` | `"news_direct"` | `"peer_resonance"` | `"independent"`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_evidence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_evidence_detail: Option<String>,
    pub dev_10d: Option<f64>,
    pub dev_30d: Option<f64>,
    pub next_day_headroom_10d: Option<f64>,
    pub next_day_headroom_30d: Option<f64>,
    pub anomaly_status: String,
}

/// Purely factual clustering of non-ST consecutive-board stocks (`>=2` boards)
/// grouped by each stock's unique daily dynamic primary theme (zero double-counting).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DynamicThemeCluster {
    pub theme_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_code: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_independent: bool,
    pub count_2plus: usize,
    pub count_3plus: usize,
    pub share_2plus: f64,
    pub share_3plus: Option<f64>,
    pub max_streak: usize,
    pub safe_high_count: usize,
    pub one_word_count: usize,
    /// Total limit-up count of this theme board today (including 1st boards — shows full sector depth).
    pub board_limit_up_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_heat_score: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_ret: Option<f64>,
    pub total_amount_yi: f64,
    pub top_leaders: Vec<String>,
}

/// Purely factual aggregation of full-market non-ST consecutive-board stocks (`>=2` boards)
/// grouped by the 31 official Shenwan Level-1 industries into 7 fixed macro camps.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LadderCampSummary {
    pub camp_name: String,
    pub count_2plus: usize,
    pub count_3plus: usize,
    pub share_2plus: f64,
    pub share_3plus: Option<f64>,
    pub max_streak: usize,
    pub safe_high_count: usize,
    pub one_word_count: usize,
    pub total_amount_yi: f64,
    pub top_leaders: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BigLossStockItem {
    pub security_id: String,
    pub security_name: String,
    pub daily_ret: Option<f64>,
    pub intraday_drawdown: f64,
    pub open_ret: Option<f64>,
    pub amount_billion_cny: f64,
    pub touched_limit_up: bool,
    pub concepts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_evidence: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnomalyWatchItem {
    pub security_id: String,
    pub security_name: String,
    pub close: f64,
    pub daily_ret: Option<f64>,
    pub amount_billion_cny: f64,
    pub streak_days: usize,
    pub concepts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_theme: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_evidence: Option<String>,
    pub anomaly: StockAnomalyMonitor,
}

/// Full-market short-term sentiment cycle, money-making effect thermometer,
/// consecutive limit-up ladder, big-loss dump watch, and 10d/30d anomaly radar.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MarketSentiment {
    pub max_limit_up_streak: usize,
    pub first_board_count: usize,
    pub continuous_board_count: usize,
    pub broken_limit_up_count: usize,
    pub broken_board_rate: Option<f64>,
    pub big_loss_count: usize,
    pub prev_limit_up_count: usize,
    pub prev_limit_up_open_premium: Option<f64>,
    pub prev_limit_up_close_ret: Option<f64>,
    pub prev_limit_up_win_rate: Option<f64>,
    pub prev_continuous_count: usize,
    pub prev_continuous_close_ret: Option<f64>,
    pub prev_continuous_upgrade_rate: Option<f64>,
    pub first_to_second_rate: Option<f64>,
    pub broken_high_streak_avg_ret: Option<f64>,
    pub top30_amount_avg_ret: Option<f64>,
    pub top30_amount_win_rate: Option<f64>,
    pub sentiment_stage: String,
    pub sentiment_stage_reason: String,
    pub ladder_stocks: Vec<ConsecutiveBoardStock>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub theme_clusters: Vec<DynamicThemeCluster>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ladder_camps: Vec<LadderCampSummary>,
    pub broken_high_stocks: Vec<ConsecutiveBoardStock>,
    pub big_loss_stocks: Vec<BigLossStockItem>,
    pub anomaly_watch: Vec<AnomalyWatchItem>,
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
    pub heat: Option<BoardHeatBreakdown>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trap: Option<BoardTrapAnalysis>,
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

fn finite_mean(vals: &[f64]) -> Option<f64> {
    let mut s = 0.0;
    let mut n = 0usize;
    for &x in vals {
        if x.is_finite() {
            s += x;
            n += 1;
        }
    }
    if n == 0 { None } else { Some(s / (n as f64)) }
}

fn finite_median(vals: &[f64]) -> Option<f64> {
    let mut v: Vec<f64> = vals.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let m = v.len();
    Some(if m % 2 == 1 {
        v[m / 2]
    } else {
        0.5 * (v[m / 2 - 1] + v[m / 2])
    })
}

fn round6(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        let r = (v * 1_000_000.0).round() / 1_000_000.0;
        if r == 0.0 { 0.0 } else { r }
    }
}

fn round_opt(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite()).map(round6)
}

/// Minimum character distance between any occurrence of `a` and `b` in `text` (UTF-8 safe).
fn min_char_distance(text: &str, a: &str, b: &str) -> Option<usize> {
    if a.is_empty() || b.is_empty() {
        return None;
    }
    let pos_a: Vec<usize> = text
        .match_indices(a)
        .map(|(byte_idx, _)| text[..byte_idx].chars().count())
        .collect();
    if pos_a.is_empty() {
        return None;
    }
    let pos_b: Vec<usize> = text
        .match_indices(b)
        .map(|(byte_idx, _)| text[..byte_idx].chars().count())
        .collect();
    if pos_b.is_empty() {
        return None;
    }
    let mut best = usize::MAX;
    for &pa in &pos_a {
        for &pb in &pos_b {
            let d = pa.abs_diff(pb);
            if d < best {
                best = d;
            }
        }
    }
    (best < usize::MAX).then_some(best)
}

struct StockSnapshot {
    code: String,
    name: String,
    sw_industry: String,
    is_st: bool,
    close: f64,
    daily_ret: Option<f64>,
    open_ret: Option<f64>,
    intraday_drawdown: Option<f64>,
    excess_ret: Option<f64>,
    ret_3d: Option<f64>,
    ret_5d: Option<f64>,
    ret_20d: Option<f64>,
    above_ma20: Option<bool>,
    amount_cny: f64,
    amount_ratio_20d: Option<f64>,
    close_pos: Option<f64>,
    is_20d_high: Option<bool>,
    is_limit_up: bool,
    is_one_word_lu: bool,
    touched_limit_up_broken: bool,
    is_fade_stock: bool,
    is_big_loss: bool,
    streak_days: usize,
    prev_streak_days: usize,
    anomaly: StockAnomalyMonitor,
}

struct RawHeatMetrics {
    weighted_board_ret: Option<f64>,
    weighted_excess_ret: Option<f64>,
    excess_ret_5d: Option<f64>,
    down_day_alpha_5d: Option<f64>,
    amount_ratio_20d: Option<f64>,
    amount_ratio_3d_avg: Option<f64>,
    market_amount_share: f64,
    active_big_cap_count: usize,
    top3_ret_5d: Option<f64>,
    limit_up_strength: f64,
    streak_strength: f64,
    high_20d_amt_ratio: Option<f64>,
    core_close_pos: Option<f64>,
    high_pos_support_ratio: Option<f64>,
    big_loss_amt_ratio: f64,
    catalyst_raw: f64,
}

/// Cross-sectional percentile `[0.0, 100.0]` for continuous signed metrics (`None` preserved).
fn signed_percentiles(vals: &[Option<f64>]) -> Vec<Option<f64>> {
    let finite: Vec<f64> = vals
        .iter()
        .filter_map(|v| v.filter(|x| x.is_finite()))
        .collect();
    let n = finite.len();
    if n == 0 {
        return vec![None; vals.len()];
    }
    vals.iter()
        .map(|opt| {
            let x = (*opt).filter(|v| v.is_finite())?;
            if n == 1 {
                return Some(50.0);
            }
            let mut below = 0usize;
            let mut equal = 0usize;
            for &y in &finite {
                if y < x {
                    below += 1;
                } else if y == x {
                    equal += 1;
                }
            }
            let pct = ((below as f64) + 0.5 * (equal as f64)) / (n as f64) * 100.0;
            Some(pct.clamp(0.0, 100.0))
        })
        .collect()
}

/// Cross-sectional percentile for sparse non-negative event/intensity metrics:
/// `<= 0` maps strictly to `0.0`; positive observations map smoothly to `(15.0..=100.0]`.
fn sparse_positive_percentiles(vals: &[Option<f64>]) -> Vec<Option<f64>> {
    let positives: Vec<f64> = vals
        .iter()
        .filter_map(|v| v.filter(|x| x.is_finite() && *x > 0.0))
        .collect();
    let n_pos = positives.len();
    vals.iter()
        .map(|opt| {
            let x = (*opt).filter(|v| v.is_finite())?;
            if x <= 0.0 {
                return Some(0.0);
            }
            if n_pos <= 1 {
                return Some(80.0);
            }
            let mut below = 0usize;
            let mut equal = 0usize;
            for &y in &positives {
                if y < x {
                    below += 1;
                } else if y == x {
                    equal += 1;
                }
            }
            let rank_frac = ((below as f64) + 0.5 * (equal as f64)) / (n_pos as f64);
            Some((15.0 + 85.0 * rank_frac).clamp(0.0, 100.0))
        })
        .collect()
}

/// Weighted mean strictly over observed (`Some`) components without zero-filling missing values.
fn weighted_observed(parts: &[(Option<f64>, f64)], fallback: f64) -> f64 {
    let mut num = 0.0;
    let mut den = 0.0;
    for &(val, w) in parts {
        if let Some(x) = val.filter(|v| v.is_finite())
            && w > 0.0
        {
            num += x * w;
            den += w;
        }
    }
    if den > 0.0 {
        (num / den).clamp(0.0, 100.0)
    } else {
        fallback
    }
}

fn attach_heat_scores(snaps: &mut [BoardLinkageSnapshot], raw: &[RawHeatMetrics]) {
    if snaps.is_empty() || snaps.len() != raw.len() {
        return;
    }
    let p_w_ex = signed_percentiles(
        &raw.iter()
            .map(|r| r.weighted_excess_ret)
            .collect::<Vec<_>>(),
    );
    let p_ex_5d = signed_percentiles(&raw.iter().map(|r| r.excess_ret_5d).collect::<Vec<_>>());
    let p_dn_alpha =
        signed_percentiles(&raw.iter().map(|r| r.down_day_alpha_5d).collect::<Vec<_>>());

    let p_ar_3d = signed_percentiles(
        &raw.iter()
            .map(|r| r.amount_ratio_3d_avg)
            .collect::<Vec<_>>(),
    );
    let p_ar_20d = signed_percentiles(&raw.iter().map(|r| r.amount_ratio_20d).collect::<Vec<_>>());
    let p_share = signed_percentiles(
        &raw.iter()
            .map(|r| Some(r.market_amount_share))
            .collect::<Vec<_>>(),
    );
    let p_big_cap = sparse_positive_percentiles(
        &raw.iter()
            .map(|r| Some(r.active_big_cap_count as f64))
            .collect::<Vec<_>>(),
    );

    let p_top3_5d = signed_percentiles(&raw.iter().map(|r| r.top3_ret_5d).collect::<Vec<_>>());
    let p_lu = sparse_positive_percentiles(
        &raw.iter()
            .map(|r| Some(r.limit_up_strength))
            .collect::<Vec<_>>(),
    );
    let p_streak = sparse_positive_percentiles(
        &raw.iter()
            .map(|r| Some(r.streak_strength))
            .collect::<Vec<_>>(),
    );
    let p_h20 =
        sparse_positive_percentiles(&raw.iter().map(|r| r.high_20d_amt_ratio).collect::<Vec<_>>());

    let p_cpos = signed_percentiles(&raw.iter().map(|r| r.core_close_pos).collect::<Vec<_>>());
    let p_hsup = sparse_positive_percentiles(
        &raw.iter()
            .map(|r| r.high_pos_support_ratio)
            .collect::<Vec<_>>(),
    );

    let p_cat =
        sparse_positive_percentiles(&raw.iter().map(|r| Some(r.catalyst_raw)).collect::<Vec<_>>());

    for i in 0..snaps.len() {
        let r = &raw[i];
        let deviation_score = weighted_observed(
            &[(p_w_ex[i], 0.45), (p_ex_5d[i], 0.35), (p_dn_alpha[i], 0.20)],
            50.0,
        );
        let capital_score = weighted_observed(
            &[
                (p_ar_3d[i], 0.35),
                (p_ar_20d[i], 0.25),
                (p_share[i], 0.25),
                (p_big_cap[i], 0.15),
            ],
            50.0,
        );
        // Bounded 20% share inside leader_score (= 5% of total composite_score) prevents single-stock overfit
        // while acknowledging consecutive-board height alongside 5d trend and limit-up breadth.
        let leader_base = weighted_observed(
            &[
                (p_top3_5d[i], 0.35),
                (p_lu[i], 0.25),
                (p_streak[i], 0.20),
                (p_h20[i], 0.20),
            ],
            50.0,
        );
        let leader_score = (leader_base - 30.0 * r.big_loss_amt_ratio).clamp(0.0, 100.0);
        let resilience_score = weighted_observed(&[(p_cpos[i], 0.55), (p_hsup[i], 0.45)], 50.0);
        let catalyst_score = p_cat[i].unwrap_or(0.0);
        let composite_score = (0.25 * deviation_score
            + 0.25 * capital_score
            + 0.25 * leader_score
            + 0.15 * resilience_score
            + 0.10 * catalyst_score)
            .clamp(0.0, 100.0);

        snaps[i].heat = Some(BoardHeatBreakdown {
            composite_score: round6(composite_score),
            deviation_score: round6(deviation_score),
            capital_score: round6(capital_score),
            leader_score: round6(leader_score),
            resilience_score: round6(resilience_score),
            catalyst_score: round6(catalyst_score),
            weighted_board_ret: round_opt(r.weighted_board_ret),
            weighted_excess_ret: round_opt(r.weighted_excess_ret),
            excess_ret_5d: round_opt(r.excess_ret_5d),
            down_day_alpha_5d: round_opt(r.down_day_alpha_5d),
            amount_ratio_3d_avg: round_opt(r.amount_ratio_3d_avg),
            market_amount_share: round6(r.market_amount_share),
            active_big_cap_count: r.active_big_cap_count,
            top3_ret_5d: round_opt(r.top3_ret_5d),
            high_20d_amt_ratio: round_opt(r.high_20d_amt_ratio),
            core_close_pos: round_opt(r.core_close_pos),
            high_pos_support_ratio: round_opt(r.high_pos_support_ratio),
            big_loss_amt_ratio: round6(r.big_loss_amt_ratio),
        });
    }
}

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

    // 1. Compute stock-level snapshots on `market_session_date` & full-market MarketPulse.
    let mut stock_snaps: HashMap<String, StockSnapshot> = HashMap::with_capacity(securities.len());
    let mut all_rets: Vec<f64> = Vec::with_capacity(securities.len());
    let mut all_rets_5d: Vec<f64> = Vec::with_capacity(securities.len());
    let recent5_start = t0_pos.saturating_sub(4);
    let mut recent5_day_rets: Vec<(NaiveDate, Vec<f64>)> = open_days[recent5_start..=t0_pos]
        .iter()
        .map(|&d| (d, Vec::with_capacity(securities.len())))
        .collect();
    let mut up_count = 0usize;
    let mut down_count = 0usize;
    let mut flat_count = 0usize;
    let mut limit_up_approx_count = 0usize;
    let mut limit_down_approx_count = 0usize;
    let mut strong_5pct_count = 0usize;
    let mut weak_5pct_count = 0usize;
    let mut total_amount_cny = 0.0;

    for m in &securities {
        if m.list_date.is_some_and(|ld| ld > market_session_date)
            || m.delist_date.is_some_and(|dd| dd < market_session_date)
        {
            continue;
        }
        let Some(bars) = bars_by_sec.get(&m.code) else {
            continue;
        };
        // Collect recent 5-session equal-weight market daily returns (strictly PIT <= market_session_date).
        for (slot_idx, (d, bucket)) in recent5_day_rets.iter_mut().enumerate() {
            let pos = recent5_start + slot_idx;
            if pos > 0
                && let Some(b_now) = bars.get(d).filter(|b| b.is_traded())
                && let Some(c_now) = b_now.adj_close()
                && let Some(c_prev) = bars.get(&open_days[pos - 1]).and_then(|b| b.adj_close())
            {
                let r = (c_now / c_prev) - 1.0;
                if r.is_finite() && r > -0.5 && r < 2.0 {
                    bucket.push(r);
                }
            }
        }
        let Some(cur) = bars.get(&market_session_date) else {
            continue;
        };
        if !cur.is_traded() {
            continue;
        }
        let Some(ac_now) = cur.adj_close() else {
            continue;
        };
        let amt = if cur.amount.is_finite() && cur.amount > 0.0 {
            cur.amount
        } else {
            0.0
        };
        total_amount_cny += amt;

        let prev_ac = if t0_pos > 0 {
            bars.get(&open_days[t0_pos - 1]).and_then(|b| b.adj_close())
        } else {
            None
        };
        let daily_ret = prev_ac
            .map(|c0| (ac_now / c0) - 1.0)
            .filter(|r| r.is_finite() && *r > -0.5 && *r < 2.0);
        let ret_k = |k: usize| -> Option<f64> {
            if t0_pos < k {
                return None;
            }
            let base = bars.get(&open_days[t0_pos - k])?.adj_close()?;
            let r = (ac_now / base) - 1.0;
            if r.is_finite() { Some(r) } else { None }
        };
        let ret_3d = ret_k(3);
        let ret_5d = ret_k(5);
        let ret_20d = ret_k(20);
        if let Some(r5) = ret_5d {
            all_rets_5d.push(r5);
        }

        // 20-day amount ratio, MA20 position & 20-day closing-high breakout check
        let start = t0_pos.saturating_sub(20);
        let mut hist_amt = Vec::with_capacity(20);
        let mut hist_max_ac = 0.0_f64;
        let mut hist_ac_cnt = 0usize;
        let mut ma20_sum = ac_now;
        let mut ma20_cnt = 1usize;
        for &d in &open_days[start..t0_pos] {
            if let Some(b) = bars.get(&d)
                && b.is_traded()
            {
                if b.amount.is_finite() && b.amount > 0.0 {
                    hist_amt.push(b.amount);
                }
                if let Some(ac) = b.adj_close() {
                    if ac > hist_max_ac {
                        hist_max_ac = ac;
                    }
                    hist_ac_cnt += 1;
                    ma20_sum += ac;
                    ma20_cnt += 1;
                }
            }
        }
        let amount_ratio_20d = if hist_amt.len() >= 10 {
            finite_median(&hist_amt)
                .filter(|&med| med > 0.0)
                .map(|med| amt / med)
        } else {
            None
        };
        let is_20d_high = if hist_ac_cnt >= 10 && hist_max_ac > 0.0 {
            Some(ac_now >= 0.99 * hist_max_ac)
        } else {
            None
        };
        let above_ma20 = if ma20_cnt >= 12 {
            Some(ac_now >= (ma20_sum / (ma20_cnt as f64)))
        } else {
            None
        };
        let close_pos = if cur.high.is_finite() && cur.low.is_finite() && cur.close.is_finite() {
            if cur.high > cur.low {
                Some(((cur.close - cur.low) / (cur.high - cur.low)).clamp(0.0, 1.0))
            } else {
                daily_ret.map(|r| {
                    if r > 0.001 {
                        1.0
                    } else if r < -0.001 {
                        0.0
                    } else {
                        0.5
                    }
                })
            }
        } else {
            None
        };

        let is_st = m.name.contains("ST");
        let lim_th = approx_limit_threshold(&m.code, &m.name);
        let open_ret = prev_ac
            .zip(cur.adj_open())
            .map(|(c0, o1)| (o1 / c0) - 1.0)
            .filter(|r| r.is_finite() && *r > -0.5 && *r < 2.0);
        let intraday_drawdown = if cur.high.is_finite() && cur.high > 0.0 && cur.close.is_finite() {
            Some(((cur.close / cur.high) - 1.0).min(0.0))
        } else {
            None
        };
        let mut is_lu = false;
        let touched_limit_up = prev_ac.is_some_and(|c0| {
            cur.high.is_finite()
                && cur.high > 0.0
                && cur.adj_factor.is_finite()
                && cur.adj_factor > 0.0
                && ((cur.high * cur.adj_factor / c0) - 1.0) >= lim_th
        });
        if let Some(r) = daily_ret {
            all_rets.push(r);
            if r > 0.0001 {
                up_count += 1;
            } else if r < -0.0001 {
                down_count += 1;
            } else {
                flat_count += 1;
            }
            if r >= lim_th {
                is_lu = true;
                limit_up_approx_count += 1;
            } else if r <= -lim_th {
                limit_down_approx_count += 1;
            }
            if r >= 0.05 {
                strong_5pct_count += 1;
            } else if r <= -0.05 {
                weak_5pct_count += 1;
            }
        }
        let touched_limit_up_broken = touched_limit_up && !is_lu;
        let is_one_word_lu = is_lu
            && !is_st
            && prev_ac.is_some_and(|c0| {
                open_ret.is_some_and(|o| o >= lim_th - 0.005)
                    && cur.low.is_finite()
                    && cur.low > 0.0
                    && cur.adj_factor.is_finite()
                    && cur.adj_factor > 0.0
                    && ((cur.low * cur.adj_factor / c0) - 1.0) >= lim_th - 0.015
            });
        let is_fade_stock = touched_limit_up_broken
            || intraday_drawdown.is_some_and(|dd| dd <= -0.04)
            || (open_ret.is_some_and(|o| o >= 0.03) && cur.close < cur.open);
        let is_big_loss = daily_ret.is_some_and(|r| r <= -0.07)
            || intraday_drawdown.is_some_and(|dd| dd <= -0.07)
            || (open_ret.is_some_and(|o| o >= 0.03) && daily_ret.is_some_and(|r| r <= -0.03))
            || (touched_limit_up_broken && intraday_drawdown.is_some_and(|dd| dd <= -0.045));

        // Consecutive limit-up streak today & ending yesterday (for ladder & promotion rate)
        let count_streak_at = |end_pos: usize| -> usize {
            let mut st = 0usize;
            let mut p = end_pos;
            while p > 0 {
                let cur_b = bars.get(&open_days[p]).filter(|b| b.is_traded());
                let prev_b = bars.get(&open_days[p - 1]);
                let hit = match (
                    cur_b.and_then(|b| b.adj_close()),
                    prev_b.and_then(|b| b.adj_close()),
                ) {
                    (Some(c1), Some(c0)) => ((c1 / c0) - 1.0) >= lim_th,
                    _ => false,
                };
                if hit {
                    st += 1;
                    p -= 1;
                } else {
                    break;
                }
            }
            st
        };
        let streak_days = if is_lu { count_streak_at(t0_pos) } else { 0 };
        let prev_streak_days = if t0_pos > 0 {
            count_streak_at(t0_pos - 1)
        } else {
            0
        };

        // Official 10-day (+100%) / 30-day (+200%) severe abnormal fluctuation monitor
        let (bench_code, _) = benchmark_for_stock(&m.code);
        let b_map = index_bars.get(bench_code);
        let stock_at = |k: usize| -> Option<f64> {
            if t0_pos < k {
                return None;
            }
            bars.get(&open_days[t0_pos - k])?.adj_close()
        };
        let bench_at = |k: usize| -> Option<f64> {
            if t0_pos < k {
                return None;
            }
            b_map?.get(&open_days[t0_pos - k])?.valid_close()
        };
        let anomaly = compute_stock_anomaly(
            &m.code,
            &m.name,
            ac_now,
            stock_at(9),
            stock_at(10),
            stock_at(29),
            stock_at(30),
            bench_at(0),
            bench_at(9),
            bench_at(10),
            bench_at(29),
            bench_at(30),
        );

        stock_snaps.insert(
            m.code.clone(),
            StockSnapshot {
                code: m.code.clone(),
                name: m.name.clone(),
                sw_industry: m.industry.clone(),
                is_st,
                close: round6(cur.close),
                daily_ret,
                open_ret,
                intraday_drawdown,
                excess_ret: None,
                ret_3d,
                ret_5d,
                ret_20d,
                above_ma20,
                amount_cny: amt,
                amount_ratio_20d,
                close_pos,
                is_20d_high,
                is_limit_up: is_lu,
                is_one_word_lu,
                touched_limit_up_broken,
                is_fade_stock,
                is_big_loss,
                streak_days,
                prev_streak_days,
                anomaly,
            },
        );
    }

    let eq_mean = finite_mean(&all_rets);
    let med_ret = finite_median(&all_rets);
    let eq_mean_5d = finite_mean(&all_rets_5d);
    let bench_day_rets: HashMap<NaiveDate, f64> = recent5_day_rets
        .into_iter()
        .filter_map(|(d, vals)| finite_mean(&vals).map(|m| (d, m)))
        .collect();
    if let Some(bm) = eq_mean {
        for snap in stock_snaps.values_mut() {
            snap.excess_ret = snap.daily_ret.map(|r| r - bm);
        }
    }

    // Major broad-market index quotes
    let major_specs = [
        ("000001.SH", "上证指数"),
        ("000300.SH", "沪深300"),
        ("399006.SZ", "创业板指"),
        ("000688.SH", "科创50"),
        ("000852.SH", "中证1000"),
        ("000985.CSI", "中证全指"),
    ];
    let mut major_indices = Vec::new();
    let mut csi_all_ret = eq_mean;
    for (code, name) in major_specs {
        if let Some(imap) = index_bars.get(code)
            && let Some(cur) = imap.get(&market_session_date)
            && let Some(c1) = cur.valid_close()
        {
            let dret = if t0_pos > 0 {
                imap.get(&open_days[t0_pos - 1])
                    .and_then(|p| p.valid_close())
                    .map(|c0| (c1 / c0) - 1.0)
            } else {
                None
            };
            if code == "000985.CSI" && dret.is_some() {
                csi_all_ret = dret;
            }
            major_indices.push(MajorIndexQuote {
                code: code.into(),
                name: name.into(),
                close: round6(c1),
                daily_ret: round_opt(dret),
                amount_billion_cny: if cur.amount.is_finite() && cur.amount > 0.0 {
                    Some(round6(cur.amount / 1e8))
                } else {
                    None
                },
            });
        }
    }

    let market_pulse = MarketPulse {
        traded_stocks: stock_snaps.len(),
        up_count,
        down_count,
        flat_count,
        limit_up_approx_count,
        limit_down_approx_count,
        strong_5pct_count,
        weak_5pct_count,
        equal_weight_mean_ret: round_opt(eq_mean),
        median_ret: round_opt(med_ret),
        total_amount_billion_cny: round6(total_amount_cny / 1e8),
        major_indices,
    };

    // 2. Build Shenwan 31 official industry board definitions & keyword indices.
    let mut sw_boards = Vec::new();
    let mut sw_kw_map: HashMap<String, Vec<String>> = HashMap::new();
    for (idx_code, ind_name, kws) in official_sw_industry_specs() {
        let members: Vec<ConceptMemberInfo> = securities
            .iter()
            .filter(|m| m.industry == ind_name)
            .map(|m| ConceptMemberInfo {
                code: m.code.clone(),
                name: m.name.clone(),
                is_core: false,
                weight: 1,
                assoc_desc: format!("申万一级行业: {ind_name}"),
            })
            .collect();
        if !members.is_empty() {
            sw_kw_map.insert(
                idx_code.to_string(),
                kws.iter().map(|s| (*s).to_string()).collect(),
            );
            sw_boards.push(ConceptBoardDef {
                board_code: idx_code.into(),
                board_name: ind_name.into(),
                track: SectorTrack::SwIndustry,
                members,
                official_index_code: Some(idx_code.into()),
            });
        }
    }

    let cls_index = BoardKeywordIndex::build(cls_boards, None);
    // Map each stock -> its CLS concept memberships `(b_idx, is_core, member_count)` for O(1) lookup
    // during Tier-1 news co-occurrence scanning and Tier-2 peer-resonance dynamic theme attribution.
    let mut stock_cls_memberships: HashMap<String, Vec<(usize, bool, usize)>> = HashMap::new();
    for (b_idx, b) in cls_index.boards.iter().enumerate() {
        let mcnt = b.members.len();
        for m in &b.members {
            stock_cls_memberships
                .entry(m.code.clone())
                .or_default()
                .push((b_idx, m.is_core, mcnt));
        }
    }
    let cls_code_to_idx: HashMap<String, usize> = cls_index
        .boards
        .iter()
        .enumerate()
        .map(|(i, b)| (b.board_code.clone(), i))
        .collect();
    let sw_index = BoardKeywordIndex::build(sw_boards, Some(&sw_kw_map));
    let entity_index = EntityIndex::build(securities);

    // 3. Scan strictly PIT news (`prev_close_start <= published_at <= as_of`), split daytime vs evening!
    let mut cls_news_map: HashMap<usize, Vec<BoardNewsItem>> = HashMap::new();
    let mut sw_news_map: HashMap<usize, Vec<BoardNewsItem>> = HashMap::new();
    // (board_code, security_id) -> (best_relevance_score, matched_news_title)
    let mut stock_relevance_map: HashMap<(String, String), (f64, String)> = HashMap::new();
    // Tier-1 Dynamic Attribution: (security_id, board_code) -> (co_occurrence_score, best_title)
    let mut stock_board_news_co: HashMap<(String, String), (f64, String)> = HashMap::new();
    let mut mentioned_stocks_today: BTreeSet<String> = BTreeSet::new();
    let mut daytime_news_total = 0usize;
    let mut evening_news_total = 0usize;
    let mut total_news_scanned = 0usize;

    for art in articles {
        if art.published_at < prev_close_start || art.published_at > as_of {
            continue;
        }
        total_news_scanned += 1;
        let is_evening = art.published_at >= market_close_cutoff;
        if is_evening {
            evening_news_total += 1;
        } else {
            daytime_news_total += 1;
        }
        let phase = if is_evening {
            "evening_after_close"
        } else {
            "daytime_catalyst"
        };
        let is_b = art.level.eq_ignore_ascii_case("B") || art.level.eq_ignore_ascii_case("A");
        let level_norm = if is_b { "B" } else { "C" };
        let scan_text = if is_b {
            format!(
                "{}\n{}",
                art.title,
                art.content.chars().take(280).collect::<String>()
            )
        } else {
            art.title.clone()
        };
        let pub_sh = art
            .published_at
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        let combined_sec = format!(
            "{}\n{}",
            art.title,
            art.content.chars().take(600).collect::<String>()
        );
        let sec_hits_pairs: Vec<(String, String)> = entity_index
            .match_text(&combined_sec, market_session_date)
            .into_iter()
            .map(|(si, _)| {
                let m = entity_index.meta(si);
                mentioned_stocks_today.insert(m.code.clone());
                (m.code.clone(), m.name.clone())
            })
            .collect();
        let sec_hits: Vec<String> = sec_hits_pairs
            .iter()
            .take(6)
            .map(|(code, name)| format!("{name}({code})"))
            .collect();

        let title_trim: String = art.title.trim().chars().take(160).collect();
        let content_trim: String = art.content.trim().chars().take(320).collect();
        let cat_quality = classify_news_catalyst_quality(&title_trim, &content_trim, level_norm);

        // Record Tier-1 direct news co-occurrence (`stock + member_board` in title or <=24 chars apart).
        // Excludes risk/denial notices so denial announcements don't forge positive theme links.
        if !sec_hits_pairs.is_empty() && cat_quality != "risk" {
            let cls_hits_full = cls_index.match_text(&combined_sec);
            if !cls_hits_full.is_empty() {
                for (code, name) in &sec_hits_pairs {
                    let Some(mems) = stock_cls_memberships.get(code) else {
                        continue;
                    };
                    for (b_idx, kw) in &cls_hits_full {
                        if !mems.iter().any(|(idx, _, _)| idx == b_idx) {
                            continue;
                        }
                        let b_def = &cls_index.boards[*b_idx];
                        let in_title = title_trim.contains(name.as_str())
                            && (title_trim.contains(kw.as_str())
                                || title_trim.contains(b_def.board_name.as_str()));
                        let delta = if in_title {
                            3.0
                        } else {
                            let d_kw = min_char_distance(&combined_sec, name, kw);
                            let d_bn = min_char_distance(&combined_sec, name, &b_def.board_name);
                            let min_d = match (d_kw, d_bn) {
                                (Some(a), Some(b)) => Some(a.min(b)),
                                (Some(a), None) => Some(a),
                                (None, Some(b)) => Some(b),
                                (None, None) => None,
                            };
                            if min_d.is_some_and(|d| d <= 24) {
                                1.8
                            } else {
                                0.0
                            }
                        };
                        if delta > 0.0 {
                            let key = (code.clone(), b_def.board_code.clone());
                            let entry = stock_board_news_co
                                .entry(key)
                                .or_insert_with(|| (0.0, title_trim.clone()));
                            entry.0 += delta;
                            if in_title {
                                entry.1 = title_trim.clone();
                            }
                        }
                    }
                }
            }
        }

        let cls_hits = cls_index.match_text(&scan_text);
        let mut exact_cls_boards = BTreeSet::new();
        if !cls_hits.is_empty() && cls_hits.len() <= 6 {
            for (b_idx, kw) in cls_hits {
                exact_cls_boards.insert(b_idx);
                cls_news_map.entry(b_idx).or_default().push(BoardNewsItem {
                    public_id: art.public_id.clone(),
                    published_at: art.published_at,
                    published_at_shanghai: pub_sh.clone(),
                    session_phase: phase.into(),
                    level: level_norm.into(),
                    primary_topic: art.primary_topic.clone(),
                    matched_keyword: kw,
                    title: title_trim.clone(),
                    content_excerpt: content_trim.clone(),
                    mentioned_stocks: sec_hits.clone(),
                    match_method: Some("exact_rule".into()),
                    match_score: None,
                    catalyst_quality: Some(cat_quality.into()),
                });
            }
        }
        // Merge pre-computed async CDC RAG semantic enrichments (0ms sync RAG overhead!).
        if let Some(enr) = enrichments.get(&art.public_id) {
            for tl in &enr.theme_links {
                if tl.match_method != MatchMethod::RagHybridRerank {
                    continue;
                }
                if let Some(&b_idx) = cls_code_to_idx.get(&tl.board_code)
                    && !exact_cls_boards.contains(&b_idx)
                {
                    cls_news_map.entry(b_idx).or_default().push(BoardNewsItem {
                        public_id: art.public_id.clone(),
                        published_at: art.published_at,
                        published_at_shanghai: pub_sh.clone(),
                        session_phase: phase.into(),
                        level: level_norm.into(),
                        primary_topic: art.primary_topic.clone(),
                        matched_keyword: tl.matched_evidence.clone(),
                        title: title_trim.clone(),
                        content_excerpt: content_trim.clone(),
                        mentioned_stocks: sec_hits.clone(),
                        match_method: Some("rag_hybrid_rerank".into()),
                        match_score: round_opt(tl.relevance_score),
                        catalyst_quality: Some(cat_quality.into()),
                    });
                }
            }
            for sl in &enr.stock_links {
                if let Some(score) = sl.relevance_score.filter(|s| s.is_finite()) {
                    let key = (sl.board_code.clone(), sl.security_id.clone());
                    let replace = stock_relevance_map
                        .get(&key)
                        .is_none_or(|(prev, _)| score > *prev);
                    if replace {
                        stock_relevance_map.insert(key, (round6(score), title_trim.clone()));
                    }
                }
            }
        }
        let sw_hits = sw_index.match_text(&scan_text);
        if !sw_hits.is_empty() && sw_hits.len() <= 5 {
            for (b_idx, kw) in sw_hits {
                sw_news_map.entry(b_idx).or_default().push(BoardNewsItem {
                    public_id: art.public_id.clone(),
                    published_at: art.published_at,
                    published_at_shanghai: pub_sh.clone(),
                    session_phase: phase.into(),
                    level: level_norm.into(),
                    primary_topic: art.primary_topic.clone(),
                    matched_keyword: kw,
                    title: title_trim.clone(),
                    content_excerpt: content_trim.clone(),
                    mentioned_stocks: sec_hits.clone(),
                    match_method: Some("exact_rule".into()),
                    match_score: None,
                    catalyst_quality: Some(cat_quality.into()),
                });
            }
        }
    }

    // 4. Score & build complete linkage snapshots for every board in both tracks.
    let build_board_snaps = |b_index: &BoardKeywordIndex,
                             news_map: &HashMap<usize, Vec<BoardNewsItem>>,
                             bench_ret: Option<f64>|
     -> Vec<BoardLinkageSnapshot> {
        let mut out = Vec::with_capacity(b_index.boards.len());
        let mut raw_heat = Vec::with_capacity(b_index.boards.len());
        for (b_idx, b) in b_index.boards.iter().enumerate() {
            let mut active_mems: Vec<(&ConceptMemberInfo, &StockSnapshot)> = Vec::new();
            let mut sum_ret = 0.0;
            let mut cnt_ret = 0usize;
            let mut sum_3d = 0.0;
            let mut cnt_3d = 0usize;
            let mut sum_5d = 0.0;
            let mut cnt_5d = 0usize;
            let mut sum_20d = 0.0;
            let mut cnt_20d = 0usize;
            let mut above_ma20_n = 0usize;
            let mut ma20_obs_n = 0usize;
            let mut up_n = 0usize;
            let mut lu_n = 0usize;
            let mut lu_non_st_n = 0usize;
            let mut one_word_lu_n = 0usize;
            let mut cont_lu_non_st_n = 0usize;
            let mut max_streak_in_board = 0usize;
            let mut lu_amts_yi: Vec<f64> = Vec::new();
            let mut traded_lu_amts_yi: Vec<f64> = Vec::new();
            let mut broken_lu_n = 0usize;
            let mut s5_n = 0usize;
            let mut amt_sum = 0.0;
            let mut active_big_cap_count = 0usize;
            let mut high_20d_amt = 0.0;
            let mut high_20d_obs_amt = 0.0;
            let mut high_pos_sup_amt = 0.0;
            let mut fade_amt = 0.0;
            let mut big_loss_amt = 0.0;

            for m in &b.members {
                let Some(st) = stock_snaps.get(&m.code) else {
                    continue;
                };
                amt_sum += st.amount_cny;
                if let Some(r) = st.daily_ret {
                    sum_ret += r;
                    cnt_ret += 1;
                    if r > 0.0001 {
                        up_n += 1;
                    }
                    if r >= 0.05 {
                        s5_n += 1;
                    }
                }
                if st.is_limit_up {
                    lu_n += 1;
                    if !st.is_st {
                        lu_non_st_n += 1;
                        lu_amts_yi.push(st.amount_cny / 1e8);
                        if st.is_one_word_lu {
                            one_word_lu_n += 1;
                        } else {
                            traded_lu_amts_yi.push(st.amount_cny / 1e8);
                        }
                        if st.streak_days >= 2 {
                            cont_lu_non_st_n += 1;
                        }
                        if st.streak_days > max_streak_in_board {
                            max_streak_in_board = st.streak_days;
                        }
                    }
                } else if !st.is_st && st.touched_limit_up_broken {
                    broken_lu_n += 1;
                }
                if st.amount_cny >= 2_000_000_000.0
                    && (st.daily_ret.is_some_and(|r| r > -0.02)
                        || st.close_pos.is_some_and(|p| p >= 0.50))
                {
                    active_big_cap_count += 1;
                }
                if let Some(is_h20) = st.is_20d_high {
                    high_20d_obs_amt += st.amount_cny;
                    if is_h20 {
                        high_20d_amt += st.amount_cny;
                    }
                }
                if let Some(ab) = st.above_ma20 {
                    ma20_obs_n += 1;
                    if ab {
                        above_ma20_n += 1;
                    }
                }
                if st.ret_5d.is_some_and(|r5| r5 >= 0.10)
                    && st.amount_ratio_20d.is_some_and(|ar| ar >= 1.2)
                    && (st.close_pos.is_some_and(|p| p >= 0.45)
                        || st.daily_ret.is_some_and(|r| r >= -0.03))
                {
                    high_pos_sup_amt += st.amount_cny;
                }
                if st.is_fade_stock {
                    fade_amt += st.amount_cny;
                }
                if st.is_big_loss {
                    big_loss_amt += st.amount_cny;
                }
                if let Some(r3) = st.ret_3d {
                    sum_3d += r3;
                    cnt_3d += 1;
                }
                if let Some(r5) = st.ret_5d {
                    sum_5d += r5;
                    cnt_5d += 1;
                }
                if let Some(r20) = st.ret_20d {
                    sum_20d += r20;
                    cnt_20d += 1;
                }
                active_mems.push((m, st));
            }
            if active_mems.len() < 3 {
                continue;
            }

            // Capped turnover-weighted board metrics (single-stock weight capped at 25% when >= 6 members
            // to avoid one cross-concept monster stock hijacking an unrelated small concept).
            let cap_w = if active_mems.len() >= 6 && amt_sum > 0.0 {
                0.25 * amt_sum
            } else {
                f64::INFINITY
            };
            let mut w_ret_num = 0.0;
            let mut w_ret_den = 0.0;
            let mut w_5d_num = 0.0;
            let mut w_5d_den = 0.0;
            let mut w_cpos_num = 0.0;
            let mut w_cpos_den = 0.0;
            for (_, st) in &active_mems {
                if st.amount_cny <= 0.0 {
                    continue;
                }
                let w = st.amount_cny.min(cap_w);
                if let Some(r) = st.daily_ret {
                    w_ret_num += w * r;
                    w_ret_den += w;
                }
                if let Some(r5) = st.ret_5d {
                    w_5d_num += w * r5;
                    w_5d_den += w;
                }
                if let Some(cp) = st.close_pos {
                    w_cpos_num += w * cp;
                    w_cpos_den += w;
                }
            }
            let weighted_board_ret = if w_ret_den > 0.0 {
                Some(w_ret_num / w_ret_den)
            } else {
                None
            };
            let weighted_ret_5d = if w_5d_den > 0.0 {
                Some(w_5d_num / w_5d_den)
            } else {
                None
            };
            let core_close_pos = if w_cpos_den > 0.0 {
                Some((w_cpos_num / w_cpos_den).clamp(0.0, 1.0))
            } else {
                None
            };

            // Use official index return & amount ratio if available (SW 31 industries), else constituent mean.
            let mut board_ret = if cnt_ret > 0 {
                Some(sum_ret / (cnt_ret as f64))
            } else {
                None
            };
            let mut pre_ret_3d = if cnt_3d > 0 {
                Some(sum_3d / (cnt_3d as f64))
            } else {
                None
            };
            let mut pre_ret_5d = if cnt_5d > 0 {
                Some(sum_5d / (cnt_5d as f64))
            } else {
                None
            };
            let mut board_amt_ratio = None;
            let mut amount_ratio_3d_avg = None;

            if let Some(idx_code) = b.official_index_code.as_deref()
                && let Some(imap) = index_bars.get(idx_code)
                && let Some(cur) = imap.get(&market_session_date)
                && let Some(c1) = cur.valid_close()
            {
                if t0_pos > 0
                    && let Some(c0) = imap
                        .get(&open_days[t0_pos - 1])
                        .and_then(|p| p.valid_close())
                {
                    board_ret = Some((c1 / c0) - 1.0);
                }
                if t0_pos >= 3
                    && let Some(c3) = imap
                        .get(&open_days[t0_pos - 3])
                        .and_then(|p| p.valid_close())
                {
                    pre_ret_3d = Some((c1 / c3) - 1.0);
                }
                if t0_pos >= 5
                    && let Some(c5) = imap
                        .get(&open_days[t0_pos - 5])
                        .and_then(|p| p.valid_close())
                {
                    pre_ret_5d = Some((c1 / c5) - 1.0);
                }
                let start = t0_pos.saturating_sub(20);
                let hist: Vec<f64> = open_days[start..t0_pos]
                    .iter()
                    .filter_map(|d| {
                        imap.get(d)
                            .map(|x| x.amount)
                            .filter(|&a| a.is_finite() && a > 0.0)
                    })
                    .collect();
                if hist.len() >= 10
                    && cur.amount.is_finite()
                    && cur.amount > 0.0
                    && let Some(med) = finite_median(&hist)
                    && med > 0.0
                {
                    board_amt_ratio = Some(cur.amount / med);
                    let mut r3 = vec![cur.amount / med];
                    for &prev_a in hist.iter().rev().take(2) {
                        r3.push(prev_a / med);
                    }
                    amount_ratio_3d_avg = finite_mean(&r3);
                }
            } else {
                // Compute 20d constituent total amount ratio & 3d sustained volume ratio for CLS concepts.
                let start = t0_pos.saturating_sub(20);
                let mut hist_totals = Vec::with_capacity(20);
                for &d in &open_days[start..t0_pos] {
                    let mut day_sum = 0.0;
                    for m in &b.members {
                        if let Some(bar) = bars_by_sec.get(&m.code).and_then(|mp| mp.get(&d))
                            && bar.is_traded()
                            && bar.amount.is_finite()
                            && bar.amount > 0.0
                        {
                            day_sum += bar.amount;
                        }
                    }
                    if day_sum > 0.0 {
                        hist_totals.push(day_sum);
                    }
                }
                if hist_totals.len() >= 10
                    && amt_sum > 0.0
                    && let Some(med) = finite_median(&hist_totals)
                    && med > 0.0
                {
                    board_amt_ratio = Some(amt_sum / med);
                    let mut r3 = vec![amt_sum / med];
                    for &prev_a in hist_totals.iter().rev().take(2) {
                        r3.push(prev_a / med);
                    }
                    amount_ratio_3d_avg = finite_mean(&r3);
                }
            }

            // Down-market resilience alpha over recent 5 sessions (`bench_ret < -0.2%`).
            let mut down_alphas = Vec::new();
            for pos in recent5_start..=t0_pos {
                let d = open_days[pos];
                let Some(&bm_d) = bench_day_rets.get(&d) else {
                    continue;
                };
                if bm_d >= -0.002 || pos == 0 {
                    continue;
                }
                let prev_d = open_days[pos - 1];
                let mut day_rows: Vec<(f64, f64)> = Vec::new();
                let mut day_amt = 0.0;
                for m in &b.members {
                    if let Some(mp) = bars_by_sec.get(&m.code)
                        && let Some(b_now) = mp.get(&d).filter(|x| x.is_traded())
                        && let Some(c_now) = b_now.adj_close()
                        && let Some(c_prev) = mp.get(&prev_d).and_then(|x| x.adj_close())
                        && b_now.amount.is_finite()
                        && b_now.amount > 0.0
                    {
                        let r = (c_now / c_prev) - 1.0;
                        if r.is_finite() && r > -0.5 && r < 2.0 {
                            day_amt += b_now.amount;
                            day_rows.push((b_now.amount, r));
                        }
                    }
                }
                if day_rows.len() >= 3 && day_amt > 0.0 {
                    let cap_d = if day_rows.len() >= 6 {
                        0.25 * day_amt
                    } else {
                        f64::INFINITY
                    };
                    let mut num = 0.0;
                    let mut den = 0.0;
                    for (a, r) in day_rows {
                        let w = a.min(cap_d);
                        num += w * r;
                        den += w;
                    }
                    if den > 0.0 {
                        down_alphas.push((num / den) - bm_d);
                    }
                }
            }
            let down_day_alpha_5d = finite_mean(&down_alphas);

            let excess_ret = board_ret.zip(bench_ret).map(|(r, bm)| r - bm);
            let weighted_excess_ret = weighted_board_ret.zip(bench_ret).map(|(r, bm)| r - bm);
            let excess_ret_5d = weighted_ret_5d
                .or(pre_ret_5d)
                .zip(eq_mean_5d)
                .map(|(r5, bm5)| r5 - bm5);
            let market_amount_share = if total_amount_cny > 0.0 {
                (amt_sum / total_amount_cny).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let high_20d_amt_ratio = if high_20d_obs_amt > 0.0 {
                Some((high_20d_amt / high_20d_obs_amt).clamp(0.0, 1.0))
            } else {
                None
            };
            let high_pos_support_ratio = if cnt_5d * 2 >= active_mems.len() && amt_sum > 0.0 {
                Some((high_pos_sup_amt / amt_sum).clamp(0.0, 1.0))
            } else {
                None
            };
            let big_loss_amt_ratio = if amt_sum > 0.0 {
                (big_loss_amt / amt_sum).clamp(0.0, 1.0)
            } else {
                0.0
            };

            let mut r5_vals: Vec<f64> =
                active_mems.iter().filter_map(|(_, st)| st.ret_5d).collect();
            r5_vals.sort_by(|a, c| c.total_cmp(a));
            let top3_ret_5d = finite_mean(&r5_vals[..r5_vals.len().min(3)]);
            let limit_up_strength = (lu_n as f64) + 0.25 * (s5_n as f64);
            let streak_strength = if max_streak_in_board >= 2 {
                ((max_streak_in_board - 1) as f64) * 1.5 + (cont_lu_non_st_n as f64) * 0.75
            } else {
                0.0
            };

            let up_ratio = if cnt_ret > 0 {
                Some((up_n as f64) / (cnt_ret as f64))
            } else {
                None
            };

            let mut news_list = news_map.get(&b_idx).cloned().unwrap_or_default();
            let daytime_news_count = news_list
                .iter()
                .filter(|n| n.session_phase == "daytime_catalyst")
                .count();
            let daytime_b_count = news_list
                .iter()
                .filter(|n| n.session_phase == "daytime_catalyst" && n.level == "B")
                .count();
            let evening_news_count = news_list
                .iter()
                .filter(|n| n.session_phase == "evening_after_close")
                .count();
            let evening_b_count = news_list
                .iter()
                .filter(|n| n.session_phase == "evening_after_close" && n.level == "B")
                .count();
            let catalyst_raw: f64 = news_list
                .iter()
                .filter(|n| !is_recap_or_digest_title(&n.title))
                .map(|n| if n.level == "B" { 2.0 } else { 1.0 })
                .sum();

            // Sort latest news: real catalyst news before ex-post recaps ("涨停分析/复盘/收评"),
            // then evening first, then B-level first, then latest published_at.
            news_list.sort_by(|a, b| {
                let ra = usize::from(is_recap_or_digest_title(&a.title));
                let rb = usize::from(is_recap_or_digest_title(&b.title));
                let pa = usize::from(a.session_phase != "evening_after_close");
                let pb = usize::from(b.session_phase != "evening_after_close");
                let la = usize::from(a.level != "B");
                let lb = usize::from(b.level != "B");
                ra.cmp(&rb)
                    .then_with(|| pa.cmp(&pb))
                    .then_with(|| la.cmp(&lb))
                    .then_with(|| b.published_at.cmp(&a.published_at))
            });
            news_list.truncate(10);

            // Rank stocks inside this board by daily_ret descending.
            active_mems.sort_by(|a, b| {
                b.1.daily_ret
                    .unwrap_or(-99.0)
                    .total_cmp(&a.1.daily_ret.unwrap_or(-99.0))
                    .then_with(|| b.1.amount_cny.total_cmp(&a.1.amount_cny))
            });
            let to_rank_row = |rank: usize, m: &ConceptMemberInfo, st: &StockSnapshot| {
                let rel = stock_relevance_map.get(&(b.board_code.clone(), st.code.clone()));
                let anom_active = st.anomaly.status != "safe";
                BoardStockRankRow {
                    rank,
                    security_id: st.code.clone(),
                    security_name: st.name.clone(),
                    is_core: m.is_core,
                    close: st.close,
                    daily_ret: round_opt(st.daily_ret),
                    excess_ret: round_opt(st.excess_ret),
                    ret_3d: round_opt(st.ret_3d),
                    ret_5d: round_opt(st.ret_5d),
                    amount_billion_cny: round6(st.amount_cny / 1e8),
                    amount_ratio_20d: round_opt(st.amount_ratio_20d),
                    is_limit_up_approx: st.is_limit_up,
                    news_mentioned_today: mentioned_stocks_today.contains(&st.code),
                    assoc_desc: m.assoc_desc.clone(),
                    news_relevance_score: rel.map(|(s, _)| *s),
                    matched_news_title: rel.map(|(_, t)| t.clone()),
                    streak_days: (st.streak_days >= 2).then_some(st.streak_days),
                    is_one_word: st.is_one_word_lu,
                    touched_limit_up_broken: st.touched_limit_up_broken,
                    anomaly_10d_dev: anom_active.then_some(st.anomaly.dev_10d).flatten(),
                    anomaly_30d_dev: anom_active.then_some(st.anomaly.dev_30d).flatten(),
                    anomaly_next_headroom: anom_active
                        .then_some(st.anomaly.next_day_min_headroom)
                        .flatten(),
                    anomaly_status: anom_active.then(|| st.anomaly.status.clone()),
                }
            };
            // 4-way union candidate pool per board (prevents oversized intraday spikes from
            // hiding 5-day trend leaders, high-turnover institutional cores, or RAG-matched stocks):
            //   1) Intraday gain Top 12
            //   2) 5-day trend leaders Top 6 (`ret_5d`)
            //   3) High-turnover institutional cores Top 6 (`amount_cny`)
            //   4) Semantically business-relevant stocks Top 4 (`news_relevance_score`)
            let mut picked_indices: Vec<usize> = Vec::with_capacity(28);
            let mut seen_idx: BTreeSet<usize> = BTreeSet::new();
            let mut push_idx = |idx: usize| {
                if seen_idx.insert(idx) {
                    picked_indices.push(idx);
                }
            };
            for i in 0..active_mems.len().min(12) {
                push_idx(i);
            }
            // 2) 5-day trend leaders Top 6
            let mut by_5d: Vec<(usize, f64)> = active_mems
                .iter()
                .enumerate()
                .filter_map(|(i, (_, st))| st.ret_5d.map(|r| (i, r)))
                .collect();
            by_5d.sort_by(|a, c| c.1.total_cmp(&a.1));
            for (i, _) in by_5d.into_iter().take(6) {
                push_idx(i);
            }
            // 3) High-turnover institutional cores Top 6
            let mut by_amt: Vec<(usize, f64)> = active_mems
                .iter()
                .enumerate()
                .map(|(i, (_, st))| (i, st.amount_cny))
                .collect();
            by_amt.sort_by(|a, c| c.1.total_cmp(&a.1));
            for (i, _) in by_amt.into_iter().take(6) {
                push_idx(i);
            }
            // 4) Semantically business-relevant stocks Top 4
            let mut by_rel: Vec<(usize, f64)> = active_mems
                .iter()
                .enumerate()
                .filter_map(|(i, (_, st))| {
                    stock_relevance_map
                        .get(&(b.board_code.clone(), st.code.clone()))
                        .map(|(sc, _)| (i, *sc))
                })
                .collect();
            by_rel.sort_by(|a, c| c.1.total_cmp(&a.1));
            for (i, _) in by_rel.into_iter().take(4) {
                push_idx(i);
            }
            // Keep canonical intraday rank order in JSON; frontend supports instant 5-mode sorting.
            picked_indices.sort_unstable();
            let top_stocks: Vec<BoardStockRankRow> = picked_indices
                .into_iter()
                .map(|i| {
                    let (m, st) = active_mems[i];
                    to_rank_row(i + 1, m, st)
                })
                .collect();
            let weak_stocks: Vec<BoardStockRankRow> = if active_mems.len() > 15 {
                let total_m = active_mems.len();
                active_mems
                    .iter()
                    .rev()
                    .take(3)
                    .enumerate()
                    .map(|(i, (m, st))| to_rank_row(total_m - i, m, st))
                    .collect()
            } else {
                Vec::new()
            };

            let bret = board_ret.unwrap_or(0.0);
            let ex = excess_ret.unwrap_or(0.0);
            let linkage_type = if bret >= 0.015 && daytime_news_count > 0 {
                "news_and_price_resonance"
            } else if bret >= 0.015 && daytime_news_count == 0 {
                "pure_capital_surge"
            } else if daytime_b_count > 0 && ex <= 0.003 {
                "news_without_price_lift"
            } else if evening_b_count > 0 || evening_news_count >= 2 {
                "evening_fermenting"
            } else if bret <= -0.015 {
                "fading_pullback"
            } else {
                "neutral"
            };

            // White-box One-Day-Trip / Intraday Fade / Non-Mainline Trap Detector
            let broken_board_rate = if lu_non_st_n + broken_lu_n > 0 {
                Some((broken_lu_n as f64) / ((lu_non_st_n + broken_lu_n) as f64))
            } else {
                None
            };
            let fade_amt_ratio = if amt_sum > 0.0 {
                (fade_amt / amt_sum).clamp(0.0, 1.0)
            } else {
                0.0
            };
            // Exclude one-word sealed limit-ups from microcap turnover median (low volume on a
            // pinned one-word lock reflects unmet buy queues, not lack of capital interest).
            let traded_lu_median_amt_yi = finite_median(&traded_lu_amts_yi);
            let limit_up_median_amt_yi =
                traded_lu_median_amt_yi.or_else(|| finite_median(&lu_amts_yi));
            let ret_20d_board = if cnt_20d > 0 {
                Some(sum_20d / (cnt_20d as f64))
            } else {
                None
            };
            let above_ma20_ratio = if ma20_obs_n > 0 {
                Some((above_ma20_n as f64) / (ma20_obs_n as f64))
            } else {
                None
            };
            let has_afternoon_surprise_news = news_list.iter().any(|n| {
                if n.session_phase != "daytime_catalyst" {
                    return false;
                }
                let sh = n.published_at.with_timezone(&chrono_tz::Asia::Shanghai);
                sh.date_naive() == market_session_date && (sh.hour() == 13 || sh.hour() == 14)
            });
            let soft_news_only = !news_list.is_empty()
                && daytime_b_count == 0
                && evening_b_count == 0
                && news_list
                    .iter()
                    .all(|n| n.catalyst_quality.as_deref() != Some("hard"));

            let mut trap_flags = Vec::new();
            if (broken_lu_n >= 2 && broken_board_rate.is_some_and(|r| r >= 0.50))
                || (broken_lu_n >= 1 && lu_non_st_n == 0)
            {
                trap_flags.push(TrapFlag {
                    code: "broken_leaders".into(),
                    label: "核心炸板".into(),
                    severity: "high".into(),
                    detail: format!(
                        "盘中触板{broken_lu_n}家但未封死（非ST封板{lu_non_st_n}家，炸板率{:.0}%），核心承接证伪",
                        broken_board_rate.unwrap_or(1.0) * 100.0
                    ),
                });
            }
            if core_close_pos.is_some_and(|cp| cp <= 0.48)
                && (fade_amt_ratio >= 0.25 || big_loss_amt_ratio >= 0.12)
            {
                let suffix = if has_afternoon_surprise_news {
                    "（叠加午后突发消息脉冲）"
                } else {
                    ""
                };
                trap_flags.push(TrapFlag {
                    code: "intraday_fade".into(),
                    label: "冲高回落".into(),
                    severity: "high".into(),
                    detail: format!(
                        "核心加权收盘位仅{:.0}%，冲高回落资金占比{:.0}%、大面占比{:.1}%{suffix}",
                        core_close_pos.unwrap_or(0.0) * 100.0,
                        fade_amt_ratio * 100.0,
                        big_loss_amt_ratio * 100.0
                    ),
                });
            }
            if pre_ret_3d.is_some_and(|r3| r3 >= 0.06)
                && (broken_board_rate.is_some_and(|r| r >= 0.40)
                    || big_loss_amt_ratio >= 0.12
                    || core_close_pos.is_some_and(|cp| cp <= 0.50))
            {
                trap_flags.push(TrapFlag {
                    code: "front_run_dump".into(),
                    label: "抢跑兑现".into(),
                    severity: "high".into(),
                    detail: format!(
                        "前3日已涨{:+.1}%且当日出现明显分歧兑现，谨防先手砸后手",
                        pre_ret_3d.unwrap_or(0.0) * 100.0
                    ),
                });
            }
            if (bret >= 0.003 || daytime_news_count > 0)
                && (ret_20d_board.is_some_and(|r| r <= -0.02)
                    || above_ma20_ratio.is_some_and(|r| r < 0.35))
            {
                trap_flags.push(TrapFlag {
                    code: "bear_bounce".into(),
                    label: "空头反抽".into(),
                    severity: "medium".into(),
                    detail: format!(
                        "20日累计{}、站上MA20占比仅{}，上方套牢盘较重",
                        ret_20d_board
                            .map(|r| format!("{:+.1}%", r * 100.0))
                            .unwrap_or_else(|| "-".into()),
                        above_ma20_ratio
                            .map(|r| format!("{:.0}%", r * 100.0))
                            .unwrap_or_else(|| "-".into()),
                    ),
                });
            }
            let board_amt_yi = amt_sum / 1e8;
            if active_big_cap_count == 0
                && ((traded_lu_amts_yi.len() >= 2
                    && traded_lu_median_amt_yi.is_some_and(|m| m < 3.0))
                    || (bret >= 0.015 && board_amt_yi < 80.0 && one_word_lu_n == 0))
            {
                trap_flags.push(TrapFlag {
                    code: "microcap_only".into(),
                    label: "微盘轮动".into(),
                    severity: "medium".into(),
                    detail: format!(
                        "缺少≥20亿大票领涨，换手涨停中位成交额仅{}，大资金未明显切入",
                        traded_lu_median_amt_yi
                            .map(|v| format!("{v:.1}亿"))
                            .unwrap_or_else(|| format!("总成交{board_amt_yi:.0}亿"))
                    ),
                });
            }
            if soft_news_only && bret >= 0.005 {
                trap_flags.push(TrapFlag {
                    code: "soft_catalyst".into(),
                    label: "软催化".into(),
                    severity: "medium".into(),
                    detail: "匹配新闻以研报转述/互动易/异动快讯为主，缺乏硬事实催化".into(),
                });
            }
            let high_cnt = trap_flags.iter().filter(|f| f.severity == "high").count();
            let med_cnt = trap_flags.iter().filter(|f| f.severity == "medium").count();
            let (trap_verdict, trap_label) = if high_cnt >= 2 || (high_cnt >= 1 && med_cnt >= 1) {
                ("trap_warning", "脉冲证伪·防一日游")
            } else if high_cnt == 1 || med_cnt >= 2 {
                ("caution", "分歧预警")
            } else {
                ("clean", "承接稳健")
            };
            let high_streak_divergence = trap_verdict != "clean" && max_streak_in_board >= 3;
            let trap = BoardTrapAnalysis {
                verdict: trap_verdict.into(),
                label: trap_label.into(),
                broken_limit_up_count: broken_lu_n,
                broken_board_rate: round_opt(broken_board_rate),
                fade_amt_ratio: round6(fade_amt_ratio),
                limit_up_median_amt_yi: round_opt(limit_up_median_amt_yi),
                ret_20d: round_opt(ret_20d_board),
                above_ma20_ratio: round_opt(above_ma20_ratio),
                has_afternoon_surprise_news,
                soft_news_only,
                one_word_limit_up_count: one_word_lu_n,
                max_streak_in_board,
                high_streak_divergence,
                flags: trap_flags,
            };

            out.push(BoardLinkageSnapshot {
                rank: 0,
                track: b.track,
                board_code: b.board_code.clone(),
                board_name: b.board_name.clone(),
                linkage_type: linkage_type.into(),
                traded_members: active_mems.len(),
                up_count: up_n,
                up_ratio: round_opt(up_ratio),
                limit_up_count: lu_n,
                strong_5pct_count: s5_n,
                board_ret: round_opt(board_ret),
                excess_ret: round_opt(excess_ret),
                pre_ret_3d: round_opt(pre_ret_3d),
                pre_ret_5d: round_opt(pre_ret_5d),
                board_amount_billion_cny: round6(amt_sum / 1e8),
                board_amount_ratio_20d: round_opt(board_amt_ratio),
                front_run_risk: pre_ret_3d.is_some_and(|v| v >= 0.06),
                daytime_news_count,
                daytime_b_count,
                evening_news_count,
                evening_b_count,
                heat: None,
                trap: Some(trap),
                top_stocks,
                weak_stocks,
                latest_news: news_list,
            });
            raw_heat.push(RawHeatMetrics {
                weighted_board_ret,
                weighted_excess_ret,
                excess_ret_5d,
                down_day_alpha_5d,
                amount_ratio_20d: board_amt_ratio,
                amount_ratio_3d_avg,
                market_amount_share,
                active_big_cap_count,
                top3_ret_5d,
                limit_up_strength,
                streak_strength,
                high_20d_amt_ratio,
                core_close_pos,
                high_pos_support_ratio,
                big_loss_amt_ratio,
                catalyst_raw,
            });
        }
        attach_heat_scores(&mut out, &raw_heat);
        out
    };

    let mut cls_all = build_board_snaps(&cls_index, &cls_news_map, eq_mean);
    let mut sw_all = build_board_snaps(&sw_index, &sw_news_map, csi_all_ret);

    // 4b. Compute MarketSentiment AFTER board heat & news scan so every consecutive-board,
    //     broken-high, anomaly-watch, and big-loss stock receives white-box 3-tier dynamic
    //     theme attribution:
    //       Tier 1: Same-day news title / <=24-char proximity co-mention (`快讯直证`)
    //       Tier 2: Peer-only resonance excluding the stock itself (`同伴共振`, anti-bootstrap)
    //       Tier 3: Honest `"独立逻辑"` fallback when peers do not resonate
    let sentiment = {
        let cls_snap_by_code: HashMap<&str, &BoardLinkageSnapshot> =
            cls_all.iter().map(|b| (b.board_code.as_str(), b)).collect();
        // Exact non-ST limit-up count per CLS board for strict self-excluded peer limit-up checks.
        let mut cls_non_st_lu_by_code: HashMap<&str, usize> =
            HashMap::with_capacity(cls_index.boards.len());
        for b in &cls_index.boards {
            let cnt = b
                .members
                .iter()
                .filter(|m| {
                    stock_snaps
                        .get(&m.code)
                        .is_some_and(|st| st.is_limit_up && !st.is_st)
                })
                .count();
            cls_non_st_lu_by_code.insert(b.board_code.as_str(), cnt);
        }

        struct DynamicAttribution {
            primary_theme: String,
            primary_theme_code: Option<String>,
            evidence: String,
            evidence_detail: String,
            concepts: Vec<String>,
        }

        let resolve_dynamic_theme = |st: &StockSnapshot| -> DynamicAttribution {
            let Some(mems) = stock_cls_memberships.get(&st.code) else {
                let ind = if st.sw_industry.is_empty() {
                    "未分类"
                } else {
                    st.sw_industry.as_str()
                };
                return DynamicAttribution {
                    primary_theme: "独立逻辑".into(),
                    primary_theme_code: None,
                    evidence: "independent".into(),
                    evidence_detail: format!("独立逻辑·无细分概念归属（申万主营：{ind}）"),
                    concepts: Vec::new(),
                };
            };

            let all_cands: Vec<(usize, bool, usize, &BoardLinkageSnapshot)> = mems
                .iter()
                .filter_map(|&(b_idx, is_core, mcnt)| {
                    let bc = cls_index.boards[b_idx].board_code.as_str();
                    cls_snap_by_code
                        .get(bc)
                        .map(|&snap| (b_idx, is_core, mcnt, snap))
                })
                .collect();
            let fine_cands: Vec<_> = all_cands
                .iter()
                .copied()
                .filter(|(_, _, _, snap)| snap.traded_members <= 260)
                .collect();
            let pool = if !fine_cands.is_empty() {
                fine_cands
            } else {
                all_cands
            };

            struct ScoredBoard<'a> {
                snap: &'a BoardLinkageSnapshot,
                tier: u8, // 2 = Tier-1 news, 1 = Tier-2 peer resonance, 0 = weak/unconfirmed
                peer_resonant: bool,
                peer_lu_n: usize,
                peer_up_ratio: f64,
                heat_sc: f64,
                score: f64,
                is_core: bool,
                mcnt: usize,
            }

            let self_non_st_lu = usize::from(st.is_limit_up && !st.is_st);
            let self_s5 = usize::from(st.daily_ret.is_some_and(|r| r >= 0.05));
            let self_up = usize::from(st.daily_ret.is_some_and(|r| r > 0.0001));
            let self_ret = st.daily_ret.unwrap_or(0.0);

            let mut scored: Vec<ScoredBoard<'_>> = Vec::with_capacity(pool.len());
            for (_, is_core, mcnt, snap) in pool {
                let n_peers = snap.traded_members.saturating_sub(1);
                if n_peers == 0 {
                    continue;
                }
                let board_non_st_lu = cls_non_st_lu_by_code
                    .get(snap.board_code.as_str())
                    .copied()
                    .unwrap_or(snap.limit_up_count);
                let peer_lu_n = board_non_st_lu.saturating_sub(self_non_st_lu);
                let peer_strong_n = snap.strong_5pct_count.saturating_sub(self_s5);
                let peer_up_n = snap.up_count.saturating_sub(self_up);
                let peer_up_ratio = (peer_up_n as f64) / (n_peers as f64);
                let peer_mean_ret = (snap.board_ret.unwrap_or(0.0) * (snap.traded_members as f64)
                    - self_ret)
                    / (n_peers as f64);
                let heat_sc = snap
                    .heat
                    .as_ref()
                    .map(|h| h.composite_score)
                    .unwrap_or(50.0);
                let peer_resonant = peer_lu_n >= 1
                    || (peer_strong_n >= 2 && peer_up_ratio >= 0.45 && peer_mean_ret >= 0.003);

                let news_sc = stock_board_news_co
                    .get(&(st.code.clone(), snap.board_code.clone()))
                    .map(|(sc, _)| *sc)
                    .unwrap_or(0.0);
                let is_tier1 = news_sc >= 1.5 && (peer_resonant || peer_mean_ret >= -0.015);

                let specificity = 1.0 / ((snap.traded_members.max(5) as f64).ln());
                let ret3_bonus = snap.pre_ret_3d.unwrap_or(0.0).clamp(-0.05, 0.12) * 80.0;
                let base_score = 0.45 * heat_sc
                    + 22.0 * ((peer_lu_n.min(10) as f64).ln_1p())
                    + 18.0 * peer_up_ratio
                    + ret3_bonus
                    + 16.0 * specificity
                    + if is_core { 4.0 } else { 0.0 };

                let (tier, score) = if is_tier1 {
                    (
                        2u8,
                        200.0
                            + news_sc * 20.0
                            + 0.5 * heat_sc
                            + 12.0 * ((peer_lu_n.min(10) as f64).ln_1p()),
                    )
                } else if peer_resonant {
                    (1u8, base_score)
                } else {
                    (0u8, base_score)
                };

                scored.push(ScoredBoard {
                    snap,
                    tier,
                    peer_resonant,
                    peer_lu_n,
                    peer_up_ratio,
                    heat_sc,
                    score,
                    is_core,
                    mcnt,
                });
            }

            scored.sort_by(|a, b| {
                b.tier
                    .cmp(&a.tier)
                    .then_with(|| b.score.total_cmp(&a.score))
                    .then_with(|| b.peer_lu_n.cmp(&a.peer_lu_n))
                    .then_with(|| b.is_core.cmp(&a.is_core))
                    .then_with(|| a.mcnt.cmp(&b.mcnt))
                    .then_with(|| a.snap.board_code.cmp(&b.snap.board_code))
            });

            let mut concepts = Vec::new();
            for item in &scored {
                if !concepts.contains(&item.snap.board_name) {
                    concepts.push(item.snap.board_name.clone());
                    if concepts.len() >= 2 {
                        break;
                    }
                }
            }

            if let Some(best) = scored.first().filter(|x| x.tier >= 1) {
                let (ev, detail) = if best.tier == 2 {
                    if best.peer_resonant {
                        (
                            "news_peer".to_string(),
                            format!(
                                "快讯直证+同伴共振（除自身{}家涨停·热度{:.0}）",
                                best.peer_lu_n, best.heat_sc
                            ),
                        )
                    } else {
                        (
                            "news_direct".to_string(),
                            format!("盘中/复盘快讯直接点名归属（板块热度{:.0}）", best.heat_sc),
                        )
                    }
                } else {
                    (
                        "peer_resonance".to_string(),
                        format!(
                            "同伴共振：除自身外{}家涨停·红盘率{:.0}%·热度{:.0}",
                            best.peer_lu_n,
                            best.peer_up_ratio * 100.0,
                            best.heat_sc
                        ),
                    )
                };
                DynamicAttribution {
                    primary_theme: best.snap.board_name.clone(),
                    primary_theme_code: Some(best.snap.board_code.clone()),
                    evidence: ev,
                    evidence_detail: detail,
                    concepts,
                }
            } else {
                let ind = if st.sw_industry.is_empty() {
                    "未分类"
                } else {
                    st.sw_industry.as_str()
                };
                DynamicAttribution {
                    primary_theme: "独立逻辑".into(),
                    primary_theme_code: None,
                    evidence: "independent".into(),
                    evidence_detail: format!(
                        "独立逻辑·关联细分板块同伴无涨停共振（申万主营：{ind}）"
                    ),
                    concepts,
                }
            }
        };

        let mut max_streak = 0usize;
        let mut first_board_count = 0usize;
        let mut continuous_board_count = 0usize;
        let mut broken_limit_up_count = 0usize;
        let mut big_loss_count = 0usize;

        let mut prev_lu_open = Vec::new();
        let mut prev_lu_close = Vec::new();
        let mut prev_lu_win = 0usize;
        let mut prev_first_total = 0usize;
        let mut prev_first_upgraded = 0usize;
        let mut prev_cont_close = Vec::new();
        let mut prev_cont_upgraded = 0usize;
        let mut broken_high_rets = Vec::new();

        let mut ladder_stocks = Vec::new();
        let mut broken_high_stocks = Vec::new();
        let mut big_loss_stocks = Vec::new();
        let mut anomaly_watch = Vec::new();
        let mut all_by_amt: Vec<&StockSnapshot> = stock_snaps.values().collect();
        all_by_amt.sort_by(|a, b| b.amount_cny.total_cmp(&a.amount_cny));
        let top30_rets: Vec<f64> = all_by_amt
            .iter()
            .take(30)
            .filter_map(|s| s.daily_ret)
            .collect();
        let top30_amount_avg_ret = finite_mean(&top30_rets);
        let top30_amount_win_rate = if !top30_rets.is_empty() {
            Some(
                (top30_rets.iter().filter(|&&r| r > 0.0001).count() as f64)
                    / (top30_rets.len() as f64),
            )
        } else {
            None
        };

        for st in stock_snaps.values() {
            if st.is_st {
                continue;
            }
            if st.is_limit_up {
                if st.streak_days >= 2 {
                    continuous_board_count += 1;
                    if st.streak_days > max_streak {
                        max_streak = st.streak_days;
                    }
                    let attr = resolve_dynamic_theme(st);
                    ladder_stocks.push(ConsecutiveBoardStock {
                        security_id: st.code.clone(),
                        security_name: st.name.clone(),
                        streak_days: st.streak_days,
                        daily_ret: round_opt(st.daily_ret),
                        amount_billion_cny: round6(st.amount_cny / 1e8),
                        concepts: attr.concepts,
                        is_broken_today: false,
                        is_one_word: st.is_one_word_lu,
                        sw_industry: (!st.sw_industry.is_empty()).then(|| st.sw_industry.clone()),
                        primary_theme: Some(attr.primary_theme),
                        primary_theme_code: attr.primary_theme_code,
                        theme_evidence: Some(attr.evidence),
                        theme_evidence_detail: Some(attr.evidence_detail),
                        dev_10d: st.anomaly.dev_10d,
                        dev_30d: st.anomaly.dev_30d,
                        next_day_headroom_10d: st.anomaly.next_day_headroom_10d,
                        next_day_headroom_30d: st.anomaly.next_day_headroom_30d,
                        anomaly_status: st.anomaly.status.clone(),
                    });
                } else {
                    first_board_count += 1;
                    if max_streak == 0 {
                        max_streak = 1;
                    }
                }
            } else if st.touched_limit_up_broken {
                broken_limit_up_count += 1;
            }

            if st.is_big_loss {
                big_loss_count += 1;
                if let Some(dd) = st.intraday_drawdown {
                    let attr = resolve_dynamic_theme(st);
                    big_loss_stocks.push(BigLossStockItem {
                        security_id: st.code.clone(),
                        security_name: st.name.clone(),
                        daily_ret: round_opt(st.daily_ret),
                        intraday_drawdown: round6(dd),
                        open_ret: round_opt(st.open_ret),
                        amount_billion_cny: round6(st.amount_cny / 1e8),
                        touched_limit_up: st.touched_limit_up_broken,
                        concepts: attr.concepts,
                        primary_theme: Some(attr.primary_theme),
                        theme_evidence: Some(attr.evidence),
                    });
                }
            }

            if st.prev_streak_days >= 1 {
                if let Some(o) = st.open_ret {
                    prev_lu_open.push(o);
                }
                if let Some(r) = st.daily_ret {
                    prev_lu_close.push(r);
                    if r > 0.0001 {
                        prev_lu_win += 1;
                    }
                }
                if st.prev_streak_days == 1 {
                    prev_first_total += 1;
                    if st.is_limit_up {
                        prev_first_upgraded += 1;
                    }
                } else {
                    if let Some(r) = st.daily_ret {
                        prev_cont_close.push(r);
                    }
                    if st.is_limit_up {
                        prev_cont_upgraded += 1;
                    } else {
                        if let Some(r) = st.daily_ret {
                            broken_high_rets.push(r);
                        }
                        let attr = resolve_dynamic_theme(st);
                        broken_high_stocks.push(ConsecutiveBoardStock {
                            security_id: st.code.clone(),
                            security_name: st.name.clone(),
                            streak_days: st.prev_streak_days,
                            daily_ret: round_opt(st.daily_ret),
                            amount_billion_cny: round6(st.amount_cny / 1e8),
                            concepts: attr.concepts,
                            is_broken_today: true,
                            is_one_word: false,
                            sw_industry: (!st.sw_industry.is_empty())
                                .then(|| st.sw_industry.clone()),
                            primary_theme: Some(attr.primary_theme),
                            primary_theme_code: attr.primary_theme_code,
                            theme_evidence: Some(attr.evidence),
                            theme_evidence_detail: Some(attr.evidence_detail),
                            dev_10d: st.anomaly.dev_10d,
                            dev_30d: st.anomaly.dev_30d,
                            next_day_headroom_10d: st.anomaly.next_day_headroom_10d,
                            next_day_headroom_30d: st.anomaly.next_day_headroom_30d,
                            anomaly_status: st.anomaly.status.clone(),
                        });
                    }
                }
            }

            if st.anomaly.status != "safe" {
                let attr = resolve_dynamic_theme(st);
                anomaly_watch.push(AnomalyWatchItem {
                    security_id: st.code.clone(),
                    security_name: st.name.clone(),
                    close: st.close,
                    daily_ret: round_opt(st.daily_ret),
                    amount_billion_cny: round6(st.amount_cny / 1e8),
                    streak_days: st.streak_days,
                    concepts: attr.concepts,
                    primary_theme: Some(attr.primary_theme),
                    theme_evidence: Some(attr.evidence),
                    anomaly: st.anomaly.clone(),
                });
            }
        }

        ladder_stocks.sort_by(|a, b| {
            b.streak_days
                .cmp(&a.streak_days)
                .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
                .then_with(|| a.security_id.cmp(&b.security_id))
        });

        let total_2plus = ladder_stocks.len();
        let total_3plus = ladder_stocks.iter().filter(|s| s.streak_days >= 3).count();

        // Cluster ALL full-market non-ST >=2-board stocks by unique dynamic primary theme (Plan C).
        let theme_clusters: Vec<DynamicThemeCluster> = {
            let mut by_theme: HashMap<(String, Option<String>, bool), Vec<&ConsecutiveBoardStock>> =
                HashMap::new();
            for s in &ladder_stocks {
                let is_indep = s.theme_evidence.as_deref() == Some("independent")
                    || s.primary_theme_code.is_none();
                let tname = if is_indep {
                    "独立逻辑".to_string()
                } else {
                    s.primary_theme
                        .clone()
                        .unwrap_or_else(|| "独立逻辑".to_string())
                };
                let bcode = if is_indep {
                    None
                } else {
                    s.primary_theme_code.clone()
                };
                by_theme
                    .entry((tname, bcode, is_indep))
                    .or_default()
                    .push(s);
            }
            let mut clusters: Vec<DynamicThemeCluster> = by_theme
                .into_iter()
                .map(|((theme_name, board_code, is_independent), mut items)| {
                    items.sort_by(|a, b| {
                        b.streak_days
                            .cmp(&a.streak_days)
                            .then_with(|| b.is_one_word.cmp(&a.is_one_word))
                            .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
                            .then_with(|| a.security_id.cmp(&b.security_id))
                    });
                    let count_2plus = items.len();
                    let count_3plus = items.iter().filter(|s| s.streak_days >= 3).count();
                    let max_streak = items.iter().map(|s| s.streak_days).max().unwrap_or(0);
                    let safe_high_count = items
                        .iter()
                        .filter(|s| s.streak_days >= 3 && s.anomaly_status == "safe")
                        .count();
                    let one_word_count = items.iter().filter(|s| s.is_one_word).count();
                    let total_amount_yi: f64 = items.iter().map(|s| s.amount_billion_cny).sum();
                    let snap = board_code
                        .as_deref()
                        .and_then(|bc| cls_snap_by_code.get(bc).copied());
                    let top_leaders = items
                        .iter()
                        .take(4)
                        .map(|s| {
                            if s.is_one_word {
                                format!("{}({}板·一字)", s.security_name, s.streak_days)
                            } else {
                                format!("{}({}板)", s.security_name, s.streak_days)
                            }
                        })
                        .collect();
                    DynamicThemeCluster {
                        theme_name,
                        board_code,
                        is_independent,
                        count_2plus,
                        count_3plus,
                        share_2plus: if total_2plus > 0 {
                            round6((count_2plus as f64) / (total_2plus as f64))
                        } else {
                            0.0
                        },
                        share_3plus: (total_3plus > 0)
                            .then(|| round6((count_3plus as f64) / (total_3plus as f64))),
                        max_streak,
                        safe_high_count,
                        one_word_count,
                        board_limit_up_count: snap.map(|b| b.limit_up_count).unwrap_or(count_2plus),
                        board_heat_score: snap
                            .and_then(|b| b.heat.as_ref())
                            .map(|h| h.composite_score),
                        board_ret: snap.and_then(|b| b.board_ret),
                        total_amount_yi: round6(total_amount_yi),
                        top_leaders,
                    }
                })
                .collect();
            clusters.sort_by(|a, b| {
                a.is_independent
                    .cmp(&b.is_independent)
                    .then_with(|| b.count_3plus.cmp(&a.count_3plus))
                    .then_with(|| b.max_streak.cmp(&a.max_streak))
                    .then_with(|| b.count_2plus.cmp(&a.count_2plus))
                    .then_with(|| b.board_limit_up_count.cmp(&a.board_limit_up_count))
                    .then_with(|| {
                        b.board_heat_score
                            .unwrap_or(-1.0)
                            .total_cmp(&a.board_heat_score.unwrap_or(-1.0))
                    })
                    .then_with(|| b.total_amount_yi.total_cmp(&a.total_amount_yi))
                    .then_with(|| a.theme_name.cmp(&b.theme_name))
            });
            clusters
        };

        // Also keep official Shenwan L1 macro camps as secondary reference view.
        let ladder_camps: Vec<LadderCampSummary> = {
            let mut by_camp: HashMap<&'static str, Vec<&ConsecutiveBoardStock>> = HashMap::new();
            for s in &ladder_stocks {
                let camp = macro_camp_for_sw_industry(s.sw_industry.as_deref().unwrap_or(""));
                by_camp.entry(camp).or_default().push(s);
            }
            let mut camps: Vec<LadderCampSummary> = by_camp
                .into_iter()
                .map(|(camp_name, mut items)| {
                    items.sort_by(|a, b| {
                        b.streak_days
                            .cmp(&a.streak_days)
                            .then_with(|| b.is_one_word.cmp(&a.is_one_word))
                            .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
                            .then_with(|| a.security_id.cmp(&b.security_id))
                    });
                    let count_2plus = items.len();
                    let count_3plus = items.iter().filter(|s| s.streak_days >= 3).count();
                    let max_streak = items.iter().map(|s| s.streak_days).max().unwrap_or(0);
                    let safe_high_count = items
                        .iter()
                        .filter(|s| s.streak_days >= 3 && s.anomaly_status == "safe")
                        .count();
                    let one_word_count = items.iter().filter(|s| s.is_one_word).count();
                    let total_amount_yi: f64 = items.iter().map(|s| s.amount_billion_cny).sum();
                    let top_leaders = items
                        .iter()
                        .take(4)
                        .map(|s| {
                            if s.is_one_word {
                                format!("{}({}板·一字)", s.security_name, s.streak_days)
                            } else {
                                format!("{}({}板)", s.security_name, s.streak_days)
                            }
                        })
                        .collect();
                    LadderCampSummary {
                        camp_name: camp_name.into(),
                        count_2plus,
                        count_3plus,
                        share_2plus: if total_2plus > 0 {
                            round6((count_2plus as f64) / (total_2plus as f64))
                        } else {
                            0.0
                        },
                        share_3plus: (total_3plus > 0)
                            .then(|| round6((count_3plus as f64) / (total_3plus as f64))),
                        max_streak,
                        safe_high_count,
                        one_word_count,
                        total_amount_yi: round6(total_amount_yi),
                        top_leaders,
                    }
                })
                .collect();
            camps.sort_by(|a, b| {
                b.count_3plus
                    .cmp(&a.count_3plus)
                    .then_with(|| b.max_streak.cmp(&a.max_streak))
                    .then_with(|| b.count_2plus.cmp(&a.count_2plus))
                    .then_with(|| b.total_amount_yi.total_cmp(&a.total_amount_yi))
                    .then_with(|| a.camp_name.cmp(&b.camp_name))
            });
            camps
        };
        ladder_stocks.truncate(30);

        broken_high_stocks.sort_by(|a, b| {
            b.streak_days
                .cmp(&a.streak_days)
                .then_with(|| {
                    a.daily_ret
                        .unwrap_or(0.0)
                        .total_cmp(&b.daily_ret.unwrap_or(0.0))
                })
                .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
        });
        broken_high_stocks.truncate(15);

        big_loss_stocks.sort_by(|a, b| {
            b.touched_limit_up
                .cmp(&a.touched_limit_up)
                .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
                .then_with(|| a.intraday_drawdown.total_cmp(&b.intraday_drawdown))
        });
        big_loss_stocks.truncate(18);

        let status_rank = |s: &str| match s {
            "triggered" => 0u8,
            "imminent" => 1,
            "watch" => 2,
            _ => 3,
        };
        anomaly_watch.sort_by(|a, b| {
            status_rank(&a.anomaly.status)
                .cmp(&status_rank(&b.anomaly.status))
                .then_with(|| {
                    a.anomaly
                        .next_day_min_headroom
                        .unwrap_or(9.0)
                        .total_cmp(&b.anomaly.next_day_min_headroom.unwrap_or(9.0))
                })
                .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
        });
        anomaly_watch.truncate(20);

        let non_st_lu = first_board_count + continuous_board_count;
        let broken_board_rate = if non_st_lu + broken_limit_up_count > 0 {
            Some((broken_limit_up_count as f64) / ((non_st_lu + broken_limit_up_count) as f64))
        } else {
            None
        };
        let prev_limit_up_count = prev_lu_close.len();
        let prev_limit_up_open_premium = finite_mean(&prev_lu_open);
        let prev_limit_up_close_ret = finite_mean(&prev_lu_close);
        let prev_limit_up_win_rate = if prev_limit_up_count > 0 {
            Some((prev_lu_win as f64) / (prev_limit_up_count as f64))
        } else {
            None
        };
        let prev_continuous_count = prev_cont_close.len();
        let prev_continuous_close_ret = finite_mean(&prev_cont_close);
        let prev_continuous_upgrade_rate = if prev_continuous_count > 0 {
            Some((prev_cont_upgraded as f64) / (prev_continuous_count as f64))
        } else {
            None
        };
        let first_to_second_rate = if prev_first_total > 0 {
            Some((prev_first_upgraded as f64) / (prev_first_total as f64))
        } else {
            None
        };
        let broken_high_streak_avg_ret = finite_mean(&broken_high_rets);
        let market_up_ratio = if !stock_snaps.is_empty() {
            (up_count as f64) / (stock_snaps.len() as f64)
        } else {
            0.5
        };

        let (stage, reason) = if prev_limit_up_close_ret.is_some_and(|r| r <= -0.012)
            || (broken_high_streak_avg_ret.is_some_and(|r| r <= -0.04) && big_loss_count >= 120)
            || (broken_board_rate.is_some_and(|b| b >= 0.42) && big_loss_count >= 100)
        {
            (
                "退潮核按钮",
                format!(
                    "昨涨停溢价{}、炸板率{}、大面{}家，短线接力负反馈显著",
                    prev_limit_up_close_ret
                        .map(|r| format!("{:+.1}%", r * 100.0))
                        .unwrap_or_else(|| "-".into()),
                    broken_board_rate
                        .map(|r| format!("{:.0}%", r * 100.0))
                        .unwrap_or_else(|| "-".into()),
                    big_loss_count
                ),
            )
        } else if non_st_lu <= 30 && max_streak <= 3 && market_up_ratio < 0.35 {
            (
                "冰点",
                format!(
                    "非ST涨停仅{non_st_lu}家、连板高度{max_streak}板、全市场红盘率仅{:.0}%",
                    market_up_ratio * 100.0
                ),
            )
        } else if (non_st_lu >= 90 && broken_board_rate.is_some_and(|b| b >= 0.32))
            || (prev_limit_up_close_ret.is_some_and(|r| r >= 0.025) && big_loss_count >= 90)
        {
            (
                "高潮分歧",
                format!(
                    "涨停{non_st_lu}家伴随炸板率{}与大面{big_loss_count}家，前排强但后排分歧加大",
                    broken_board_rate
                        .map(|r| format!("{:.0}%", r * 100.0))
                        .unwrap_or_else(|| "-".into())
                ),
            )
        } else if non_st_lu >= 60
            && prev_limit_up_close_ret.is_some_and(|r| r >= 0.012)
            && broken_board_rate.is_none_or(|b| b < 0.32)
        {
            (
                "主升活跃",
                format!(
                    "涨停{non_st_lu}家、最高{max_streak}板、昨涨停平均{}且炸板可控",
                    prev_limit_up_close_ret
                        .map(|r| format!("{:+.1}%", r * 100.0))
                        .unwrap_or_else(|| "-".into())
                ),
            )
        } else if prev_limit_up_close_ret.is_some_and(|r| r > 0.003) || market_up_ratio >= 0.55 {
            (
                "修复升温",
                format!(
                    "红盘率{:.0}%、昨涨停溢价{}，短线赚钱效应回暖",
                    market_up_ratio * 100.0,
                    prev_limit_up_close_ret
                        .map(|r| format!("{:+.1}%", r * 100.0))
                        .unwrap_or_else(|| "-".into())
                ),
            )
        } else {
            (
                "震荡轮动",
                format!(
                    "非ST涨停{non_st_lu}家、最高{max_streak}板、大面{big_loss_count}家，局部题材轮动"
                ),
            )
        };

        MarketSentiment {
            max_limit_up_streak: max_streak,
            first_board_count,
            continuous_board_count,
            broken_limit_up_count,
            broken_board_rate: round_opt(broken_board_rate),
            big_loss_count,
            prev_limit_up_count,
            prev_limit_up_open_premium: round_opt(prev_limit_up_open_premium),
            prev_limit_up_close_ret: round_opt(prev_limit_up_close_ret),
            prev_limit_up_win_rate: round_opt(prev_limit_up_win_rate),
            prev_continuous_count,
            prev_continuous_close_ret: round_opt(prev_continuous_close_ret),
            prev_continuous_upgrade_rate: round_opt(prev_continuous_upgrade_rate),
            first_to_second_rate: round_opt(first_to_second_rate),
            broken_high_streak_avg_ret: round_opt(broken_high_streak_avg_ret),
            top30_amount_avg_ret: round_opt(top30_amount_avg_ret),
            top30_amount_win_rate: round_opt(top30_amount_win_rate),
            sentiment_stage: stage.into(),
            sentiment_stage_reason: reason,
            ladder_stocks,
            theme_clusters,
            ladder_camps,
            broken_high_stocks,
            big_loss_stocks,
            anomaly_watch,
        }
    };

    // Rank CLS concepts by composite short-term Heat & Strength score (primary short-term view).
    let mut cls_by_heat = cls_all.clone();
    cls_by_heat.sort_by(|a, b| {
        let ha = a.heat.as_ref().map(|h| h.composite_score).unwrap_or(-1.0);
        let hb = b.heat.as_ref().map(|h| h.composite_score).unwrap_or(-1.0);
        let xa = a
            .heat
            .as_ref()
            .and_then(|h| h.weighted_excess_ret)
            .unwrap_or(-99.0);
        let xb = b
            .heat
            .as_ref()
            .and_then(|h| h.weighted_excess_ret)
            .unwrap_or(-99.0);
        hb.total_cmp(&ha)
            .then_with(|| xb.total_cmp(&xa))
            .then_with(|| {
                b.board_amount_billion_cny
                    .total_cmp(&a.board_amount_billion_cny)
            })
            .then_with(|| a.board_code.cmp(&b.board_code))
    });
    let top_hot_concepts: Vec<BoardLinkageSnapshot> = cls_by_heat
        .into_iter()
        .take(25)
        .enumerate()
        .map(|(i, mut c)| {
            c.rank = i + 1;
            c
        })
        .collect();

    // Rank CLS concepts strongest -> weakest by intraday return (kept as secondary toggle).
    cls_all.sort_by(|a, b| {
        b.board_ret
            .unwrap_or(-99.0)
            .total_cmp(&a.board_ret.unwrap_or(-99.0))
            .then_with(|| b.limit_up_count.cmp(&a.limit_up_count))
            .then_with(|| a.board_code.cmp(&b.board_code))
    });
    let top_strong_concepts: Vec<BoardLinkageSnapshot> = cls_all
        .iter()
        .take(25)
        .enumerate()
        .map(|(i, b)| {
            let mut c = b.clone();
            c.rank = i + 1;
            c
        })
        .collect();
    let top_weak_concepts: Vec<BoardLinkageSnapshot> = cls_all
        .iter()
        .rev()
        .take(12)
        .enumerate()
        .map(|(i, b)| {
            let mut c = b.clone();
            c.rank = i + 1;
            c
        })
        .collect();

    // Rank evening buzz concepts (15:00..as_of news heat)
    let mut evening_candidates: Vec<BoardLinkageSnapshot> = cls_all
        .iter()
        .filter(|b| b.evening_news_count > 0)
        .cloned()
        .collect();
    evening_candidates.sort_by(|a, b| {
        b.evening_b_count
            .cmp(&a.evening_b_count)
            .then_with(|| b.evening_news_count.cmp(&a.evening_news_count))
            .then_with(|| {
                b.board_ret
                    .unwrap_or(-99.0)
                    .total_cmp(&a.board_ret.unwrap_or(-99.0))
            })
    });
    let evening_buzz_concepts: Vec<BoardLinkageSnapshot> = evening_candidates
        .into_iter()
        .take(15)
        .enumerate()
        .map(|(i, mut b)| {
            b.rank = i + 1;
            b
        })
        .collect();

    // Rank all 31 Shenwan official industries strongest -> weakest
    sw_all.sort_by(|a, b| {
        b.board_ret
            .unwrap_or(-99.0)
            .total_cmp(&a.board_ret.unwrap_or(-99.0))
            .then_with(|| a.board_code.cmp(&b.board_code))
    });
    let all_sw_industries: Vec<BoardLinkageSnapshot> = sw_all
        .into_iter()
        .enumerate()
        .map(|(i, mut b)| {
            b.rank = i + 1;
            b
        })
        .collect();

    // Build 4-quadrant linkage summary pills from CLS concepts
    let to_pill = |b: &BoardLinkageSnapshot| -> QuadrantBoardPill {
        let top_stock_summary = b
            .top_stocks
            .iter()
            .take(3)
            .map(|s| {
                let r = s
                    .daily_ret
                    .map(|v| format!("{:+.1}%", v * 100.0))
                    .unwrap_or_else(|| "-".into());
                format!("{}{}", s.security_name, r)
            })
            .collect::<Vec<_>>()
            .join(" / ");
        let headline_excerpt = b
            .latest_news
            .first()
            .map(|n| n.title.clone())
            .unwrap_or_else(|| "当日无直接匹配新闻".into());
        QuadrantBoardPill {
            track: b.track,
            board_code: b.board_code.clone(),
            board_name: b.board_name.clone(),
            board_ret: b.board_ret,
            excess_ret: b.excess_ret,
            pre_ret_3d: b.pre_ret_3d,
            limit_up_count: b.limit_up_count,
            daytime_news_count: b.daytime_news_count,
            evening_news_count: b.evening_news_count,
            evening_b_count: b.evening_b_count,
            front_run_risk: b.front_run_risk,
            top_stock_summary,
            headline_excerpt,
        }
    };

    let resonance_leaders: Vec<QuadrantBoardPill> = cls_all
        .iter()
        .filter(|b| b.board_ret.is_some_and(|r| r >= 0.015) && b.daytime_news_count > 0)
        .take(8)
        .map(to_pill)
        .collect();
    let pure_capital_movers: Vec<QuadrantBoardPill> = cls_all
        .iter()
        .filter(|b| b.board_ret.is_some_and(|r| r >= 0.015) && b.daytime_news_count == 0)
        .take(8)
        .map(to_pill)
        .collect();
    let mut silent_cands: Vec<&BoardLinkageSnapshot> = cls_all
        .iter()
        .filter(|b| b.daytime_b_count > 0 && b.excess_ret.is_some_and(|e| e <= 0.003))
        .collect();
    silent_cands.sort_by(|a, b| {
        b.daytime_b_count.cmp(&a.daytime_b_count).then_with(|| {
            a.excess_ret
                .unwrap_or(0.0)
                .total_cmp(&b.excess_ret.unwrap_or(0.0))
        })
    });
    let silent_news_concepts: Vec<BoardLinkageSnapshot> = silent_cands
        .iter()
        .take(10)
        .enumerate()
        .map(|(i, b)| {
            let mut c = (*b).clone();
            c.rank = i + 1;
            c
        })
        .collect();
    let news_silent_or_fade: Vec<QuadrantBoardPill> =
        silent_cands.into_iter().take(8).map(to_pill).collect();
    let evening_watch: Vec<QuadrantBoardPill> =
        evening_buzz_concepts.iter().take(8).map(to_pill).collect();

    let quadrants = LinkageQuadrants {
        resonance_leaders,
        pure_capital_movers,
        news_silent_or_fade,
        evening_watch,
    };

    // Synthesize crisp executive summary bullets
    let pct = |v: Option<f64>| match v {
        Some(x) => format!("{:+.2}%", x * 100.0),
        None => "N/A".into(),
    };
    let mut summary_bullets = vec![format!(
        "全市场脉搏（行情日 {}，复盘截止 {}）：上涨 {} / 下跌 {} / 平 {}，近似涨停 {} 家、跌停 {} 家，全A等权均值 {}（中位数 {}），全市场成交额 {:.0} 亿元。",
        market_session_date,
        as_of_shanghai,
        market_pulse.up_count,
        market_pulse.down_count,
        market_pulse.flat_count,
        market_pulse.limit_up_approx_count,
        market_pulse.limit_down_approx_count,
        pct(market_pulse.equal_weight_mean_ret),
        pct(market_pulse.median_ret),
        market_pulse.total_amount_billion_cny,
    )];
    if !top_hot_concepts.is_empty() {
        let hot5: Vec<String> = top_hot_concepts
            .iter()
            .take(5)
            .map(|b| {
                let hs = b
                    .heat
                    .as_ref()
                    .map(|h| format!("{:.1}", h.composite_score))
                    .unwrap_or_else(|| "-".into());
                let wex = b
                    .heat
                    .as_ref()
                    .and_then(|h| h.weighted_excess_ret)
                    .or(b.excess_ret);
                let ar = b
                    .board_amount_ratio_20d
                    .map(|v| format!("量比{v:.1}x"))
                    .unwrap_or_default();
                format!(
                    "{}（热度{}，偏离{}，{}，涨停{}家）",
                    b.board_name,
                    hs,
                    pct(wex),
                    ar,
                    b.limit_up_count
                )
            })
            .collect();
        summary_bullets.push(format!("今日短线主线热度 Top5：{}。", hot5.join("；")));
    }
    if !top_strong_concepts.is_empty() {
        let top5: Vec<String> = top_strong_concepts
            .iter()
            .take(5)
            .map(|b| {
                format!(
                    "{}（{}，涨停{}家，新闻{}条）",
                    b.board_name,
                    pct(b.board_ret),
                    b.limit_up_count,
                    b.daytime_news_count + b.evening_news_count
                )
            })
            .collect();
        summary_bullets.push(format!("今日涨幅居前概念 Top5：{}。", top5.join("；")));
    }
    if !all_sw_industries.is_empty() {
        let sw5: Vec<String> = all_sw_industries
            .iter()
            .take(5)
            .map(|b| format!("{}（{}）", b.board_name, pct(b.board_ret)))
            .collect();
        summary_bullets.push(format!("申万一级行业 Top5：{}。", sw5.join("；")));
    }
    if !evening_buzz_concepts.is_empty() {
        let ev5: Vec<String> = evening_buzz_concepts
            .iter()
            .take(5)
            .map(|b| {
                let warn = if b.front_run_risk {
                    "[已抢跑警戒]"
                } else {
                    ""
                };
                format!(
                    "{}{}（晚间{}条/{}B，近3日{}）",
                    b.board_name,
                    warn,
                    b.evening_news_count,
                    b.evening_b_count,
                    pct(b.pre_ret_3d)
                )
            })
            .collect();
        summary_bullets.push(format!(
            "盘后 15:00 至 {} 晚间最新发酵板块：{}。",
            as_of_sh.format("%H:%M"),
            ev5.join("；")
        ));
    }

    summary_bullets.push(format!(
        "短线情绪周期【{}】：非ST最高 {} 连板（首板 {} / 连板 {}），炸板 {} 家（炸板率 {}），大面 {} 家；昨涨停今日平均 {}（开盘 {}），成交前30核心均值 {}。",
        sentiment.sentiment_stage,
        sentiment.max_limit_up_streak,
        sentiment.first_board_count,
        sentiment.continuous_board_count,
        sentiment.broken_limit_up_count,
        sentiment
            .broken_board_rate
            .map(|r| format!("{:.0}%", r * 100.0))
            .unwrap_or_else(|| "-".into()),
        sentiment.big_loss_count,
        pct(sentiment.prev_limit_up_close_ret),
        pct(sentiment.prev_limit_up_open_premium),
        pct(sentiment.top30_amount_avg_ret),
    ));
    if !sentiment.theme_clusters.is_empty() {
        let total_3p: usize = sentiment.theme_clusters.iter().map(|c| c.count_3plus).sum();
        let total_2p: usize = sentiment.theme_clusters.iter().map(|c| c.count_2plus).sum();
        let bits: Vec<String> = sentiment
            .theme_clusters
            .iter()
            .take(5)
            .map(|c| {
                if c.is_independent {
                    format!(
                        "独立逻辑（2板+{}家，最高{}板）",
                        c.count_2plus, c.max_streak
                    )
                } else {
                    format!(
                        "{}（{}2板+{}家·高{}板·板块{}涨停）",
                        c.theme_name,
                        if c.count_3plus > 0 {
                            format!("3板+{}家/", c.count_3plus)
                        } else {
                            String::new()
                        },
                        c.count_2plus,
                        c.max_streak,
                        c.board_limit_up_count
                    )
                }
            })
            .collect();
        summary_bullets.push(format!(
            "连板动态题材阵营（三层证据归因，3板+共{}家 / 2板+共{}家）：{}。",
            total_3p,
            total_2p,
            bits.join("；")
        ));
    }

    let mut brief = DailyLinkageBrief {
        version: DAILY_BRIEF_VERSION.into(),
        report_date,
        market_session_date,
        is_trading_day,
        as_of,
        as_of_shanghai,
        total_news_scanned,
        daytime_news_total,
        evening_news_total,
        market_pulse,
        sentiment: Some(sentiment),
        quadrants,
        top_hot_concepts,
        top_strong_concepts,
        top_weak_concepts,
        all_sw_industries,
        evening_buzz_concepts,
        silent_news_concepts,
        summary_bullets,
        disclosures: vec![
            "exploratory_post_close_linkage: 每日盘后联动复盘仅用于客观研究，不构成投资建议。".into(),
            "exploratory_heat_score: 板块主线热度分(0-100)为基于当日截面分位数的探索性盘面热度与强度综合指标（含相对大盘偏离、持续放量资金、龙头高度、高位承接韧性与消息催化5维白盒拆解），尚未完成跨周期样本外统计校准，仅作短线复盘排序参考。".into(),
            "anomaly_monitor_notice: 10日(+100%)/30日(+200%)严重异动监测基于日线收盘与最接近宽基指数计算（科创板使用官方科创综指000680.SH，其余板块为近似基准），实际触发以沪深北交易所官方公告为准。".into(),
            "concept_snapshot: 财联社概念成分基于公开概念快照，申万31行业使用官方历史指数对照。".into(),
        ],
        content_hash: String::new(),
    };
    brief.content_hash = compute_brief_hash(&brief)?;
    Ok(brief)
}

pub fn compute_brief_hash(brief: &DailyLinkageBrief) -> Result<String> {
    let mut copy = brief.clone();
    copy.content_hash.clear();
    content_hash(&copy)
}

/// Render a clean, self-contained Chinese Markdown evening report suitable for archiving or messaging.
pub fn render_daily_brief_markdown(b: &DailyLinkageBrief) -> String {
    let pct = |v: Option<f64>| match v {
        Some(x) => format!("{:+.2}%", x * 100.0),
        None => "-".into(),
    };
    let mut out = String::new();
    out.push_str(&format!(
        "# DX v2 每日盘后个股·板块·消息联动复盘（{}）\n\n",
        b.report_date
    ));
    out.push_str(&format!(
        "- **行情交易日**：`{}`（{}）\n- **复盘截止时点（上海）**：`{}`\n- **扫描终稿新闻**：{} 条（当日盘中催化 {} 条 / 盘后晚间发酵 {} 条）\n\n",
        b.market_session_date,
        if b.is_trading_day { "正常交易日" } else { "休市日·沿用最近交易日行情" },
        b.as_of_shanghai,
        b.total_news_scanned,
        b.daytime_news_total,
        b.evening_news_total
    ));

    out.push_str("## 一、核心摘要\n\n");
    for line in &b.summary_bullets {
        out.push_str(&format!("- {line}\n"));
    }

    if !b.market_pulse.major_indices.is_empty() {
        out.push_str("\n### 主要宽基指数\n\n| 指数 | 收盘 | 涨跌幅 | 成交额(亿元) |\n| --- | ---: | ---: | ---: |\n");
        for idx in &b.market_pulse.major_indices {
            out.push_str(&format!(
                "| {} ({}) | {:.2} | {} | {} |\n",
                idx.name,
                idx.code,
                idx.close,
                pct(idx.daily_ret),
                idx.amount_billion_cny
                    .map(|v| format!("{v:.1}"))
                    .unwrap_or_else(|| "-".into())
            ));
        }
    }

    let primary_list = if !b.top_hot_concepts.is_empty() {
        &b.top_hot_concepts
    } else {
        &b.top_strong_concepts
    };
    out.push_str("\n## 二、今日短线主线热度排名（Top 15）与板块核心标的\n\n");
    out.push_str("| 排名 | 概念板块 | 热度分 | 资金偏离 | 当日涨跌 | 20日量比 | 成交(亿) | 涨停 | 龙头5日 | 盘中/晚间新闻 |\n| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
    for c in primary_list.iter().take(15) {
        let warn = if c.front_run_risk { " ⚠抢跑" } else { "" };
        let hs = c
            .heat
            .as_ref()
            .map(|h| format!("{:.1}", h.composite_score))
            .unwrap_or_else(|| "-".into());
        let wex = c
            .heat
            .as_ref()
            .and_then(|h| h.weighted_excess_ret)
            .or(c.excess_ret);
        let top3_5d = c.heat.as_ref().and_then(|h| h.top3_ret_5d);
        let ar = c
            .board_amount_ratio_20d
            .map(|v| format!("{v:.2}x"))
            .unwrap_or_else(|| "-".into());
        out.push_str(&format!(
            "| {} | {}{} | {} | {} | {} | {} | {:.0} | {} | {} | {}/{} |\n",
            c.rank,
            c.board_name,
            warn,
            hs,
            pct(wex),
            pct(c.board_ret),
            ar,
            c.board_amount_billion_cny,
            c.limit_up_count,
            pct(top3_5d),
            c.daytime_news_count,
            c.evening_news_count,
        ));
    }

    out.push_str("\n## 三、前 5 大主线概念详细联动（板块内核心个股 + 最新相关消息）\n");
    for c in primary_list.iter().take(5) {
        out.push_str(&format!(
            "\n### #{}. {}（今日 {}，超额 {}，近3日 {}，涨停 {} 家）\n\n",
            c.rank,
            c.board_name,
            pct(c.board_ret),
            pct(c.excess_ret),
            pct(c.pre_ret_3d),
            c.limit_up_count
        ));
        out.push_str("| 排名 | 股票 | 核心 | 收盘 | 今日涨跌 | 近3日 | 成交额(亿) | 量比 |\n| ---: | --- | :---: | ---: | ---: | ---: | ---: | ---: |\n");
        for s in c.top_stocks.iter().take(8) {
            out.push_str(&format!(
                "| {} | {} ({}) | {} | {:.2} | {} | {} | {:.2} | {} |\n",
                s.rank,
                s.security_name,
                s.security_id,
                if s.is_core { "★" } else { "" },
                s.close,
                pct(s.daily_ret),
                pct(s.ret_3d),
                s.amount_billion_cny,
                s.amount_ratio_20d
                    .map(|v| format!("{v:.2}x"))
                    .unwrap_or_else(|| "-".into())
            ));
        }
        if c.latest_news.is_empty() {
            out.push_str("\n- *当日无直接关键词匹配的新闻电报（偏向纯资金轮动/暗线异动）*\n");
        } else {
            out.push_str("\n**相关最新消息**：\n");
            for n in c.latest_news.iter().take(4) {
                let ph = if n.session_phase == "evening_after_close" {
                    "晚间"
                } else {
                    "盘中"
                };
                out.push_str(&format!(
                    "- `[{}|{}级|{}]` {}\n",
                    ph, n.level, n.published_at_shanghai, n.title
                ));
            }
        }
    }

    out.push_str("\n## 四、申万 31 官方一级行业排名（Top 10）\n\n");
    out.push_str("| 排名 | 申万行业 | 指数涨跌 | 相对中证全指 | 上涨比 | 涨停 | 盘中/晚间新闻 | 领涨前2股 |\n| ---: | --- | ---: | ---: | ---: | ---: | ---: | --- |\n");
    for sw in b.all_sw_industries.iter().take(10) {
        let leaders = sw
            .top_stocks
            .iter()
            .take(2)
            .map(|s| format!("{}({})", s.security_name, pct(s.daily_ret)))
            .collect::<Vec<_>>()
            .join("、");
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {}/{} | {} |\n",
            sw.rank,
            sw.board_name,
            pct(sw.board_ret),
            pct(sw.excess_ret),
            sw.up_ratio
                .map(|v| format!("{:.0}%", v * 100.0))
                .unwrap_or_else(|| "-".into()),
            sw.limit_up_count,
            sw.daytime_news_count,
            sw.evening_news_count,
            leaders
        ));
    }

    if !b.evening_buzz_concepts.is_empty() {
        out.push_str("\n## 五、盘后 15:00 至 21:00 晚间最新发酵板块（次日观察线索）\n\n");
        for ev in b.evening_buzz_concepts.iter().take(8) {
            let warn = if ev.front_run_risk {
                " **[⚠ 近3日已涨>=6%，谨防提前抢跑兑现]**"
            } else {
                ""
            };
            out.push_str(&format!(
                "- **{}**{}（晚间 {} 条 / {}B，今日盘面 {}，近3日 {}）：{}\n",
                ev.board_name,
                warn,
                ev.evening_news_count,
                ev.evening_b_count,
                pct(ev.board_ret),
                pct(ev.pre_ret_3d),
                ev.latest_news
                    .first()
                    .map(|n| n.title.as_str())
                    .unwrap_or("-")
            ));
        }
    }

    out.push_str("\n---\n*风险提示：本复盘为严格时点盘后探索性数据分析，不构成任何投资建议。*\n");
    out
}

/// Pure deterministic next trigger calculation for daily `hour:minute` Asia/Shanghai schedule.
pub fn next_shanghai_trigger(now_utc: DateTime<Utc>, hour: u32, minute: u32) -> DateTime<Utc> {
    let sh_now = now_utc.with_timezone(&chrono_tz::Asia::Shanghai);
    let target_time = NaiveTime::from_hms_opt(hour, minute, 0).expect("valid schedule time");
    let today_target = chrono_tz::Asia::Shanghai
        .from_local_datetime(&sh_now.date_naive().and_time(target_time))
        .single()
        .expect("shanghai")
        .with_timezone(&Utc);
    if now_utc < today_target {
        today_target
    } else {
        let tomorrow = sh_now.date_naive().succ_opt().expect("next date");
        chrono_tz::Asia::Shanghai
            .from_local_datetime(&tomorrow.and_time(target_time))
            .single()
            .expect("shanghai")
            .with_timezone(&Utc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Datelike;

    fn sample_days() -> Vec<NaiveDate> {
        let mut out = Vec::new();
        let mut d = NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
        while out.len() < 26 {
            if d.weekday() != chrono::Weekday::Sat && d.weekday() != chrono::Weekday::Sun {
                out.push(d);
            }
            d = d.succ_opt().unwrap();
        }
        out
    }

    #[test]
    fn daily_brief_separates_daytime_and_evening_news_and_ranks_boards_and_stocks() {
        let days = sample_days();
        let today = *days.last().unwrap();
        let secs = vec![
            SecurityMeta {
                code: "300001.SZ".into(),
                name: "算力核心".into(),
                exchange: "SZ".into(),
                industry: "通信".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
                delist_date: None,
            },
            SecurityMeta {
                code: "300002.SZ".into(),
                name: "光模块二号".into(),
                exchange: "SZ".into(),
                industry: "通信".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
                delist_date: None,
            },
            SecurityMeta {
                code: "300003.SZ".into(),
                name: "光器件三号".into(),
                exchange: "SZ".into(),
                industry: "通信".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
                delist_date: None,
            },
            SecurityMeta {
                code: "600000.SH".into(),
                name: "基准大行".into(),
                exchange: "SH".into(),
                industry: "银行".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2000, 1, 1).unwrap()),
                delist_date: None,
            },
        ];

        let mut bars = HashMap::new();
        for (si, m) in secs.iter().enumerate() {
            let mut mp = HashMap::new();
            let mut px = 10.0;
            for (di, &d) in days.iter().enumerate() {
                let r = if di == days.len() - 1 {
                    match si {
                        0 => 0.199,
                        1 => 0.08,
                        2 => 0.03,
                        _ => -0.01,
                    }
                } else {
                    0.002
                };
                let open = px;
                px *= 1.0 + r;
                mp.insert(
                    d,
                    CompactDailyBar {
                        open,
                        high: px * 1.01,
                        low: open * 0.99,
                        close: px,
                        adj_factor: 1.0,
                        volume: 1_000_000,
                        amount: 500_000_000.0,
                        turnover: Some(3.0),
                    },
                );
            }
            bars.insert(m.code.clone(), mp);
        }

        let boards = vec![ConceptBoardDef {
            board_code: "cls_cpo".into(),
            board_name: "CPO".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs[..3]
                .iter()
                .enumerate()
                .map(|(i, m)| ConceptMemberInfo {
                    code: m.code.clone(),
                    name: m.name.clone(),
                    is_core: i == 0,
                    weight: 3,
                    assoc_desc: "高速光模块".into(),
                })
                .collect(),
        }];

        let mk_sh = |d: NaiveDate, h: u32, m: u32| {
            chrono_tz::Asia::Shanghai
                .from_local_datetime(&d.and_hms_opt(h, m, 0).unwrap())
                .single()
                .unwrap()
                .with_timezone(&Utc)
        };
        let as_of = mk_sh(today, 21, 0);
        let articles = vec![
            EnrichedNewsArticle {
                public_id: "day-1".into(),
                source: "cls".into(),
                published_at: mk_sh(today, 10, 15),
                title: "海外光模块需求超预期，CPO产业链放量".into(),
                content: "800G光模块订单爆发".into(),
                level: "B".into(),
                primary_topic: "行业动态".into(),
            },
            EnrichedNewsArticle {
                public_id: "eve-1".into(),
                source: "cls".into(),
                published_at: mk_sh(today, 19, 30),
                title: "晚间重磅：1.6T光模块通过客户验证".into(),
                content: "CPO厂商公布最新进展".into(),
                level: "B".into(),
                primary_topic: "行业动态".into(),
            },
            EnrichedNewsArticle {
                public_id: "future-1".into(),
                source: "cls".into(),
                published_at: mk_sh(today, 22, 0), // AFTER as_of 21:00 -> MUST be ignored!
                title: "未来新闻不应进入21点复盘".into(),
                content: "CPO未来消息".into(),
                level: "B".into(),
                primary_topic: "行业动态".into(),
            },
        ];

        let brief = build_daily_linkage_brief(
            today,
            today,
            as_of,
            &days,
            secs,
            &bars,
            &HashMap::new(),
            boards,
            &articles,
            &HashMap::new(),
        )
        .unwrap();

        assert_eq!(brief.total_news_scanned, 2); // future 22:00 excluded!
        assert_eq!(brief.daytime_news_total, 1);
        assert_eq!(brief.evening_news_total, 1);
        assert_eq!(brief.top_strong_concepts.len(), 1);
        let cpo = &brief.top_strong_concepts[0];
        assert_eq!(cpo.board_name, "CPO");
        assert_eq!(cpo.daytime_news_count, 1);
        assert_eq!(cpo.evening_news_count, 1);
        assert_eq!(cpo.top_stocks[0].security_id, "300001.SZ");
        assert!(cpo.top_stocks[0].is_limit_up_approx);
        assert_eq!(cpo.linkage_type, "news_and_price_resonance");

        let md = render_daily_brief_markdown(&brief);
        assert!(md.contains("CPO"));
        assert!(md.contains("算力核心"));
        assert!(md.contains("晚间重磅"));
        assert!(!md.contains("未来新闻"));
    }

    #[test]
    fn next_shanghai_trigger_schedules_21_00_correctly() {
        let mk_sh = |y: i32, mo: u32, d: u32, h: u32, m: u32| {
            chrono_tz::Asia::Shanghai
                .from_local_datetime(
                    &NaiveDate::from_ymd_opt(y, mo, d)
                        .unwrap()
                        .and_hms_opt(h, m, 0)
                        .unwrap(),
                )
                .single()
                .unwrap()
                .with_timezone(&Utc)
        };
        // At 12:00 -> same day 21:00
        let t1 = next_shanghai_trigger(mk_sh(2026, 12, 8, 12, 0), 21, 0);
        assert_eq!(t1, mk_sh(2026, 12, 8, 21, 0));
        // At 21:05 -> next day 21:00
        let t2 = next_shanghai_trigger(mk_sh(2026, 12, 8, 21, 5), 21, 0);
        assert_eq!(t2, mk_sh(2026, 12, 9, 21, 0));
    }

    #[test]
    fn round6_canonicalizes_negative_zero_for_pg_jsonb_hash_stability() {
        let z = round6(-1e-8);
        assert_eq!(z, 0.0);
        assert!(z.is_sign_positive());
        assert_eq!(z.to_bits(), 0.0_f64.to_bits());
    }

    #[test]
    fn heat_ranking_prefers_high_volume_supported_mainline_over_tiny_shrinking_bounce() {
        let days = sample_days();
        let today = *days.last().unwrap();
        let mk_sec = |code: &str, name: &str| SecurityMeta {
            code: code.into(),
            name: name.into(),
            exchange: if code.ends_with(".SH") { "SH" } else { "SZ" }.into(),
            industry: "计算机".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
            delist_date: None,
        };
        let secs = vec![
            // Mainline board: 4 stocks (leaders surged over 5d, huge 3x volume, strong close pos)
            mk_sec("000001.SZ", "昇腾龙头A"),
            mk_sec("000002.SZ", "昇腾中军B"),
            mk_sec("000003.SZ", "昇腾核心C"),
            mk_sec("000004.SZ", "昇腾跟风D"),
            // Tiny bounce board: 3 stocks (tiny shrinking volume, 5d flat, +2% today)
            mk_sec("600001.SH", "冷门脉冲A"),
            mk_sec("600002.SH", "冷门脉冲B"),
            mk_sec("600003.SH", "冷门脉冲C"),
            // Market drag stocks to simulate a -2.5% pullback session
            mk_sec("600010.SH", "大盘股A"),
            mk_sec("600011.SH", "大盘股B"),
            mk_sec("600012.SH", "大盘股C"),
            mk_sec("600013.SH", "大盘股D"),
        ];

        let mut bars = HashMap::new();
        let last_i = days.len() - 1;
        for (si, m) in secs.iter().enumerate() {
            let mut mp = HashMap::new();
            let mut px = 10.0_f64;
            for (di, &d) in days.iter().enumerate() {
                let (r, amt, close_bias): (f64, f64, f64) = if si < 4 {
                    // Mainline: strong 5d rally (+8%/day on leaders) + huge 3.5x volume last 3 days
                    if di == last_i {
                        match si {
                            0 => (0.04, 8_000_000_000.0, 0.92),   // high-turnover core green
                            1 => (0.02, 7_000_000_000.0, 0.85),   // mid-cap core green
                            2 => (-0.015, 5_000_000_000.0, 0.72), // supported pullback
                            _ => (-0.055, 200_000_000.0, 0.25),   // small laggard pulls EW down!
                        }
                    } else if di >= last_i - 4 {
                        let r5 = if si < 3 { 0.08 } else { 0.01 };
                        let a5 = if di >= last_i - 2 {
                            6_000_000_000.0
                        } else {
                            2_000_000_000.0
                        };
                        (r5, a5, 0.85)
                    } else {
                        (0.001, 1_500_000_000.0, 0.5)
                    }
                } else if si < 7 {
                    // Tiny defensive bounce: shrinking volume 0.7x, flat 5d, +2.2% today
                    if di == last_i {
                        (0.022, 120_000_000.0, 0.50)
                    } else {
                        (-0.002, 200_000_000.0, 0.45)
                    }
                } else {
                    // Broad market pullback
                    if di == last_i || di == last_i - 1 {
                        (-0.035, 300_000_000.0, 0.20)
                    } else {
                        (0.0, 300_000_000.0, 0.5)
                    }
                };
                let open = px;
                px *= 1.0 + r;
                let low = open.min(px) * 0.98;
                let high = low + (px - low) / close_bias.max(0.1);
                mp.insert(
                    d,
                    CompactDailyBar {
                        open,
                        high: high.max(open).max(px),
                        low: low.min(open).min(px),
                        close: px,
                        adj_factor: 1.0,
                        volume: 1_000_000,
                        amount: amt,
                        turnover: Some(8.0),
                    },
                );
            }
            bars.insert(m.code.clone(), mp);
        }

        let mk_mem = |m: &SecurityMeta| ConceptMemberInfo {
            code: m.code.clone(),
            name: m.name.clone(),
            is_core: true,
            weight: 3,
            assoc_desc: "核心环节".into(),
        };
        let boards = vec![
            ConceptBoardDef {
                board_code: "cls_ascend".into(),
                board_name: "华为昇腾".into(),
                track: SectorTrack::ClsConcept,
                official_index_code: None,
                members: secs[0..4].iter().map(mk_mem).collect(),
            },
            ConceptBoardDef {
                board_code: "cls_pta".into(),
                board_name: "PTA".into(),
                track: SectorTrack::ClsConcept,
                official_index_code: None,
                members: secs[4..7].iter().map(mk_mem).collect(),
            },
        ];

        let as_of = chrono_tz::Asia::Shanghai
            .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc);
        let brief = build_daily_linkage_brief(
            today,
            today,
            as_of,
            &days,
            secs,
            &bars,
            &HashMap::new(),
            boards,
            &[],
            &HashMap::new(),
        )
        .unwrap();

        assert_eq!(brief.top_hot_concepts.len(), 2);
        // Raw equal-weight return ranks PTA (+2.2%) ahead of 华为昇腾 (-0.25%)
        assert_eq!(brief.top_strong_concepts[0].board_name, "PTA");
        // Composite Heat & Strength ranking MUST put 华为昇腾 #1 ahead of tiny shrinking PTA!
        assert_eq!(brief.top_hot_concepts[0].board_name, "华为昇腾");
        let h_asc = brief.top_hot_concepts[0].heat.as_ref().unwrap();
        let h_pta = brief.top_hot_concepts[1].heat.as_ref().unwrap();
        assert!(h_asc.composite_score > h_pta.composite_score + 15.0);
        assert!(h_asc.weighted_excess_ret.unwrap() > 0.02);
        assert!(h_asc.amount_ratio_3d_avg.unwrap() > 2.0);
        assert!(h_asc.top3_ret_5d.unwrap() > 0.30);

        // JSON roundtrip preserves exact content_hash
        let json = serde_json::to_value(&brief).unwrap();
        let back: DailyLinkageBrief = serde_json::from_value(json).unwrap();
        assert_eq!(compute_brief_hash(&back).unwrap(), brief.content_hash);
    }

    #[test]
    fn trap_detector_flags_broken_leaders_intraday_fade_and_bear_bounce() {
        // Reproduces the 2026-12-07 Politburo -> Real Estate intraday pulse & fade pattern.
        let days = sample_days();
        let today = *days.last().unwrap();
        let mk_sec = |code: &str, name: &str| SecurityMeta {
            code: code.into(),
            name: name.into(),
            exchange: "SZ".into(),
            industry: "房地产".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2005, 1, 1).unwrap()),
            delist_date: None,
        };
        let secs = vec![
            mk_sec("000002.SZ", "万科A"),
            mk_sec("000560.SZ", "我爱我家"),
            mk_sec("000671.SZ", "阳光城甲"),
            mk_sec("000672.SZ", "地产跟风"),
        ];
        let mut bars = HashMap::new();
        let last_i = days.len() - 1;
        for (si, m) in secs.iter().enumerate() {
            let mut mp = HashMap::new();
            let mut px = 10.0_f64;
            for (di, &d) in days.iter().enumerate() {
                if di < last_i {
                    // Steady 20-day downtrend (-0.6%/day -> ~-12% over 20d, below MA20)
                    let open = px;
                    px *= 0.994;
                    mp.insert(
                        d,
                        CompactDailyBar {
                            open,
                            high: open * 1.005,
                            low: px * 0.995,
                            close: px,
                            adj_factor: 1.0,
                            volume: 500_000,
                            amount: 400_000_000.0,
                            turnover: Some(2.0),
                        },
                    );
                } else {
                    // Today: 3 stocks touch +10% limit up intraday, then ALL fade back sharply!
                    let prev = px;
                    let (high, close, amt) = if si < 3 {
                        (prev * 1.10, prev * 1.03, 900_000_000.0)
                    } else {
                        (prev * 1.05, prev * 0.96, 600_000_000.0)
                    };
                    mp.insert(
                        d,
                        CompactDailyBar {
                            open: prev * 0.995,
                            high,
                            low: prev * 0.955,
                            close,
                            adj_factor: 1.0,
                            volume: 1_500_000,
                            amount: amt,
                            turnover: Some(6.0),
                        },
                    );
                }
            }
            bars.insert(m.code.clone(), mp);
        }
        let board = ConceptBoardDef {
            board_code: "cls_re".into(),
            board_name: "房地产开发".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: secs
                .iter()
                .map(|m| ConceptMemberInfo {
                    code: m.code.clone(),
                    name: m.name.clone(),
                    is_core: true,
                    weight: 3,
                    assoc_desc: "房地产开发".into(),
                })
                .collect(),
        };
        let mk_sh = |h: u32, min: u32| {
            chrono_tz::Asia::Shanghai
                .from_local_datetime(&today.and_hms_opt(h, min, 0).unwrap())
                .single()
                .unwrap()
                .with_timezone(&Utc)
        };
        let articles = vec![EnrichedNewsArticle {
            public_id: "re-1407".into(),
            source: "cls".into(),
            published_at: mk_sh(14, 7),
            title: "房地产开发板块午后突发脉冲".into(),
            content: "市场消息刺激房地产开发快速拉升".into(),
            level: "B".into(),
            primary_topic: "宏观".into(),
        }];
        let brief = build_daily_linkage_brief(
            today,
            today,
            mk_sh(21, 0),
            &days,
            secs,
            &bars,
            &HashMap::new(),
            vec![board],
            &articles,
            &HashMap::new(),
        )
        .unwrap();

        let re = &brief.top_hot_concepts[0];
        let trap = re.trap.as_ref().unwrap();
        assert_eq!(trap.verdict, "trap_warning");
        assert_eq!(trap.broken_limit_up_count, 3);
        assert!(trap.has_afternoon_surprise_news);
        let codes: Vec<&str> = trap.flags.iter().map(|f| f.code.as_str()).collect();
        assert!(codes.contains(&"broken_leaders"), "flags={codes:?}");
        assert!(codes.contains(&"intraday_fade"), "flags={codes:?}");
        assert!(codes.contains(&"bear_bounce"), "flags={codes:?}");

        let sent = brief.sentiment.as_ref().unwrap();
        assert_eq!(sent.broken_limit_up_count, 3);
        assert!(sent.big_loss_count >= 1);
    }

    #[test]
    fn sentiment_engine_computes_ladder_promotion_and_anomaly_watch() {
        let mut days = Vec::new();
        let mut d = NaiveDate::from_ymd_opt(2026, 10, 19).unwrap();
        while days.len() < 34 {
            if d.weekday() != chrono::Weekday::Sat && d.weekday() != chrono::Weekday::Sun {
                days.push(d);
            }
            d = d.succ_opt().unwrap();
        }
        let today = *days.last().unwrap();
        let last_i = days.len() - 1;
        let mk_sec = |code: &str, name: &str| SecurityMeta {
            code: code.into(),
            name: name.into(),
            exchange: "SH".into(),
            industry: "计算机".into(),
            status: "在市".into(),
            list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
            delist_date: None,
        };
        // Stock 0: 8 consecutive +10% limit ups (> +114% in 10d -> triggers 10d severe anomaly!)
        // Stock 1: yesterday 2-board, today broken (-4%)
        // Stock 2: steady stock
        let secs = vec![
            mk_sec("600100.SH", "连板总龙"),
            mk_sec("600101.SH", "昨日二板断板"),
            mk_sec("600102.SH", "稳健中军"),
        ];
        let mut bars = HashMap::new();
        for (si, m) in secs.iter().enumerate() {
            let mut mp = HashMap::new();
            let mut px = 10.0_f64;
            for (di, &day) in days.iter().enumerate() {
                let r = match si {
                    0 if di > last_i - 8 => 0.10,
                    1 if di == last_i - 2 || di == last_i - 1 => 0.10,
                    1 if di == last_i => -0.04,
                    _ => 0.002,
                };
                let open = px * (if si == 1 && di == last_i { 1.03 } else { 1.0 });
                px *= 1.0 + r;
                mp.insert(
                    day,
                    CompactDailyBar {
                        open,
                        high: open.max(px),
                        low: open.min(px),
                        close: px,
                        adj_factor: 1.0,
                        volume: 1_000_000,
                        amount: 1_200_000_000.0,
                        turnover: Some(8.0),
                    },
                );
            }
            bars.insert(m.code.clone(), mp);
        }
        let mut idx_bars = HashMap::new();
        let mut sh_map = HashMap::new();
        for &day in &days {
            sh_map.insert(
                day,
                IndexDailyBar {
                    open: 3400.0,
                    high: 3410.0,
                    low: 3390.0,
                    close: 3400.0,
                    volume: 100_000_000,
                    amount: 5.0e11,
                },
            );
        }
        idx_bars.insert("000001.SH".into(), sh_map);

        let as_of = chrono_tz::Asia::Shanghai
            .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc);
        let brief = build_daily_linkage_brief(
            today,
            today,
            as_of,
            &days,
            secs,
            &bars,
            &idx_bars,
            vec![],
            &[],
            &HashMap::new(),
        )
        .unwrap();

        let sent = brief.sentiment.as_ref().unwrap();
        assert_eq!(sent.max_limit_up_streak, 8);
        assert_eq!(sent.ladder_stocks.len(), 1);
        assert_eq!(sent.ladder_stocks[0].security_id, "600100.SH");
        assert_eq!(sent.ladder_stocks[0].anomaly_status, "triggered");
        assert_eq!(sent.broken_high_stocks.len(), 1);
        assert_eq!(sent.broken_high_stocks[0].security_id, "600101.SH");
        assert_eq!(sent.prev_continuous_count, 2);
        assert!((sent.prev_continuous_upgrade_rate.unwrap() - 0.5).abs() < 1e-4);
        assert!(!sent.anomaly_watch.is_empty());
        assert_eq!(sent.anomaly_watch[0].security_id, "600100.SH");
        assert_eq!(sent.anomaly_watch[0].anomaly.status, "triggered");
    }

    #[test]
    fn legacy_brief_json_without_new_optional_fields_keeps_content_hash() {
        let mut stock_row = BoardStockRankRow {
            rank: 1,
            security_id: "000001.SZ".into(),
            security_name: "平安银行".into(),
            is_core: true,
            close: 12.0,
            daily_ret: Some(0.02),
            excess_ret: Some(0.01),
            ret_3d: Some(0.03),
            ret_5d: Some(0.04),
            amount_billion_cny: 12.5,
            amount_ratio_20d: Some(1.3),
            is_limit_up_approx: false,
            news_mentioned_today: false,
            assoc_desc: String::new(),
            news_relevance_score: None,
            matched_news_title: None,
            streak_days: None,
            is_one_word: false,
            touched_limit_up_broken: false,
            anomaly_10d_dev: None,
            anomaly_30d_dev: None,
            anomaly_next_headroom: None,
            anomaly_status: None,
        };
        let encoded = serde_json::to_value(&stock_row).unwrap();
        assert!(encoded.get("touched_limit_up_broken").is_none());
        assert!(encoded.get("is_one_word").is_none());
        assert!(encoded.get("streak_days").is_none());
        assert!(encoded.get("anomaly_status").is_none());

        let decoded: BoardStockRankRow = serde_json::from_value(encoded.clone()).unwrap();
        assert!(!decoded.touched_limit_up_broken);
        assert!(!decoded.is_one_word);
        assert_eq!(serde_json::to_value(&decoded).unwrap(), encoded);

        stock_row.touched_limit_up_broken = true;
        let encoded_true = serde_json::to_value(&stock_row).unwrap();
        assert_eq!(
            encoded_true["touched_limit_up_broken"],
            serde_json::json!(true)
        );
    }

    #[test]
    fn one_word_limit_up_exempt_from_microcap_trap_and_ladder_camps_partition_sw_l1() {
        // Every official Shenwan Level-1 industry must map deterministically into one of the 7 camps.
        let specs = crate::domain::market_catalog::official_sw_industry_specs();
        assert_eq!(specs.len(), 31);
        for (_, ind_name, _) in &specs {
            assert_ne!(
                macro_camp_for_sw_industry(ind_name),
                "其他",
                "missing SW L1 industry in macro_camp_for_sw_industry: {ind_name}"
            );
        }

        // Build 15 trading days with 3 consumption stocks:
        // - 000721.SZ: 3-board pinned one-word limit-up (0.9亿, open == low == high == close == limit_up)
        // - 600749.SH: 1-board turnover limit-up (3.2亿)
        // - 000888.SZ: 1-board turnover limit-up (4.5亿)
        // Plus 3 microcap turnover stocks in another board (0.8亿, 1.1亿, 1.2亿, non-one-word) -> MUST still trigger microcap_only!
        let mut days = Vec::new();
        let mut cur = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        while days.len() < 15 {
            if cur.weekday().num_days_from_monday() < 5 {
                days.push(cur);
            }
            cur += chrono::Duration::days(1);
        }
        let today = *days.last().unwrap();
        let secs = vec![
            SecurityMeta {
                code: "000721.SZ".into(),
                name: "西安饮食".into(),
                exchange: "SZSE".into(),
                industry: "社会服务".into(),
                status: "active".into(),
                list_date: None,
                delist_date: None,
            },
            SecurityMeta {
                code: "600749.SH".into(),
                name: "西藏旅游".into(),
                exchange: "SSE".into(),
                industry: "社会服务".into(),
                status: "active".into(),
                list_date: None,
                delist_date: None,
            },
            SecurityMeta {
                code: "000888.SZ".into(),
                name: "峨眉山A".into(),
                exchange: "SZSE".into(),
                industry: "社会服务".into(),
                status: "active".into(),
                list_date: None,
                delist_date: None,
            },
            SecurityMeta {
                code: "000668.SZ".into(),
                name: "微盘甲".into(),
                exchange: "SZSE".into(),
                industry: "房地产".into(),
                status: "active".into(),
                list_date: None,
                delist_date: None,
            },
            SecurityMeta {
                code: "600708.SH".into(),
                name: "微盘乙".into(),
                exchange: "SSE".into(),
                industry: "房地产".into(),
                status: "active".into(),
                list_date: None,
                delist_date: None,
            },
            SecurityMeta {
                code: "600510.SH".into(),
                name: "微盘丙".into(),
                exchange: "SSE".into(),
                industry: "房地产".into(),
                status: "active".into(),
                list_date: None,
                delist_date: None,
            },
        ];

        let mut bars: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
        for m in &secs {
            let mut mp = HashMap::new();
            let mut px = 10.0_f64;
            for (idx, &d) in days.iter().enumerate() {
                let is_last = idx + 1 == days.len();
                let (open, high, low, close, amt) =
                    if m.code == "000721.SZ" && idx >= days.len() - 3 {
                        let lim = (px * 1.10 * 100.0).round() / 100.0;
                        // Pinned one-word lock with tiny 0.9亿 volume
                        (lim, lim, lim, lim, 90_000_000.0)
                    } else if (m.code == "600749.SH" || m.code == "000888.SZ") && is_last {
                        let lim = (px * 1.10 * 100.0).round() / 100.0;
                        let amt_v = if m.code == "600749.SH" {
                            320_000_000.0
                        } else {
                            450_000_000.0
                        };
                        (px * 1.01, lim, px, lim, amt_v)
                    } else if m.industry == "房地产" && is_last {
                        let lim = (px * 1.10 * 100.0).round() / 100.0;
                        // Normal turnover microcap limit-up (open flat, 1.0亿)
                        (px, lim, px * 0.99, lim, 100_000_000.0)
                    } else {
                        (px, px * 1.01, px * 0.99, px, 200_000_000.0)
                    };
                px = close;
                mp.insert(
                    d,
                    CompactDailyBar {
                        open,
                        high,
                        low,
                        close,
                        adj_factor: 1.0,
                        volume: 1_000_000,
                        amount: amt,
                        turnover: Some(3.0),
                    },
                );
            }
            bars.insert(m.code.clone(), mp);
        }
        let mut idx_bars = HashMap::new();
        let mut sh = HashMap::new();
        for &d in &days {
            sh.insert(
                d,
                IndexDailyBar {
                    open: 3400.0,
                    high: 3410.0,
                    low: 3390.0,
                    close: 3400.0,
                    volume: 100_000_000,
                    amount: 5e11,
                },
            );
        }
        idx_bars.insert("000001.SH".into(), sh.clone());
        idx_bars.insert("000985.CSI".into(), sh);

        let as_of = chrono_tz::Asia::Shanghai
            .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc);
        let brief = build_daily_linkage_brief(
            today,
            today,
            as_of,
            &days,
            secs,
            &bars,
            &idx_bars,
            vec![],
            &[],
            &HashMap::new(),
        )
        .unwrap();

        let sw_soc = brief
            .all_sw_industries
            .iter()
            .find(|b| b.board_name == "社会服务")
            .unwrap();
        let trap_soc = sw_soc.trap.as_ref().unwrap();
        assert_eq!(trap_soc.one_word_limit_up_count, 1);
        assert_eq!(trap_soc.max_streak_in_board, 3);
        assert!(
            !trap_soc.flags.iter().any(|f| f.code == "microcap_only"),
            "pinned one-word lock must not trigger microcap_only: {:?}",
            trap_soc.flags
        );

        let sw_re = brief
            .all_sw_industries
            .iter()
            .find(|b| b.board_name == "房地产")
            .unwrap();
        let trap_re = sw_re.trap.as_ref().unwrap();
        assert_eq!(trap_re.one_word_limit_up_count, 0);
        assert!(
            trap_re.flags.iter().any(|f| f.code == "microcap_only"),
            "turnover microcap limit-ups must still trigger microcap_only: {:?}",
            trap_re.flags
        );

        let sent = brief.sentiment.as_ref().unwrap();
        assert_eq!(sent.ladder_camps.len(), 1);
        assert_eq!(sent.ladder_camps[0].camp_name, "大消费");
        assert_eq!(sent.ladder_camps[0].count_3plus, 1);
        assert_eq!(sent.ladder_camps[0].one_word_count, 1);
        assert_eq!(sent.ladder_camps[0].safe_high_count, 1);
        assert!(sent.ladder_stocks[0].is_one_word);
    }

    #[test]
    fn dynamic_three_tier_theme_attribution_handles_news_peer_and_independent() {
        let mut days = Vec::new();
        let mut cur = NaiveDate::from_ymd_opt(2026, 11, 20).unwrap();
        while days.len() < 15 {
            if cur.weekday().num_days_from_monday() < 5 {
                days.push(cur);
            }
            cur += chrono::Duration::days(1);
        }
        let today = *days.last().unwrap();

        let mk_sec = |code: &str, name: &str, ind: &str| SecurityMeta {
            code: code.into(),
            name: name.into(),
            exchange: if code.ends_with(".SH") { "SSE" } else { "SZSE" }.into(),
            industry: ind.into(),
            status: "active".into(),
            list_date: None,
            delist_date: None,
        };
        let secs = vec![
            mk_sec("000721.SZ", "西安饮食", "社会服务"),
            mk_sec("600749.SH", "西藏旅游", "社会服务"),
            mk_sec("000888.SZ", "峨眉山A", "社会服务"),
            mk_sec("002607.SZ", "中公教育", "社会服务"),
            mk_sec("002338.SZ", "奥普光电", "国防军工"),
            mk_sec("603360.SH", "百傲化学", "基础化工"),
            mk_sec("688502.SH", "茂莱光学", "电子"),
            mk_sec("603316.SH", "诚邦股份", "建筑装饰"),
            mk_sec("603000.SH", "园林甲", "建筑装饰"),
            mk_sec("603001.SH", "园林乙", "建筑装饰"),
        ];

        let mk_mem = |code: &str, name: &str| ConceptMemberInfo {
            code: code.into(),
            name: name.into(),
            is_core: false,
            weight: 1,
            assoc_desc: String::new(),
        };
        // Note: `职业教育` has FEWER members (3) than `旅游酒店` (4), so old static size-only
        // sorting picked `职业教育`; dynamic 3-tier attribution MUST pick `旅游酒店`!
        let cls_boards = vec![
            ConceptBoardDef {
                board_code: "cls_edu".into(),
                board_name: "职业教育".into(),
                track: SectorTrack::ClsConcept,
                members: vec![
                    mk_mem("000721.SZ", "西安饮食"),
                    mk_mem("002607.SZ", "中公教育"),
                    mk_mem("603000.SH", "园林甲"),
                ],
                official_index_code: None,
            },
            ConceptBoardDef {
                board_code: "cls_tour".into(),
                board_name: "旅游酒店".into(),
                track: SectorTrack::ClsConcept,
                members: vec![
                    mk_mem("000721.SZ", "西安饮食"),
                    mk_mem("600749.SH", "西藏旅游"),
                    mk_mem("000888.SZ", "峨眉山A"),
                    mk_mem("002607.SZ", "中公教育"),
                ],
                official_index_code: None,
            },
            ConceptBoardDef {
                board_code: "cls_litho".into(),
                board_name: "光刻机".into(),
                track: SectorTrack::ClsConcept,
                members: vec![
                    mk_mem("002338.SZ", "奥普光电"),
                    mk_mem("603360.SH", "百傲化学"),
                    mk_mem("688502.SH", "茂莱光学"),
                ],
                official_index_code: None,
            },
            ConceptBoardDef {
                board_code: "cls_garden".into(),
                board_name: "生态园林".into(),
                track: SectorTrack::ClsConcept,
                members: vec![
                    mk_mem("603316.SH", "诚邦股份"),
                    mk_mem("603000.SH", "园林甲"),
                    mk_mem("603001.SH", "园林乙"),
                ],
                official_index_code: None,
            },
        ];

        let mut bars: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
        for m in &secs {
            let mut mp = HashMap::new();
            let mut px = 10.0_f64;
            for (idx, &d) in days.iter().enumerate() {
                let is_last = idx + 1 == days.len();
                let is_lu_day = (m.code == "000721.SZ" && idx >= days.len() - 3)
                    || ((m.code == "002338.SZ" || m.code == "603360.SH" || m.code == "603316.SH")
                        && idx >= days.len() - 2)
                    || ((m.code == "600749.SH" || m.code == "000888.SZ") && is_last);
                let (open, high, low, close) = if is_lu_day {
                    let lim = (px * 1.10 * 100.0).round() / 100.0;
                    (px * 1.02, lim, px, lim)
                } else if (m.code == "603000.SH" || m.code == "603001.SH" || m.code == "002607.SZ")
                    && is_last
                {
                    let dn = (px * 0.97 * 100.0).round() / 100.0;
                    (px, px, dn, dn)
                } else {
                    (px, px * 1.01, px * 0.99, px)
                };
                px = close;
                mp.insert(
                    d,
                    CompactDailyBar {
                        open,
                        high,
                        low,
                        close,
                        adj_factor: 1.0,
                        volume: 1_000_000,
                        amount: 400_000_000.0,
                        turnover: Some(4.0),
                    },
                );
            }
            bars.insert(m.code.clone(), mp);
        }

        let mut idx_bars = HashMap::new();
        let mut sh = HashMap::new();
        for &d in &days {
            sh.insert(
                d,
                IndexDailyBar {
                    open: 3400.0,
                    high: 3410.0,
                    low: 3390.0,
                    close: 3400.0,
                    volume: 100_000_000,
                    amount: 5e11,
                },
            );
        }
        idx_bars.insert("000001.SH".into(), sh.clone());
        idx_bars.insert("000985.CSI".into(), sh);

        let pub_at = chrono_tz::Asia::Shanghai
            .from_local_datetime(&today.and_hms_opt(9, 35, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc);
        let as_of = chrono_tz::Asia::Shanghai
            .from_local_datetime(&today.and_hms_opt(21, 0, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc);
        let articles = vec![EnrichedNewsArticle {
            public_id: "nws_tour_1".into(),
            source: "cls".into(),
            published_at: pub_at,
            level: "C".into(),
            primary_topic: "行业动态".into(),
            title: "旅游酒店概念延续强势 西安饮食3连板".into(),
            content: "财联社电，旅游酒店概念走强，西安饮食3连板，西藏旅游、峨眉山A涨停。".into(),
        }];

        let brief = build_daily_linkage_brief(
            today,
            today,
            as_of,
            &days,
            secs,
            &bars,
            &idx_bars,
            cls_boards,
            &articles,
            &HashMap::new(),
        )
        .unwrap();

        let sent = brief.sentiment.as_ref().unwrap();
        let xian = sent
            .ladder_stocks
            .iter()
            .find(|s| s.security_id == "000721.SZ")
            .unwrap();
        assert_eq!(xian.primary_theme.as_deref(), Some("旅游酒店"));
        assert_eq!(xian.theme_evidence.as_deref(), Some("news_peer"));
        assert_eq!(xian.concepts.first().map(String::as_str), Some("旅游酒店"));

        let aopu = sent
            .ladder_stocks
            .iter()
            .find(|s| s.security_id == "002338.SZ")
            .unwrap();
        assert_eq!(aopu.primary_theme.as_deref(), Some("光刻机"));
        assert_eq!(aopu.theme_evidence.as_deref(), Some("peer_resonance"));

        let chengbang = sent
            .ladder_stocks
            .iter()
            .find(|s| s.security_id == "603316.SH")
            .unwrap();
        assert_eq!(chengbang.primary_theme.as_deref(), Some("独立逻辑"));
        assert_eq!(chengbang.theme_evidence.as_deref(), Some("independent"));

        // Verify Plan C dynamic theme_clusters: active themes first, independent last!
        assert!(
            sent.theme_clusters
                .iter()
                .any(|c| c.theme_name == "旅游酒店" && c.count_3plus == 1 && !c.is_independent)
        );
        assert!(
            sent.theme_clusters
                .iter()
                .any(|c| c.theme_name == "光刻机" && c.count_2plus == 2 && !c.is_independent)
        );
        let last_cluster = sent.theme_clusters.last().unwrap();
        assert!(last_cluster.is_independent);
        assert_eq!(last_cluster.theme_name, "独立逻辑");
        assert_eq!(last_cluster.count_2plus, 1);
    }
}
