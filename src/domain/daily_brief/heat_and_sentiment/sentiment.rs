//! 6-stage short-term sentiment classifier and lightweight historical stage evaluator.
use crate::domain::{
    anomaly::{approx_limit_threshold_on, is_registration_ipo_no_limit, is_unopened_approval_ipo},
    daily_brief::finite_mean,
    market_catalog::{CompactDailyBar, SecurityMeta},
};
use chrono::NaiveDate;
use std::collections::HashMap;

/// Pure, market-size-normalized 6-stage short-term sentiment classifier.
/// Orders extreme ice-point and high-tide divergence BEFORE panic-ebb so broad 5,000-stock
/// sessions do not mislabel healthy high-volume divergence (+4% prev-LU) as `退潮核按钮`.
#[allow(clippy::too_many_arguments)]
pub fn classify_sentiment_stage(
    traded_stocks: usize,
    up_count: usize,
    non_st_lu: usize,
    max_streak: usize,
    broken_board_rate: Option<f64>,
    big_loss_count: usize,
    prev_limit_up_close_ret: Option<f64>,
    prev_continuous_close_ret: Option<f64>,
    broken_high_streak_avg_ret: Option<f64>,
    first_to_second_rate: Option<f64>,
) -> (&'static str, String) {
    let market_up_ratio = if traded_stocks > 0 {
        (up_count as f64) / (traded_stocks as f64)
    } else {
        0.5
    };
    let big_loss_ratio = if traded_stocks > 0 {
        (big_loss_count as f64) / (traded_stocks as f64)
    } else {
        0.0
    };
    let full_mkt = traded_stocks >= 500;
    let fmt_pct = |v: Option<f64>| {
        v.map(|r| format!("{:+.1}%", r * 100.0))
            .unwrap_or_else(|| "-".into())
    };
    let fmt_rate = |v: Option<f64>| {
        v.map(|r| format!("{:.0}%", r * 100.0))
            .unwrap_or_else(|| "-".into())
    };

    // 1. Extreme Ice Point (`冰点`): MUST exhibit genuine limit-up breadth contraction (`<= 45`)
    //    AND weak profitability (`prev_lu < +0.8%`), so a high-volume post-climax churn session
    //    with 60+ limit-ups and a denominator-depressed 1->2 rate (e.g. 12-01) never mislabels as ice!
    let ice_breadth = full_mkt
        && non_st_lu <= 45
        && prev_limit_up_close_ret.is_none_or(|r| r < 0.008)
        && (prev_limit_up_close_ret.is_some_and(|r| r <= -0.015)
            || (market_up_ratio < 0.30
                && (non_st_lu <= 38 || first_to_second_rate.is_some_and(|r| r <= 0.12)))
            || (non_st_lu <= 35 && max_streak <= 4));
    if ice_breadth {
        return (
            "冰点",
            format!(
                "非ST涨停仅{non_st_lu}家、1进2{}、昨涨停{}、红盘率{:.0}%，情绪冰点留意破局拐点",
                fmt_rate(first_to_second_rate),
                fmt_pct(prev_limit_up_close_ret),
                market_up_ratio * 100.0
            ),
        );
    }

    // 2. High-Tide Divergence (`高潮分歧`): strong yesterday profitability (+2%+) WITH active limit-ups
    //    AND elevated broken-board / big-loss churn — must precede `退潮核按钮`!
    //    Covers both broad high-tide churn (`>=65` LU + `>=34%` broken / `>=3.5%` big-loss)
    //    and severe climax washout where heavy broken boards cut sealed count to `50..64`
    //    (e.g. 11-24: 57 sealed + 94 broken = 62% broken, 463 big-loss, +4.1% prev-LU).
    let high_tide_div = prev_limit_up_close_ret.is_some_and(|r| r >= 0.020)
        && (((!full_mkt || non_st_lu >= 65)
            && (broken_board_rate.is_some_and(|b| b >= 0.34)
                || (full_mkt && big_loss_ratio >= 0.035)))
            || ((!full_mkt || non_st_lu >= 50)
                && (broken_board_rate.is_some_and(|b| b >= 0.48)
                    || (full_mkt && big_loss_ratio >= 0.05))));
    if high_tide_div {
        return (
            "高潮分歧",
            format!(
                "昨涨停{}、涨停{non_st_lu}家但伴随炸板率{}与大面{big_loss_count}家，前排强但盘中分歧加大",
                fmt_pct(prev_limit_up_close_ret),
                fmt_rate(broken_board_rate)
            ),
        );
    }

    // 3. Panic Ebb (`退潮核按钮`): genuine negative feedback across relay/high-streak stocks.
    let panic_ebb = prev_limit_up_close_ret.is_some_and(|r| r <= -0.012)
        || (prev_continuous_close_ret.is_some_and(|r| r <= -0.020)
            && (!full_mkt || big_loss_ratio >= 0.04))
        || (broken_high_streak_avg_ret.is_some_and(|r| r <= -0.045)
            && (!full_mkt || big_loss_ratio >= 0.04))
        || (broken_board_rate.is_some_and(|b| b >= 0.45)
            && (!full_mkt || big_loss_ratio >= 0.05)
            && prev_limit_up_close_ret.is_none_or(|r| r <= 0.005));
    if panic_ebb {
        return (
            "退潮核按钮",
            format!(
                "昨涨停{}、昨连板{}、炸板率{}、大面{big_loss_count}家，短线接力负反馈显著",
                fmt_pct(prev_limit_up_close_ret),
                fmt_pct(prev_continuous_close_ret),
                fmt_rate(broken_board_rate)
            ),
        );
    }

    // 4. Main Rally (`主升活跃`): broad limit-up participation, positive relay profit, contained fade.
    if (!full_mkt || non_st_lu >= 60)
        && prev_limit_up_close_ret.is_some_and(|r| r >= 0.012)
        && broken_board_rate.is_none_or(|b| b < 0.33)
        && (!full_mkt || big_loss_ratio < 0.035)
    {
        return (
            "主升活跃",
            format!(
                "涨停{non_st_lu}家、最高{max_streak}板、昨涨停{}且炸板可控（{}）",
                fmt_pct(prev_limit_up_close_ret),
                fmt_rate(broken_board_rate)
            ),
        );
    }

    // 5. Recovery Warming (`修复升温`): clearly positive relay profitability or broad red market,
    //    guarded against extreme broken-board/big-loss churn sessions.
    let severe_churn = broken_board_rate.is_some_and(|b| b >= 0.48)
        || (full_mkt && big_loss_ratio >= 0.06 && broken_board_rate.is_some_and(|b| b >= 0.42));
    if !severe_churn
        && (prev_limit_up_close_ret.is_some_and(|r| r >= 0.008)
            || (market_up_ratio >= 0.58 && prev_limit_up_close_ret.is_none_or(|r| r > 0.0)))
    {
        return (
            "修复升温",
            format!(
                "红盘率{:.0}%、昨涨停{}、炸板率{}，短线赚钱效应回暖",
                market_up_ratio * 100.0,
                fmt_pct(prev_limit_up_close_ret),
                fmt_rate(broken_board_rate)
            ),
        );
    }

    // 6. Sideways Rotation (`震荡轮动`): neither broad panic nor strong rally.
    (
        "震荡轮动",
        format!(
            "非ST涨停{non_st_lu}家、最高{max_streak}板、昨涨停{}、大面{big_loss_count}家，局部题材轮动",
            fmt_pct(prev_limit_up_close_ret)
        ),
    )
}

