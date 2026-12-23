//! Serialized stock search, K-line, news timeline, mainline hit, and X-Ray response DTOs.
use crate::domain::{anomaly::StockAnomalyMonitor, daily_brief::RecognitionProfile};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;

pub(super) fn round6(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        let r = (v * 1_000_000.0).round() / 1_000_000.0;
        if r == 0.0 { 0.0 } else { r }
    }
}

pub(super) fn round_opt(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite()).map(round6)
}

#[derive(Clone, Debug, Serialize)]
pub struct StockSearchHit {
    pub security_id: String,
    pub security_name: String,
    pub industry: String,
    pub core_concepts: Vec<String>,
    pub concept_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct StockConceptMembership {
    pub board_code: String,
    pub board_name: String,
    pub is_core: bool,
    pub weight: i32,
    pub assoc_desc: String,
    pub member_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct StockKlinePoint {
    pub session_date: NaiveDate,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: i64,
    pub amount_billion_cny: f64,
    pub turnover: Option<f64>,
    pub daily_ret: Option<f64>,
    pub ma5: Option<f64>,
    pub ma20: Option<f64>,
    pub is_limit_up_approx: bool,
    pub news_count: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct StockNewsItem {
    pub public_id: String,
    pub published_at: DateTime<Utc>,
    pub published_at_shanghai: String,
    pub session_date: NaiveDate,
    pub level: String,
    pub primary_topic: String,
    pub title: String,
    pub content_excerpt: String,
    pub is_recap: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct StockMainlineHit {
    pub report_date: NaiveDate,
    pub board_code: String,
    pub board_name: String,
    pub board_rank: usize,
    pub heat_score: Option<f64>,
    pub daily_ret: Option<f64>,
    pub ret_5d: Option<f64>,
    pub amount_billion_cny: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct StockXrayResponse {
    pub security_id: String,
    pub security_name: String,
    pub industry: String,
    pub exchange: String,
    pub latest_session: Option<NaiveDate>,
    pub latest_close: Option<f64>,
    pub daily_ret: Option<f64>,
    pub ret_5d: Option<f64>,
    pub ret_20d: Option<f64>,
    pub amount_billion_cny: Option<f64>,
    pub amount_ratio_20d: Option<f64>,
    pub turnover: Option<f64>,
    pub kline_available: bool,
    pub streak_days: usize,
    pub touched_limit_up_broken: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anomaly: Option<StockAnomalyMonitor>,
    pub kline_bars: Vec<StockKlinePoint>,
    pub concepts: Vec<StockConceptMembership>,
    pub news_items: Vec<StockNewsItem>,
    pub mainline_hits: Vec<StockMainlineHit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recognition_60d: Option<RecognitionProfile>,
}

pub(super) fn finite_median(vals: &[f64]) -> Option<f64> {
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
