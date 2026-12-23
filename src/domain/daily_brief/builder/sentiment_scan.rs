//! Stage 4b (part 1): Full-market stock scan for ladder, broken boards, big-loss, anomaly watch, and Top-30 capacity clusters.
use super::theme_scoring::DynamicAttribution;
use crate::domain::{
    daily_brief::{
        AnomalyWatchItem, BigLossStockItem, ConsecutiveBoardStock, StockSnapshot,
        Top30IndustryCluster, finite_mean, round_opt, round6,
    },
    microstructure::classify_turnover_health,
};
use std::collections::HashMap;

pub(super) struct SentimentScanOutput {
    pub max_streak: usize,
    pub first_board_count: usize,
    pub continuous_board_count: usize,
    pub broken_limit_up_count: usize,
    pub big_loss_count: usize,
    pub prev_lu_open: Vec<f64>,
    pub prev_lu_close: Vec<f64>,
    pub prev_lu_win: usize,
    pub prev_first_total: usize,
    pub prev_first_upgraded: usize,
    pub prev_cont_close: Vec<f64>,
    pub prev_cont_upgraded: usize,
    pub broken_high_rets: Vec<f64>,
    pub ladder_stocks: Vec<ConsecutiveBoardStock>,
    pub broken_high_stocks: Vec<ConsecutiveBoardStock>,
    pub big_loss_stocks: Vec<BigLossStockItem>,
    pub anomaly_watch: Vec<AnomalyWatchItem>,
    pub top30_amount_avg_ret: Option<f64>,
    pub top30_amount_win_rate: Option<f64>,
    pub top30_clusters: Vec<Top30IndustryCluster>,
    pub b10_lu: usize,
    pub b20_lu: usize,
    pub b30_lu: usize,
    pub b10_rets: Vec<f64>,
    pub b20_rets: Vec<f64>,
    pub b30_rets: Vec<f64>,
    pub prev_broken_rets: Vec<f64>,
    pub prev_broken_wins: usize,
    pub prev_high_broken_total: usize,
    pub prev_high_broken_rebound: usize,
}

