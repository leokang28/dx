//! Market-wide pulse, sentiment, ladder, anomaly watch, and mainline family DTOs.
use super::is_false;
use crate::domain::anomaly::StockAnomalyMonitor;
use serde::{Deserialize, Serialize};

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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub co_themes: Vec<String>,
    /// `"news_peer"` | `"news_direct"` | `"dual_resonance"` | `"time_peer"` | `"peer_resonance"` | `"independent"`
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_evidence: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub theme_evidence_detail: Option<String>,
    pub dev_10d: Option<f64>,
    pub dev_30d: Option<f64>,
    pub next_day_headroom_10d: Option<f64>,
    pub next_day_headroom_30d: Option<f64>,
    pub anomaly_status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub float_cap_yi: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turnover_pct: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turnover_health: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seal_time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open_board_count: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seal_quality: Option<String>,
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

/// Industry clustering of full-market Top-30 highest-turnover stocks (capacity-core radar).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Top30IndustryCluster {
    pub industry: String,
    pub count: usize,
    pub up_count: usize,
    pub total_amount_yi: f64,
    pub avg_ret: Option<f64>,
    pub top_stocks: Vec<String>,
}

/// 10cm / 20cm / 30cm elasticity split & broad style regime (large-cap vs small-cap vs dividend).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StyleSplitMetrics {
    pub board_10cm_lu_count: usize,
    pub board_20cm_lu_count: usize,
    pub board_30cm_lu_count: usize,
    pub board_10cm_mean_ret: Option<f64>,
    pub board_20cm_mean_ret: Option<f64>,
    pub board_30cm_mean_ret: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub csi300_ret: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gz2000_ret: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dividend_ret: Option<f64>,
    pub style_regime: String,
    pub style_reason: String,
}

/// Deduplicated independent mainline family grouping overlapping CLS concept boards
/// that share the same top leaders / limit-up pool (prevents sub-concept double-counting).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MainlineFamily {
    pub family_name: String,
    pub anchor_board_code: String,
    pub anchor_heat: f64,
    pub anchor_amount_yi: f64,
    pub unique_limit_up_count: usize,
    pub max_streak: usize,
    pub member_boards: Vec<String>,
    pub member_board_codes: Vec<String>,
    pub top_leaders: Vec<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inflection_node: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_broken_repair_rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_broken_avg_ret: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prev_high_broken_rebound_rate: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub breakout_candidates: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style_split: Option<StyleSplitMetrics>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub top30_clusters: Vec<Top30IndustryCluster>,
    pub ladder_stocks: Vec<ConsecutiveBoardStock>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub theme_clusters: Vec<DynamicThemeCluster>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ladder_camps: Vec<LadderCampSummary>,
    pub broken_high_stocks: Vec<ConsecutiveBoardStock>,
    pub big_loss_stocks: Vec<BigLossStockItem>,
    pub anomaly_watch: Vec<AnomalyWatchItem>,
}
