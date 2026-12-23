//! Stage 4b (part 2): Dynamic theme clusters, SW ladder camps, stage/inflection classification, and style split.
use super::sentiment_scan::SentimentScanOutput;
use crate::domain::daily_brief::{
    BoardLinkageSnapshot, ConsecutiveBoardStock, DynamicThemeCluster, LadderCampSummary,
    MarketPulse, MarketSentiment, StyleSplitMetrics, classify_sentiment_stage, finite_mean,
    macro_camp_for_sw_industry, round_opt, round6,
};
use std::collections::HashMap;

pub(super) fn assemble_market_sentiment(
    scan: SentimentScanOutput,
    cls_all: &[BoardLinkageSnapshot],
    market_pulse: &MarketPulse,
    previous_stage_opt: Option<&'static str>,
    csi300_ret: Option<f64>,
    gz2000_ret: Option<f64>,
    dividend_ret: Option<f64>,
) -> MarketSentiment {
    let cls_snap_by_code: HashMap<&str, &BoardLinkageSnapshot> =
        cls_all.iter().map(|b| (b.board_code.as_str(), b)).collect();
    let SentimentScanOutput {
        max_streak,
        first_board_count,
        continuous_board_count,
        broken_limit_up_count,
        big_loss_count,
        prev_lu_open,
        prev_lu_close,
        prev_lu_win,
        prev_first_total,
        prev_first_upgraded,
        prev_cont_close,
        prev_cont_upgraded,
        broken_high_rets,
        mut ladder_stocks,
        mut broken_high_stocks,
        mut big_loss_stocks,
        mut anomaly_watch,
        top30_amount_avg_ret,
        top30_amount_win_rate,
        top30_clusters,
        b10_lu,
        b20_lu,
        b30_lu,
        b10_rets,
        b20_rets,
        b30_rets,
        prev_broken_rets,
        prev_broken_wins,
        prev_high_broken_total,
        prev_high_broken_rebound,
    } = scan;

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
    let prev_broken_avg_ret = finite_mean(&prev_broken_rets);
    let prev_broken_repair_rate = if !prev_broken_rets.is_empty() {
        Some((prev_broken_wins as f64) / (prev_broken_rets.len() as f64))
    } else {
        None
    };
    let prev_high_broken_rebound_rate = if prev_high_broken_total > 0 {
        Some((prev_high_broken_rebound as f64) / (prev_high_broken_total as f64))
    } else {
        None
    };

    let (stage, reason) = classify_sentiment_stage(
        market_pulse.traded_stocks,
        market_pulse.up_count,
        non_st_lu,
        max_streak,
        broken_board_rate,
        big_loss_count,
        prev_limit_up_close_ret,
        prev_continuous_close_ret,
        broken_high_streak_avg_ret,
        first_to_second_rate,
    );

    let inflection_node = match (previous_stage_opt, stage) {
        (_, "冰点") => Some("极致冰点·盯破局".to_string()),
        (Some("冰点" | "退潮核按钮"), "修复升温" | "主升活跃" | "高潮分歧") => {
            Some("冰点首日修复·破局节点".to_string())
        }
        (Some("主升活跃"), "高潮分歧") => Some("主升首次分歧".to_string()),
        (Some("主升活跃"), "主升活跃")
            if non_st_lu >= 90 || first_to_second_rate.is_some_and(|r| r >= 0.30) =>
        {
            Some("高潮加速警惕".to_string())
        }
        (Some("主升活跃" | "高潮分歧" | "修复升温"), "退潮核按钮") => {
            Some("退潮确认·防守".to_string())
        }
        (Some("退潮核按钮"), "退潮核按钮") => Some("持续退潮寻底".to_string()),
        _ => None,
    };

    let breakout_candidates: Vec<String> = if matches!(
        inflection_node.as_deref(),
        Some("极致冰点·盯破局" | "冰点首日修复·破局节点")
    ) {
        ladder_stocks
            .iter()
            .filter(|s| s.streak_days >= 2 && s.theme_evidence.as_deref() != Some("independent"))
            .take(3)
            .map(|s| {
                let seal = s
                    .first_seal_time
                    .as_deref()
                    .map(|t| format!("·{t}"))
                    .unwrap_or_default();
                let th = s.primary_theme.as_deref().unwrap_or("");
                format!("{}({}板{seal}·{th})", s.security_name, s.streak_days)
            })
            .collect()
    } else {
        Vec::new()
    };

    let b10_mean = finite_mean(&b10_rets);
    let b20_mean = finite_mean(&b20_rets);
    let b30_mean = finite_mean(&b30_rets);
    let (style_regime, style_reason) = {
        let plu = prev_limit_up_close_ret.unwrap_or(0.0);
        let t30 = top30_amount_avg_ret.unwrap_or(0.0);
        let div_r = dividend_ret.unwrap_or(0.0);
        let m10 = b10_mean.unwrap_or(0.0);
        let m20 = b20_mean.unwrap_or(0.0);
        if plu >= 0.01 && t30 <= -0.015 {
            (
                "大小撕裂·小盘连板强/容量崩",
                format!(
                    "昨涨停{:+.1}%但成交Top30均跌{:+.1}%（10cm涨停{b10_lu} vs 20cm涨停{b20_lu}）",
                    plu * 100.0,
                    t30 * 100.0
                ),
            )
        } else if t30 >= 0.015 && plu <= -0.005 {
            (
                "大小撕裂·容量抱团/连板弱",
                format!(
                    "成交Top30均涨{:+.1}%但昨涨停{:+.1}%，资金集中大票趋势中军",
                    t30 * 100.0,
                    plu * 100.0
                ),
            )
        } else if t30 >= 0.015 && plu >= 0.01 {
            (
                "大小共振·主线全面活跃",
                format!(
                    "成交Top30({:+.1}%)与连板({:+.1}%)双双走强，容量与情绪共振",
                    t30 * 100.0,
                    plu * 100.0
                ),
            )
        } else if b20_lu >= 12 || (m20 - m10 >= 0.008 && b20_lu >= 6) {
            (
                "20cm弹性主导",
                format!(
                    "20cm涨停{b20_lu}家、均值{:+.2}%显著跑赢10cm({:+.2}%)",
                    m20 * 100.0,
                    m10 * 100.0
                ),
            )
        } else if dividend_ret.is_some()
            && div_r >= 0.005
            && gz2000_ret.is_some_and(|g| div_r - g >= 0.012)
        {
            (
                "红利防御避险",
                format!(
                    "中证红利{:+.2}%明显跑赢国证2000({:+.2}%)，风险偏好收缩",
                    div_r * 100.0,
                    gz2000_ret.unwrap_or(0.0) * 100.0
                ),
            )
        } else if b10_lu >= 35 && b20_lu <= 5 && m10 > m20 + 0.004 {
            (
                "10cm主板连板主导",
                format!(
                    "主板10cm涨停{b10_lu}家(均{:+.2}%)远强于20cm({b20_lu}家,均{:+.2}%)",
                    m10 * 100.0,
                    m20 * 100.0
                ),
            )
        } else {
            (
                "风格均衡轮动",
                format!(
                    "Top30均值{:+.1}% · 10cm涨停{b10_lu} / 20cm涨停{b20_lu}",
                    t30 * 100.0
                ),
            )
        }
    };
    let style_split = Some(StyleSplitMetrics {
        board_10cm_lu_count: b10_lu,
        board_20cm_lu_count: b20_lu,
        board_30cm_lu_count: b30_lu,
        board_10cm_mean_ret: round_opt(b10_mean),
        board_20cm_mean_ret: round_opt(b20_mean),
        board_30cm_mean_ret: round_opt(b30_mean),
        csi300_ret: round_opt(csi300_ret),
        gz2000_ret: round_opt(gz2000_ret),
        dividend_ret: round_opt(dividend_ret),
        style_regime: style_regime.into(),
        style_reason,
    });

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
        previous_stage: previous_stage_opt.map(str::to_string),
        inflection_node,
        prev_broken_repair_rate: round_opt(prev_broken_repair_rate),
        prev_broken_avg_ret: round_opt(prev_broken_avg_ret),
        prev_high_broken_rebound_rate: round_opt(prev_high_broken_rebound_rate),
        breakout_candidates,
        style_split,
        top30_clusters,
        ladder_stocks,
        theme_clusters,
        ladder_camps,
        broken_high_stocks,
        big_loss_stocks,
        anomaly_watch,
    }
}
