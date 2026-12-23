//! Serialized scorecard input summaries, Guardian status enums, and response DTOs.
use super::is_false;
use crate::domain::news_scoring::AuthorityTier;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScorecardBoardRef {
    pub board_code: String,
    pub board_name: String,
    pub rank: usize,
    pub board_amount_billion_cny: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trap_verdict: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trap_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top_authority_tier: Option<AuthorityTier>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub front_run_risk: bool,
    /// Deduped `(security_id, security_name)` pairs (`top_stocks[..12]` + `weak_stocks[..4]`).
    pub members: Vec<(String, String)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScorecardCarrierRef {
    pub security_id: String,
    pub security_name: String,
    pub board_name: String,
    pub board_rank: usize,
    #[serde(default, skip_serializing_if = "is_false")]
    pub board_has_one_word: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_one_word: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streak_days: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seal_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seal_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_board_count: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turnover_health: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_theme_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal_quality: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub carrier_note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anomaly_status: Option<String>,
    pub amount_billion_cny: f64,
}

/// Compact (~4-6 KB/day) inline summary stored inside `daily_brief.sentiment_summary["scorecard"]`
/// so 2-year (500-day) scorecard queries never decompress ~1 GB of `brief_json` TOAST blobs.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScorecardDaySummary {
    pub market_session_date: NaiveDate,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub equal_weight_mean_ret: Option<f64>,
    #[serde(default)]
    pub has_minute_data: bool,
    pub top10_board_codes: Vec<String>,
    pub mainline_top5: Vec<ScorecardBoardRef>,
    pub evening_top5: Vec<ScorecardBoardRef>,
    pub carriers: Vec<ScorecardCarrierRef>,
}

#[derive(Clone, Copy, Debug)]
pub struct ScorecardBar {
    pub open: f64,
    pub high: f64,
    pub close: f64,
    pub adj_factor: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuardianVerdict {
    Healthy,
    Watch,
    Retired,
    Insufficient,
}

impl GuardianVerdict {
    pub fn label_cn(self) -> &'static str {
        match self {
            Self::Healthy => "生态有效",
            Self::Watch => "观察退化",
            Self::Retired => "暂缓失效",
            Self::Insufficient => "样本不足",
        }
    }
}

/// Out-of-Sample Style Degradation Guardian comparing recent 40 sessions against prior baseline
/// (RFC-0012 §2.2). Strictly caps verdict at `Watch` whenever `incomplete_data == true`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BucketGuardianStatus {
    pub verdict: GuardianVerdict,
    pub label: String,
    pub recent_window_sessions: usize,
    pub recent_sample_count: usize,
    pub baseline_sample_count: usize,
    pub recent_win_rate_1d: Option<f64>,
    pub baseline_win_rate_1d: Option<f64>,
    pub recent_close_ret_1d_median: Option<f64>,
    pub baseline_close_ret_1d_median: Option<f64>,
    pub recent_big_drawdown_rate_1d: Option<f64>,
    pub incomplete_data: bool,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ScorecardRegimeFilter {
    #[default]
    All,
    Attack,
    Thermometer,
    Defense,
}

impl ScorecardRegimeFilter {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "attack" | "进攻" => Self::Attack,
            "thermometer" | "probe" | "温度计" => Self::Thermometer,
            "defense" | "防守" => Self::Defense,
            _ => Self::All,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Attack => "attack",
            Self::Thermometer => "thermometer",
            Self::Defense => "defense",
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct GuardianSliceStats {
    pub sample_count: usize,
    pub win_rate_1d: Option<f64>,
    pub close_ret_1d_median: Option<f64>,
    pub big_drawdown_rate_1d: Option<f64>,
    pub sessions_in_slice: usize,
}

/// Pure RFC-0012 §2.2 Style Guardian verdict evaluator.

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScorecardBucket {
    pub key: String,
    pub label: String,
    pub group_hint: String,
    pub sample_count: usize,
    pub sample_count_3d: usize,
    pub open_premium_1d_median: Option<f64>,
    pub close_ret_1d_median: Option<f64>,
    pub excess_ret_1d_median: Option<f64>,
    pub win_rate_1d: Option<f64>,
    pub upgrade_or_retain_rate_1d: Option<f64>,
    pub close_ret_3d_median: Option<f64>,
    pub max_gain_3d_median: Option<f64>,
    pub big_drawdown_rate_1d: Option<f64>,
    pub small_sample_warning: bool,
    pub win_count: usize,
    pub flat_count: usize,
    pub fail_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guardian: Option<BucketGuardianStatus>,
    /// Actual historical samples belonging to this exact rule bucket (newest first, capped at 60).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cases: Vec<RecentSignalCase>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RecentSignalCase {
    pub signal_date: NaiveDate,
    pub outcome_1d_date: NaiveDate,
    /// `"mainline_board"` | `"evening_board"` | `"startup_carrier"`
    pub kind: String,
    pub name: String,
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub board_name: Option<String>,
    pub signal_tag: String,
    pub open_premium_1d: Option<f64>,
    pub close_ret_1d: Option<f64>,
    pub excess_ret_1d: Option<f64>,
    pub close_ret_3d: Option<f64>,
    pub max_gain_3d: Option<f64>,
    pub retained_or_upgraded_1d: bool,
    /// `"兑现"` | `"平庸"` | `"证伪"`
    pub verdict: String,
}

fn default_regime_all() -> String {
    "all".into()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SignalScorecardResponse {
    pub window_days: usize,
    #[serde(default = "default_regime_all")]
    pub regime_filter: String,
    pub evaluated_sessions: usize,
    #[serde(default)]
    pub minute_sessions: usize,
    pub date_from: Option<NaiveDate>,
    pub date_to: Option<NaiveDate>,
    pub price_outcomes_available: bool,
    pub total_board_signals: usize,
    pub total_carrier_signals: usize,
    pub mainline_buckets: Vec<ScorecardBucket>,
    pub evening_buckets: Vec<ScorecardBucket>,
    pub carrier_buckets: Vec<ScorecardBucket>,
    pub recent_cases: Vec<RecentSignalCase>,
    pub disclosure: String,
}
