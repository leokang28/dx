//! Stage 4 (part 3): White-box trap analysis, board snapshot assembly, and 5-dimension heat scoring.
use super::{board_stats::compute_board_metrics, board_stocks::build_board_news_and_stocks};
use crate::domain::{
    daily_brief::{
        BoardLinkageSnapshot, BoardNewsItem, BoardTrapAnalysis, RawHeatMetrics, StockSnapshot,
        TrapFlag, attach_heat_scores_with_policy, finite_median, round_opt, round6,
    },
    market_catalog::{BoardKeywordIndex, CompactDailyBar, IndexDailyBar},
    news_scoring::AuthorityTier,
    policy_config::DxPolicyConfig,
};
use chrono::{NaiveDate, Timelike};
use std::collections::{BTreeSet, HashMap};

pub(super) struct BoardBuildContext<'a> {
    pub market_session_date: NaiveDate,
    pub t0_pos: usize,
    pub open_days: &'a [NaiveDate],
    pub bars_by_sec: &'a HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
    pub index_bars: &'a HashMap<String, HashMap<NaiveDate, IndexDailyBar>>,
    pub stock_snaps: &'a HashMap<String, StockSnapshot>,
    pub bench_day_rets: &'a HashMap<NaiveDate, f64>,
    pub recent5_start: usize,
    pub eq_mean_5d: Option<f64>,
    pub total_amount_cny: f64,
    pub stock_relevance_map: &'a HashMap<(String, String), (f64, String)>,
    pub mentioned_stocks_today: &'a BTreeSet<String>,
    pub policy_backing_by_board: &'a HashMap<String, (f64, String, AuthorityTier)>,
    pub policy: &'a DxPolicyConfig,
}