/// Lightweight strictly-PIT sentiment stage evaluation for an earlier session (`pos < t0_pos`)
/// using the already-loaded `bars_by_sec` window (zero extra DB queries).
pub(in crate::domain::daily_brief) fn eval_historical_stage_at(
    pos: usize,
    open_days: &[NaiveDate],
    securities: &[SecurityMeta],
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
) -> Option<&'static str> {
    if pos < 2 || pos >= open_days.len() {
        return None;
    }
    let d_cur = open_days[pos];
    let d_prev = open_days[pos - 1];
    let d_prev2 = open_days[pos - 2];

    let mut traded = 0usize;
    let mut up_n = 0usize;
    let mut non_st_lu = 0usize;
    let mut max_streak = 0usize;
    let mut broken_lu = 0usize;
    let mut big_loss = 0usize;
    let mut prev_lu_rets = Vec::new();
    let mut prev_cont_rets = Vec::new();
    let mut broken_high_rets = Vec::new();
    let mut prev_first_n = 0usize;
    let mut prev_first_up = 0usize;

    for m in securities {
        let Some(bars) = bars_by_sec.get(&m.code) else {
            continue;
        };
        let Some(cur) = bars.get(&d_cur).filter(|b| b.is_traded()) else {
            continue;
        };
        let Some(ac_now) = cur.adj_close() else {
            continue;
        };
        traded += 1;
        let is_st = m.name.contains("ST");
        let td_since_list = m.list_date.map(|ld| {
            open_days[..=pos]
                .iter()
                .rev()
                .take_while(|&&d| d >= ld)
                .count()
        });
        let ipo_no_lim = is_registration_ipo_no_limit(&m.code, m.list_date, d_cur, td_since_list)
            || is_unopened_approval_ipo(&m.code, &m.name, m.list_date, open_days, pos, bars);
        let lim_th = approx_limit_threshold_on(&m.code, &m.name, d_cur);
        let prev_ac = bars.get(&d_prev).and_then(|b| b.adj_close());
        let dret = prev_ac
            .map(|c0| (ac_now / c0) - 1.0)
            .filter(|r| r.is_finite() && *r > -0.5 && *r < 2.0);
        if dret.is_some_and(|r| r > 0.0001) {
            up_n += 1;
        }
        if is_st || ipo_no_lim {
            continue;
        }
        let is_lu = dret.is_some_and(|r| r >= lim_th);
        let touched = prev_ac.is_some_and(|c0| {
            cur.high.is_finite()
                && cur.high > 0.0
                && cur.adj_factor.is_finite()
                && cur.adj_factor > 0.0
                && ((cur.high * cur.adj_factor / c0) - 1.0) >= lim_th
        });
        let dd = (cur.high.is_finite() && cur.high > 0.0 && cur.close.is_finite())
            .then(|| ((cur.close / cur.high) - 1.0).min(0.0));
        let open_r = prev_ac
            .zip(cur.adj_open())
            .map(|(c0, o1)| (o1 / c0) - 1.0)
            .filter(|r| r.is_finite());
        let is_bl = dret.is_some_and(|r| r <= -0.07)
            || dd.is_some_and(|x| x <= -0.07)
            || (open_r.is_some_and(|o| o >= 0.03) && dret.is_some_and(|r| r <= -0.03))
            || (touched && !is_lu && dd.is_some_and(|x| x <= -0.045));
        if is_bl {
            big_loss += 1;
        }
        if is_lu {
            non_st_lu += 1;
            let mut st = 1usize;
            let mut p = pos - 1;
            while p > 0 {
                let d_p = open_days[p];
                let td_p = m.list_date.map(|ld| {
                    open_days[..=p]
                        .iter()
                        .rev()
                        .take_while(|&&d| d >= ld)
                        .count()
                });
                if is_registration_ipo_no_limit(&m.code, m.list_date, d_p, td_p)
                    || is_unopened_approval_ipo(&m.code, &m.name, m.list_date, open_days, p, bars)
                {
                    break;
                }
                let day_lim = approx_limit_threshold_on(&m.code, &m.name, d_p);
                let b1 = bars.get(&d_p).and_then(|b| b.adj_close());
                let b0 = bars.get(&open_days[p - 1]).and_then(|b| b.adj_close());
                if let (Some(c1), Some(c0)) = (b1, b0)
                    && ((c1 / c0) - 1.0) >= day_lim
                {
                    st += 1;
                    p -= 1;
                } else {
                    break;
                }
            }
            if st > max_streak {
                max_streak = st;
            }
        } else if touched {
            broken_lu += 1;
        }

        // Yesterday limit-up check (d_prev vs d_prev2)
        let prev_ipo_exempt =
            is_unopened_approval_ipo(&m.code, &m.name, m.list_date, open_days, pos - 1, bars)
                || is_registration_ipo_no_limit(
                    &m.code,
                    m.list_date,
                    d_prev,
                    m.list_date.map(|ld| {
                        open_days[..pos]
                            .iter()
                            .rev()
                            .take_while(|&&d| d >= ld)
                            .count()
                    }),
                );
        let prev_lim_th = approx_limit_threshold_on(&m.code, &m.name, d_prev);
        if !prev_ipo_exempt
            && let (Some(c1), Some(c0)) = (
                bars.get(&d_prev).and_then(|b| b.adj_close()),
                bars.get(&d_prev2).and_then(|b| b.adj_close()),
            )
            && ((c1 / c0) - 1.0) >= prev_lim_th
        {
            if let Some(r) = dret {
                prev_lu_rets.push(r);
            }
            let prev2_lim_th = approx_limit_threshold_on(&m.code, &m.name, d_prev2);
            let prev2_ipo_exempt = pos >= 2
                && is_unopened_approval_ipo(
                    &m.code,
                    &m.name,
                    m.list_date,
                    open_days,
                    pos - 2,
                    bars,
                );
            let prev2_lu = pos >= 3
                && !prev2_ipo_exempt
                && bars
                    .get(&open_days[pos - 3])
                    .and_then(|b| b.adj_close())
                    .is_some_and(|c_old| ((c0 / c_old) - 1.0) >= prev2_lim_th);
            if prev2_lu {
                if let Some(r) = dret {
                    prev_cont_rets.push(r);
                    if !is_lu {
                        broken_high_rets.push(r);
                    }
                }
            } else {
                prev_first_n += 1;
                if is_lu {
                    prev_first_up += 1;
                }
            }
        }
    }
    if traded == 0 {
        return None;
    }
    let brk_rate = if non_st_lu + broken_lu > 0 {
        Some((broken_lu as f64) / ((non_st_lu + broken_lu) as f64))
    } else {
        None
    };
    let f2s = (prev_first_n > 0).then(|| (prev_first_up as f64) / (prev_first_n as f64));
    let (st, _) = classify_sentiment_stage(
        traded,
        up_n,
        non_st_lu,
        max_streak,
        brk_rate,
        big_loss,
        finite_mean(&prev_lu_rets),
        finite_mean(&prev_cont_rets),
        finite_mean(&broken_high_rets),
        f2s,
    );
    Some(st)
}