pub(super) fn scan_sentiment_stocks(
    stock_snaps: &HashMap<String, StockSnapshot>,
    stock_attr_map: &HashMap<String, DynamicAttribution>,
) -> SentimentScanOutput {
    let resolve_dynamic_theme = |st: &StockSnapshot| -> DynamicAttribution {
        stock_attr_map.get(&st.code).cloned().unwrap_or_else(|| {
            let ind = if st.sw_industry.is_empty() {
                "未分类"
            } else {
                st.sw_industry.as_str()
            };
            DynamicAttribution {
                primary_theme: "独立逻辑".into(),
                primary_theme_code: None,
                co_themes: Vec::new(),
                evidence: "independent".into(),
                evidence_detail: format!("独立逻辑·无细分概念归属（申万主营：{ind}）"),
                concepts: Vec::new(),
            }
        })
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
    all_by_amt.sort_by(|a, b| {
        b.amount_cny
            .total_cmp(&a.amount_cny)
            .then_with(|| a.code.cmp(&b.code))
    });
    let top30_slice = &all_by_amt[..all_by_amt.len().min(30)];
    let top30_rets: Vec<f64> = top30_slice.iter().filter_map(|s| s.daily_ret).collect();
    let top30_amount_avg_ret = finite_mean(&top30_rets);
    let top30_amount_win_rate = if !top30_rets.is_empty() {
        Some(
            (top30_rets.iter().filter(|&&r| r > 0.0001).count() as f64) / (top30_rets.len() as f64),
        )
    } else {
        None
    };

    // P0-4: Cluster Top-30 highest-turnover stocks by Shenwan L1 industry (capacity-core map).
    let top30_clusters: Vec<Top30IndustryCluster> = {
        let mut by_ind: HashMap<&str, Vec<&StockSnapshot>> = HashMap::new();
        for &s in top30_slice {
            let ind = if s.sw_industry.is_empty() {
                "其他"
            } else {
                s.sw_industry.as_str()
            };
            by_ind.entry(ind).or_default().push(s);
        }
        let mut out: Vec<Top30IndustryCluster> = by_ind
            .into_iter()
            .map(|(ind, items)| {
                let tot_yi: f64 = items.iter().map(|s| s.amount_cny / 1e8).sum();
                let rets: Vec<f64> = items.iter().filter_map(|s| s.daily_ret).collect();
                let up_c = rets.iter().filter(|&&r| r > 0.0001).count();
                let top_stocks: Vec<String> = items
                    .iter()
                    .take(3)
                    .map(|s| {
                        let r_str = s
                            .daily_ret
                            .map(|r| format!("{:+.1}%", r * 100.0))
                            .unwrap_or_else(|| "-".into());
                        format!("{}({r_str})", s.name)
                    })
                    .collect();
                Top30IndustryCluster {
                    industry: ind.to_string(),
                    count: items.len(),
                    up_count: up_c,
                    total_amount_yi: round6(tot_yi),
                    avg_ret: round_opt(finite_mean(&rets)),
                    top_stocks,
                }
            })
            .collect();
        out.sort_by(|a, b| {
            b.total_amount_yi
                .total_cmp(&a.total_amount_yi)
                .then_with(|| b.count.cmp(&a.count))
                .then_with(|| a.industry.cmp(&b.industry))
        });
        out.truncate(8);
        out
    };

    let mut b10_lu = 0usize;
    let mut b20_lu = 0usize;
    let mut b30_lu = 0usize;
    let mut b10_rets = Vec::new();
    let mut b20_rets = Vec::new();
    let mut b30_rets = Vec::new();
    let mut prev_broken_rets = Vec::new();
    let mut prev_broken_wins = 0usize;
    let mut prev_high_broken_total = 0usize;
    let mut prev_high_broken_rebound = 0usize;

    for st in stock_snaps.values() {
        if st.is_st {
            continue;
        }
        if st.code.ends_with(".BJ") {
            if let Some(r) = st.daily_ret {
                b30_rets.push(r);
            }
            if st.is_limit_up {
                b30_lu += 1;
            }
        } else if st.lim_th >= 0.19 {
            if let Some(r) = st.daily_ret {
                b20_rets.push(r);
            }
            if st.is_limit_up {
                b20_lu += 1;
            }
        } else {
            if let Some(r) = st.daily_ret {
                b10_rets.push(r);
            }
            if st.is_limit_up {
                b10_lu += 1;
            }
        }

        if st.prev_touched_limit_up_broken
            && let Some(r) = st.daily_ret
        {
            prev_broken_rets.push(r);
            if r > 0.0001 {
                prev_broken_wins += 1;
            }
        }
        if st.prev_was_high_broken {
            prev_high_broken_total += 1;
            if st.is_limit_up || st.daily_ret.is_some_and(|r| r >= 0.03) {
                prev_high_broken_rebound += 1;
            }
        }

        if st.is_limit_up {
            if st.streak_days >= 2 {
                continuous_board_count += 1;
                if st.streak_days > max_streak {
                    max_streak = st.streak_days;
                }
                let attr = resolve_dynamic_theme(st);
                let ms = st.microstructure.as_ref();
                let th = classify_turnover_health(
                    st.is_one_word_lu,
                    st.is_limit_up,
                    st.turnover_pct,
                    st.amount_vs_prev,
                )
                .map(str::to_string);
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
                    co_themes: attr.co_themes,
                    theme_evidence: Some(attr.evidence),
                    theme_evidence_detail: Some(attr.evidence_detail),
                    dev_10d: st.anomaly.dev_10d,
                    dev_30d: st.anomaly.dev_30d,
                    next_day_headroom_10d: st.anomaly.next_day_headroom_10d,
                    next_day_headroom_30d: st.anomaly.next_day_headroom_30d,
                    anomaly_status: st.anomaly.status.clone(),
                    float_cap_yi: round_opt(st.float_cap_yi),
                    turnover_pct: round_opt(st.turnover_pct),
                    turnover_health: th,
                    first_seal_time: ms.and_then(|x| x.first_seal_time.clone()),
                    open_board_count: ms.map(|x| x.open_board_count),
                    seal_quality: ms.and_then(|x| x.seal_quality.clone()),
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
                    let ms = st.microstructure.as_ref();
                    let th =
                        classify_turnover_health(false, false, st.turnover_pct, st.amount_vs_prev)
                            .map(str::to_string);
                    broken_high_stocks.push(ConsecutiveBoardStock {
                        security_id: st.code.clone(),
                        security_name: st.name.clone(),
                        streak_days: st.prev_streak_days,
                        daily_ret: round_opt(st.daily_ret),
                        amount_billion_cny: round6(st.amount_cny / 1e8),
                        concepts: attr.concepts,
                        is_broken_today: true,
                        is_one_word: false,
                        sw_industry: (!st.sw_industry.is_empty()).then(|| st.sw_industry.clone()),
                        primary_theme: Some(attr.primary_theme),
                        primary_theme_code: attr.primary_theme_code,
                        co_themes: attr.co_themes,
                        theme_evidence: Some(attr.evidence),
                        theme_evidence_detail: Some(attr.evidence_detail),
                        dev_10d: st.anomaly.dev_10d,
                        dev_30d: st.anomaly.dev_30d,
                        next_day_headroom_10d: st.anomaly.next_day_headroom_10d,
                        next_day_headroom_30d: st.anomaly.next_day_headroom_30d,
                        anomaly_status: st.anomaly.status.clone(),
                        float_cap_yi: round_opt(st.float_cap_yi),
                        turnover_pct: round_opt(st.turnover_pct),
                        turnover_health: th,
                        first_seal_time: ms.and_then(|x| x.first_seal_time.clone()),
                        open_board_count: ms.map(|x| x.open_board_count),
                        seal_quality: None,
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

    SentimentScanOutput {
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
        ladder_stocks,
        broken_high_stocks,
        big_loss_stocks,
        anomaly_watch,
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
    }
}