pub(super) fn build_board_snaps(
    ctx: &BoardBuildContext<'_>,
    b_index: &BoardKeywordIndex,
    news_map: &HashMap<usize, Vec<BoardNewsItem>>,
    bench_ret: Option<f64>,
) -> Vec<BoardLinkageSnapshot> {
    let market_session_date = ctx.market_session_date;
    let mut out = Vec::with_capacity(b_index.boards.len());
    let mut raw_heat = Vec::with_capacity(b_index.boards.len());
    for (b_idx, b) in b_index.boards.iter().enumerate() {
        let Some(mut bm) = compute_board_metrics(ctx, b_idx, b, news_map, bench_ret) else {
            continue;
        };
        let stocks_out = build_board_news_and_stocks(
            ctx,
            b,
            &mut bm.active_mems,
            &mut bm.news_list,
            bm.policy_backing_tier,
            bm.max_streak_in_board,
        );
        let BoardStocksOutputFields {
            clarification_count,
            notice_risk_count,
            top_authority_tier,
            ignition_leaders,
            top_stocks,
            weak_stocks,
        } = BoardStocksOutputFields::from(stocks_out);
        let active_mems = bm.active_mems;
        let up_n = bm.up_n;
        let lu_n = bm.lu_n;
        let lu_non_st_n = bm.lu_non_st_n;
        let one_word_lu_n = bm.one_word_lu_n;
        let cont_lu_non_st_n = bm.cont_lu_non_st_n;
        let max_streak_in_board = bm.max_streak_in_board;
        let lu_amts_yi = bm.lu_amts_yi;
        let traded_lu_amts_yi = bm.traded_lu_amts_yi;
        let broken_lu_n = bm.broken_lu_n;
        let s5_n = bm.s5_n;
        let amt_sum = bm.amt_sum;
        let active_big_cap_count = bm.active_big_cap_count;
        let late_raid_lu_n = bm.late_raid_lu_n;
        let minute_obs_lu_n = bm.minute_obs_lu_n;
        let fade_amt = bm.fade_amt;
        let sum_20d = bm.sum_20d;
        let cnt_20d = bm.cnt_20d;
        let above_ma20_n = bm.above_ma20_n;
        let ma20_obs_n = bm.ma20_obs_n;
        let weighted_board_ret = bm.weighted_board_ret;
        let core_close_pos = bm.core_close_pos;
        let board_ret = bm.board_ret;
        let pre_ret_3d = bm.pre_ret_3d;
        let pre_ret_5d = bm.pre_ret_5d;
        let board_amt_ratio = bm.board_amt_ratio;
        let amount_ratio_3d_avg = bm.amount_ratio_3d_avg;
        let down_day_alpha_5d = bm.down_day_alpha_5d;
        let excess_ret = bm.excess_ret;
        let weighted_excess_ret = bm.weighted_excess_ret;
        let excess_ret_5d = bm.excess_ret_5d;
        let market_amount_share = bm.market_amount_share;
        let high_20d_amt_ratio = bm.high_20d_amt_ratio;
        let high_pos_support_ratio = bm.high_pos_support_ratio;
        let big_loss_amt_ratio = bm.big_loss_amt_ratio;
        let top3_ret_5d = bm.top3_ret_5d;
        let limit_up_strength = bm.limit_up_strength;
        let streak_strength = bm.streak_strength;
        let up_ratio = bm.up_ratio;
        let breadth_raw = bm.breadth_raw;
        let news_list = bm.news_list;
        let daytime_news_count = bm.daytime_news_count;
        let daytime_b_count = bm.daytime_b_count;
        let evening_news_count = bm.evening_news_count;
        let evening_b_count = bm.evening_b_count;
        let daytime_catalyst_weight = bm.daytime_catalyst_weight;
        let evening_catalyst_weight = bm.evening_catalyst_weight;
        let policy_backing_score = bm.policy_backing_score;
        let policy_backing_label = bm.policy_backing_label;
        let catalyst_raw = bm.catalyst_raw;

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
        let limit_up_median_amt_yi = traded_lu_median_amt_yi.or_else(|| finite_median(&lu_amts_yi));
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
        // Keep only empirically grounded, objective intraday/microstructure trap flags;
        // removed `front_run_dump` (misflagged normal 3d mainlines) and `bear_bounce`
        // (misflagged bottom-reversal first-wave mainlines).
        let board_amt_yi = amt_sum / 1e8;
        if active_big_cap_count == 0
            && ((traded_lu_amts_yi.len() >= 2 && traded_lu_median_amt_yi.is_some_and(|m| m < 3.0))
                || (bret >= 0.015 && board_amt_yi < 80.0 && one_word_lu_n == 0))
        {
            trap_flags.push(TrapFlag {
                code: "microcap_only".into(),
                label: "微盘轮动".into(),
                severity: "medium".into(),
                detail: format!(
                    "缺少真实大容量领涨（流通≥120亿且成交≥15亿，或无流通数据时成交≥20亿），换手涨停中位成交额仅{}，大资金未明显切入",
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
        if minute_obs_lu_n >= 1 && late_raid_lu_n * 2 >= minute_obs_lu_n {
            trap_flags.push(TrapFlag {
                code: "late_raid_pulse".into(),
                label: "尾盘偷袭".into(),
                severity: "high".into(),
                detail: format!(
                    "换手涨停中 {late_raid_lu_n}/{minute_obs_lu_n} 家在14:15后封板或尾盘放量偷袭，谨防量化套利次日低开"
                ),
            });
        }
        let has_code = |c: &str| trap_flags.iter().any(|f| f.code == c);
        let high_cnt = trap_flags.iter().filter(|f| f.severity == "high").count();
        let med_cnt = trap_flags.iter().filter(|f| f.severity == "medium").count();
        // P0-5: Distinguish high-capacity mainline turnover divergence ("买在分歧")
        // using relative market turnover share (>=2.0%, regime-invariant across 2023-2026)
        // instead of a stale 150亿 absolute threshold.
        let is_core_mainline_divergence = market_amount_share >= 0.020
            && (max_streak_in_board >= 2 || lu_non_st_n >= 4)
            && !has_code("broken_leaders")
            && !has_code("microcap_only")
            && !has_code("late_raid_pulse")
            && has_code("intraday_fade")
            && core_close_pos.is_none_or(|cp| cp >= 0.35);
        let (trap_verdict, trap_label) = if is_core_mainline_divergence {
            ("healthy_divergence", "主线分歧·盯承接")
        } else if high_cnt >= 2 || (high_cnt >= 1 && med_cnt >= 1) {
            ("trap_warning", "脉冲证伪·防一日游")
        } else if high_cnt == 1 || med_cnt >= 2 {
            ("caution", "分歧预警")
        } else {
            ("clean", "承接稳健")
        };
        let high_streak_divergence = trap_verdict != "clean" && max_streak_in_board >= 3;
        let capacity_tier = if market_amount_share >= 0.020 {
            Some("core_mainline".to_string())
        } else if market_amount_share >= 0.010 {
            Some("mid_branch".to_string())
        } else {
            Some("micro_branch".to_string())
        };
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
            daytime_catalyst_weight: (daytime_catalyst_weight > 0.0)
                .then_some(daytime_catalyst_weight),
            evening_catalyst_weight: (evening_catalyst_weight > 0.0)
                .then_some(evening_catalyst_weight),
            policy_backing_score: (policy_backing_score > 0.0).then_some(policy_backing_score),
            policy_backing_label,
            top_authority_tier,
            clarification_count,
            notice_risk_count,
            heat: None,
            trap: Some(trap),
            capacity_tier,
            ignition_leaders,
            top_stocks,
            weak_stocks,
            latest_news: news_list,
        });
        raw_heat.push(RawHeatMetrics {
            weighted_board_ret,
            weighted_excess_ret,
            excess_ret_5d,
            down_day_alpha_5d,
            breadth_raw,
            amount_ratio_20d: board_amt_ratio,
            amount_ratio_3d_avg,
            market_amount_share,
            cont_lu_non_st_n,
            active_big_cap_count,
            top3_ret_5d,
            limit_up_strength,
            streak_strength,
            high_20d_amt_ratio,
            core_close_pos,
            high_pos_support_ratio,
            big_loss_amt_ratio,
            catalyst_raw,
            policy_backing_score,
        });
    }
    attach_heat_scores_with_policy(
        &mut out,
        &raw_heat,
        ctx.total_amount_cny / 1e8,
        &ctx.policy.heat_weights,
    );
    out
}

struct BoardStocksOutputFields {
    clarification_count: usize,
    notice_risk_count: usize,
    top_authority_tier: Option<AuthorityTier>,
    ignition_leaders: Vec<String>,
    top_stocks: Vec<crate::domain::daily_brief::BoardStockRankRow>,
    weak_stocks: Vec<crate::domain::daily_brief::BoardStockRankRow>,
}

impl From<super::board_stocks::BoardStocksOutput> for BoardStocksOutputFields {
    fn from(v: super::board_stocks::BoardStocksOutput) -> Self {
        Self {
            clarification_count: v.clarification_count,
            notice_risk_count: v.notice_risk_count,
            top_authority_tier: v.top_authority_tier,
            ignition_leaders: v.ignition_leaders,
            top_stocks: v.top_stocks,
            weak_stocks: v.weak_stocks,
        }
    }
}
