//! Stage 4 (part 1a): Per-board metric container and authority-weighted catalyst scoring.
use crate::domain::{
    daily_brief::{BoardNewsItem, StockSnapshot, round6},
    market_catalog::ConceptMemberInfo,
    news_scoring::{AuthorityTier, diminishing_weighted_sum},
};
use std::collections::HashMap;

pub(super) struct BoardMetrics<'a> {
    pub active_mems: Vec<(&'a ConceptMemberInfo, &'a StockSnapshot)>,
    pub up_n: usize,
    pub lu_n: usize,
    pub lu_non_st_n: usize,
    pub one_word_lu_n: usize,
    pub cont_lu_non_st_n: usize,
    pub max_streak_in_board: usize,
    pub lu_amts_yi: Vec<f64>,
    pub traded_lu_amts_yi: Vec<f64>,
    pub broken_lu_n: usize,
    pub s5_n: usize,
    pub amt_sum: f64,
    pub active_big_cap_count: usize,
    pub late_raid_lu_n: usize,
    pub minute_obs_lu_n: usize,
    pub fade_amt: f64,
    pub sum_20d: f64,
    pub cnt_20d: usize,
    pub above_ma20_n: usize,
    pub ma20_obs_n: usize,
    pub weighted_board_ret: Option<f64>,
    pub core_close_pos: Option<f64>,
    pub board_ret: Option<f64>,
    pub pre_ret_3d: Option<f64>,
    pub pre_ret_5d: Option<f64>,
    pub board_amt_ratio: Option<f64>,
    pub amount_ratio_3d_avg: Option<f64>,
    pub down_day_alpha_5d: Option<f64>,
    pub excess_ret: Option<f64>,
    pub weighted_excess_ret: Option<f64>,
    pub excess_ret_5d: Option<f64>,
    pub market_amount_share: f64,
    pub high_20d_amt_ratio: Option<f64>,
    pub high_pos_support_ratio: Option<f64>,
    pub big_loss_amt_ratio: f64,
    pub top3_ret_5d: Option<f64>,
    pub limit_up_strength: f64,
    pub streak_strength: f64,
    pub up_ratio: Option<f64>,
    pub breadth_raw: Option<f64>,
    pub news_list: Vec<BoardNewsItem>,
    pub daytime_news_count: usize,
    pub daytime_b_count: usize,
    pub evening_news_count: usize,
    pub evening_b_count: usize,
    pub daytime_catalyst_weight: f64,
    pub evening_catalyst_weight: f64,
    pub policy_backing_score: f64,
    pub policy_backing_label: Option<String>,
    pub policy_backing_tier: Option<AuthorityTier>,
    pub catalyst_raw: f64,
}

pub(super) struct BoardCatalystScores {
    pub news_list: Vec<BoardNewsItem>,
    pub daytime_news_count: usize,
    pub daytime_b_count: usize,
    pub evening_news_count: usize,
    pub evening_b_count: usize,
    pub daytime_catalyst_weight: f64,
    pub evening_catalyst_weight: f64,
    pub policy_backing_score: f64,
    pub policy_backing_label: Option<String>,
    pub policy_backing_tier: Option<AuthorityTier>,
    pub catalyst_raw: f64,
}

pub(super) fn board_news_item_weight(n: &BoardNewsItem) -> f64 {
    n.effective_weight.unwrap_or_else(|| {
        n.authority_tier.map(AuthorityTier::weight).unwrap_or(
            if matches!(n.level.as_str(), "A" | "B") {
                1.8
            } else {
                0.5
            },
        )
    })
}

pub(super) fn compute_board_catalyst_scores(
    b_idx: usize,
    board_code: &str,
    news_map: &HashMap<usize, Vec<BoardNewsItem>>,
    policy_backing_by_board: &HashMap<String, (f64, String, AuthorityTier)>,
) -> BoardCatalystScores {
    let news_list = news_map.get(&b_idx).cloned().unwrap_or_default();
    let daytime_news_count = news_list
        .iter()
        .filter(|n| n.session_phase == "daytime_catalyst")
        .count();
    let daytime_b_count = news_list
        .iter()
        .filter(|n| n.session_phase == "daytime_catalyst" && matches!(n.level.as_str(), "A" | "B"))
        .count();
    let evening_news_count = news_list
        .iter()
        .filter(|n| n.session_phase == "evening_after_close")
        .count();
    let evening_b_count = news_list
        .iter()
        .filter(|n| {
            n.session_phase == "evening_after_close" && matches!(n.level.as_str(), "A" | "B")
        })
        .count();
    let daytime_weights: Vec<f64> = news_list
        .iter()
        .filter(|n| n.session_phase == "daytime_catalyst")
        .map(board_news_item_weight)
        .collect();
    let evening_weights: Vec<f64> = news_list
        .iter()
        .filter(|n| n.session_phase == "evening_after_close")
        .map(board_news_item_weight)
        .collect();
    let all_weights: Vec<f64> = news_list.iter().map(board_news_item_weight).collect();
    let daytime_catalyst_weight = diminishing_weighted_sum(&daytime_weights);
    let evening_catalyst_weight = diminishing_weighted_sum(&evening_weights);
    let instant_catalyst = diminishing_weighted_sum(&all_weights);

    let (policy_backing_score, policy_backing_label, policy_backing_tier) =
        match policy_backing_by_board.get(board_code) {
            Some((sc, lbl, tier)) => (*sc, Some(lbl.clone()), Some(*tier)),
            None => (0.0, None, None),
        };
    // Pure upward authority weighting (all baselines positive) + cross-day structural policy backing.
    // Feeds into the 10% `catalyst_score` slot (90% market-driven heat split remains unchanged).
    let catalyst_raw = round6(instant_catalyst + 0.35 * policy_backing_score);

    BoardCatalystScores {
        news_list,
        daytime_news_count,
        daytime_b_count,
        evening_news_count,
        evening_b_count,
        daytime_catalyst_weight,
        evening_catalyst_weight,
        policy_backing_score,
        policy_backing_label,
        policy_backing_tier,
        catalyst_raw,
    }
}
