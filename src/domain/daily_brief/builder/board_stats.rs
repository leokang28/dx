//! Stage 4 (part 1b): Per-board constituent statistics, weighted returns, and down-day alpha.
use super::{
    board_catalyst::{BoardMetrics, compute_board_catalyst_scores},
    board_traps::BoardBuildContext,
};
use crate::domain::{
    daily_brief::{BoardNewsItem, StockSnapshot, finite_mean, finite_median},
    market_catalog::{ConceptBoardDef, ConceptMemberInfo},
};
use std::collections::HashMap;

pub(super) fn compute_board_metrics<'a>(
    ctx: &BoardBuildContext<'a>,
    b_idx: usize,
    b: &'a ConceptBoardDef,
    news_map: &HashMap<usize, Vec<BoardNewsItem>>,
    bench_ret: Option<f64>,
) -> Option<BoardMetrics<'a>> {
    let stock_snaps = ctx.stock_snaps;
    let index_bars = ctx.index_bars;
    let bars_by_sec = ctx.bars_by_sec;
    let open_days = ctx.open_days;
    let t0_pos = ctx.t0_pos;
    let market_session_date = ctx.market_session_date;
    let recent5_start = ctx.recent5_start;
    let bench_day_rets = ctx.bench_day_rets;
    let eq_mean_5d = ctx.eq_mean_5d;
    let total_amount_cny = ctx.total_amount_cny;
    let policy_backing_by_board = ctx.policy_backing_by_board;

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
    let mut s3_n = 0usize;
    let mut s5_n = 0usize;
    let mut amt_sum = 0.0;
    let mut active_big_cap_count = 0usize;
    let mut late_raid_lu_n = 0usize;
    let mut minute_obs_lu_n = 0usize;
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
            if r >= 0.03 {
                s3_n += 1;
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
                    if let Some(ms) = st.microstructure.as_ref() {
                        minute_obs_lu_n += 1;
                        if ms.seal_quality.as_deref() == Some("late_raid")
                            || ms.late_session_amt_ratio.is_some_and(|r| r >= 0.30)
                        {
                            late_raid_lu_n += 1;
                        }
                    }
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
        let is_real_big_cap = match st.float_cap_yi {
            Some(fc) => fc >= 120.0 && st.amount_cny >= 1_500_000_000.0,
            None => st.amount_cny >= 2_000_000_000.0,
        };
        if is_real_big_cap
            && (st.daily_ret.is_some_and(|r| r > -0.02) || st.close_pos.is_some_and(|p| p >= 0.50))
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
            && (st.close_pos.is_some_and(|p| p >= 0.45) || st.daily_ret.is_some_and(|r| r >= -0.03))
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
        return None;
    }

    // Capped turnover-weighted board metrics: tighten single-stock weight cap to 18%
    // on >=8-member boards (25% on 6..8) so 1-2 hot stocks cannot hijack a broadly red board.
    let cap_w = if active_mems.len() >= 8 && amt_sum > 0.0 {
        0.18 * amt_sum
    } else if active_mems.len() >= 6 && amt_sum > 0.0 {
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

    let mut r5_vals: Vec<f64> = active_mems.iter().filter_map(|(_, st)| st.ret_5d).collect();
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
    let breadth_raw = if cnt_ret > 0 {
        let u = (up_n as f64) / (cnt_ret as f64);
        let s3 = (s3_n as f64) / (cnt_ret as f64);
        Some(0.65 * u + 0.35 * s3)
    } else {
        None
    };

    let cat =
        compute_board_catalyst_scores(b_idx, &b.board_code, news_map, policy_backing_by_board);

    Some(BoardMetrics {
        active_mems,
        up_n,
        lu_n,
        lu_non_st_n,
        one_word_lu_n,
        cont_lu_non_st_n,
        max_streak_in_board,
        lu_amts_yi,
        traded_lu_amts_yi,
        broken_lu_n,
        s5_n,
        amt_sum,
        active_big_cap_count,
        late_raid_lu_n,
        minute_obs_lu_n,
        fade_amt,
        sum_20d,
        cnt_20d,
        above_ma20_n,
        ma20_obs_n,
        weighted_board_ret,
        core_close_pos,
        board_ret,
        pre_ret_3d,
        pre_ret_5d,
        board_amt_ratio,
        amount_ratio_3d_avg,
        down_day_alpha_5d,
        excess_ret,
        weighted_excess_ret,
        excess_ret_5d,
        market_amount_share,
        high_20d_amt_ratio,
        high_pos_support_ratio,
        big_loss_amt_ratio,
        top3_ret_5d,
        limit_up_strength,
        streak_strength,
        up_ratio,
        breadth_raw,
        news_list: cat.news_list,
        daytime_news_count: cat.daytime_news_count,
        daytime_b_count: cat.daytime_b_count,
        evening_news_count: cat.evening_news_count,
        evening_b_count: cat.evening_b_count,
        daytime_catalyst_weight: cat.daytime_catalyst_weight,
        evening_catalyst_weight: cat.evening_catalyst_weight,
        policy_backing_score: cat.policy_backing_score,
        policy_backing_label: cat.policy_backing_label,
        policy_backing_tier: cat.policy_backing_tier,
        catalyst_raw: cat.catalyst_raw,
    })
}
