//! Rolling PIT out-of-sample scorecard aggregation across mainline, evening, and carrier groups.
use super::{
    finalize::{ScorecardAccBundle, finalize_scorecard_response},
    guardian::{BucketAcc, EvalWindow},
    outcomes::{eval_board_ref_outcome, eval_stock_outcome},
    round_opt,
    types::{
        RecentSignalCase, ScorecardBar, ScorecardCarrierRef, ScorecardDaySummary,
        ScorecardRegimeFilter, SignalScorecardResponse,
    },
};
use crate::domain::{anomaly::approx_limit_threshold_on, news_scoring::AuthorityTier};
use chrono::NaiveDate;
use std::collections::{HashMap, HashSet};

/// Regime-sliced PIT scorecard computation with embedded OOS Style Guardian status per bucket.
pub fn compute_signal_scorecard_from_days_with_regime(
    days_asc: &[ScorecardDaySummary],
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, ScorecardBar>>,
    window_days: usize,
    regime: ScorecardRegimeFilter,
    day_regimes: Option<&HashMap<NaiveDate, String>>,
) -> SignalScorecardResponse {
    let price_outcomes_available = !bars_by_sec.is_empty();
    let base_disclosure = "严格时点样本外回放（T日21:00封存信号 → T+1/T+3实际行情兑现）：全量保留失败与回撤样本，样本量<10项已标注小样本警示；仅作策略迭代与纪律检验，不构成投资建议。";
    if days_asc.len() < 2 {
        return SignalScorecardResponse {
            window_days,
            regime_filter: regime.as_str().to_string(),
            evaluated_sessions: 0,
            minute_sessions: days_asc.iter().filter(|d| d.has_minute_data).count(),
            date_from: days_asc.first().map(|b| b.market_session_date),
            date_to: days_asc.last().map(|b| b.market_session_date),
            price_outcomes_available,
            total_board_signals: 0,
            total_carrier_signals: 0,
            mainline_buckets: Vec::new(),
            evening_buckets: Vec::new(),
            carrier_buckets: Vec::new(),
            recent_cases: Vec::new(),
            disclosure: base_disclosure.to_string(),
        };
    }

    let eval_count = days_asc.len() - 1;
    let guardian_recent_start = eval_count.saturating_sub(40);
    let recent_cutoff = Some(days_asc[guardian_recent_start].market_session_date);

    // Group 1: Mainline Direction (Top-5 hot concepts)
    let mut m_clean_startup = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_all = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_startup = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_late = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_clean = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_hdiv = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_trap = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_big = BucketAcc::with_cutoff(recent_cutoff);
    let mut m_small = BucketAcc::with_cutoff(recent_cutoff);

    // Group 2: Evening Catalysts (Top-5 evening buzz concepts)
    let mut e_t12 = BucketAcc::with_cutoff(recent_cutoff);
    let mut e_t34 = BucketAcc::with_cutoff(recent_cutoff);
    let mut e_low = BucketAcc::with_cutoff(recent_cutoff);
    let mut e_front = BucketAcc::with_cutoff(recent_cutoff);

    // Group 3: Actionable Startup Carriers (deduped limit-up stocks inside Top-10 hot concepts)
    let mut c_startup_2b_core = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_anchor_turn = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_early_turn = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_mid_turn = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_late_raid = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_one_word = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_20cm = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_streak_safe = BucketAcc::with_cutoff(recent_cutoff);
    let mut c_streak_anom = BucketAcc::with_cutoff(recent_cutoff);

    let mut recent_cases: Vec<RecentSignalCase> = Vec::new();
    let recent_start = eval_count.saturating_sub(7);
    let mut total_board_signals = 0usize;
    let mut total_carrier_signals = 0usize;
    let mut matched_sessions = 0usize;
    let mut matched_minute_sessions = 0usize;
    let mut recent_sessions_matched = 0usize;
    let mut recent_minute_matched = 0usize;
    let mut baseline_sessions_matched = 0usize;

    fn top10_codes_of(d: &ScorecardDaySummary) -> HashSet<&str> {
        d.top10_board_codes.iter().map(String::as_str).collect()
    }

    for i in 0..eval_count {
        let cur = &days_asc[i];
        let next1 = &days_asc[i + 1];
        let d_t = cur.market_session_date;
        if regime != ScorecardRegimeFilter::All {
            let day_reg = day_regimes
                .and_then(|m| m.get(&d_t))
                .map(String::as_str)
                .unwrap_or("thermometer");
            if day_reg != regime.as_str() {
                continue;
            }
        }
        matched_sessions += 1;
        if cur.has_minute_data {
            matched_minute_sessions += 1;
        }
        if i >= guardian_recent_start {
            recent_sessions_matched += 1;
            if cur.has_minute_data {
                recent_minute_matched += 1;
            }
        } else {
            baseline_sessions_matched += 1;
        }
        let d_1 = next1.market_session_date;
        let win_ctx = EvalWindow {
            d_t,
            d_1,
            d_2: days_asc.get(i + 2).map(|b| b.market_session_date),
            d_3: days_asc.get(i + 3).map(|b| b.market_session_date),
            mkt_1d: next1.equal_weight_mean_ret,
        };
        let next1_top10 = top10_codes_of(next1);
        let prev1_top10 = (i >= 1).then(|| top10_codes_of(&days_asc[i - 1]));
        let prev2_top10 = (i >= 2).then(|| top10_codes_of(&days_asc[i - 2]));

        // --- Group 1: Top-5 Hot Mainline Boards ---
        let mut clean_startup_boards: HashSet<&str> = HashSet::new();
        for (bi, board) in cur.mainline_top5.iter().enumerate() {
            total_board_signals += 1;
            let retained = next1_top10.contains(board.board_code.as_str());
            let out = eval_board_ref_outcome(board, win_ctx, bars_by_sec);
            let win = out.excess_1d.map(|e| e > 0.0);

            // Strictly PIT startup stage classification (requires >= 2 prior trading days in window).
            let mut startup_lbl = "";
            let mut startup_bucket: Option<bool> = None; // Some(true)=startup, Some(false)=late
            if let (Some(p1), Some(p2)) = (&prev1_top10, &prev2_top10) {
                let in_p1 = p1.contains(board.board_code.as_str());
                let in_p2 = p2.contains(board.board_code.as_str());
                if !in_p2 {
                    startup_lbl = if !in_p1 {
                        "启动首日"
                    } else {
                        "启动第2日"
                    };
                    startup_bucket = Some(true);
                } else if in_p1 {
                    startup_lbl = "连榜≥3日";
                    startup_bucket = Some(false);
                }
            }

            let verdict = if retained && out.excess_1d.is_none_or(|e| e >= 0.0) {
                "兑现"
            } else if out.excess_1d.is_some_and(|e| e <= -0.012)
                || (!retained && out.close_1d.is_some_and(|c| c < 0.0))
            {
                "证伪"
            } else {
                "平庸"
            };
            let trap_cn = board.trap_label.as_deref().unwrap_or("稳健");
            let tag = if startup_lbl.is_empty() {
                format!("主线#{}·{}", board.rank, trap_cn)
            } else {
                format!("主线#{}·{startup_lbl}·{trap_cn}", board.rank)
            };
            let b_case = RecentSignalCase {
                signal_date: d_t,
                outcome_1d_date: d_1,
                kind: "mainline_board".into(),
                name: board.board_name.clone(),
                code: board.board_code.clone(),
                board_name: None,
                signal_tag: tag,
                open_premium_1d: round_opt(out.open_1d),
                close_ret_1d: round_opt(out.close_1d),
                excess_ret_1d: round_opt(out.excess_1d),
                close_ret_3d: round_opt(out.close_3d),
                max_gain_3d: round_opt(out.max_gain_3d),
                retained_or_upgraded_1d: retained,
                verdict: verdict.into(),
            };

            m_all.push(&out, win, Some(retained), b_case.clone());
            match startup_bucket {
                Some(true) => m_startup.push(&out, win, Some(retained), b_case.clone()),
                Some(false) => m_late.push(&out, win, Some(retained), b_case.clone()),
                None => {}
            }

            let trap_v = board.trap_verdict.as_deref().unwrap_or("clean");
            if startup_bucket == Some(true) && trap_v == "clean" {
                clean_startup_boards.insert(board.board_name.as_str());
                m_clean_startup.push(&out, win, Some(retained), b_case.clone());
            }
            match trap_v {
                "clean" => m_clean.push(&out, win, Some(retained), b_case.clone()),
                "healthy_divergence" => m_hdiv.push(&out, win, Some(retained), b_case.clone()),
                "trap_warning" => m_trap.push(&out, win, Some(retained), b_case.clone()),
                _ => {}
            }

            if board.board_amount_billion_cny >= 150.0 {
                m_big.push(&out, win, Some(retained), b_case.clone());
            } else {
                m_small.push(&out, win, Some(retained), b_case.clone());
            }

            if i >= recent_start && bi < 2 {
                recent_cases.push(b_case);
            }
        }

        // --- Group 2: Evening Buzz Concepts (Top-5) ---
        for (ei, board) in cur.evening_top5.iter().enumerate() {
            let retained = next1_top10.contains(board.board_code.as_str());
            let out = eval_board_ref_outcome(board, win_ctx, bars_by_sec);
            let win = out.excess_1d.map(|e| e > 0.0);
            let is_top_tier = matches!(
                board.top_authority_tier,
                Some(AuthorityTier::T1 | AuthorityTier::T2)
            );
            let tier_txt = board
                .top_authority_tier
                .map(|t| t.short_label())
                .unwrap_or("常规");
            let pos_txt = if board.front_run_risk {
                "已抢跑"
            } else {
                "低位未抢跑"
            };
            let verdict = if out.excess_1d.is_some_and(|e| e >= 0.008) || retained {
                "兑现"
            } else if out.excess_1d.is_some_and(|e| e <= -0.01) {
                "证伪"
            } else {
                "平庸"
            };
            let e_case = RecentSignalCase {
                signal_date: d_t,
                outcome_1d_date: d_1,
                kind: "evening_board".into(),
                name: board.board_name.clone(),
                code: board.board_code.clone(),
                board_name: None,
                signal_tag: format!("晚间#{}·{tier_txt}·{pos_txt}", board.rank),
                open_premium_1d: round_opt(out.open_1d),
                close_ret_1d: round_opt(out.close_1d),
                excess_ret_1d: round_opt(out.excess_1d),
                close_ret_3d: round_opt(out.close_3d),
                max_gain_3d: round_opt(out.max_gain_3d),
                retained_or_upgraded_1d: retained,
                verdict: verdict.into(),
            };

            if is_top_tier {
                e_t12.push(&out, win, Some(retained), e_case.clone());
            } else {
                e_t34.push(&out, win, Some(retained), e_case.clone());
            }
            if board.front_run_risk {
                e_front.push(&out, win, Some(retained), e_case.clone());
            } else {
                e_low.push(&out, win, Some(retained), e_case.clone());
            }

            if i >= recent_start && ei == 0 {
                recent_cases.push(e_case);
            }
        }

        // --- Group 3: Actionable Startup Carriers (deduped limit-ups inside Top-10 hot concepts) ---
        // Compute max one-word limit-up streak per board so ONLY >=2-board height anchors trigger anchor tagging.
        let mut board_max_ow_streak: HashMap<&str, usize> = HashMap::new();
        for st in &cur.carriers {
            if st.is_one_word {
                let h = st.streak_days.unwrap_or(1);
                let entry = board_max_ow_streak
                    .entry(st.board_name.as_str())
                    .or_insert(0);
                if h > *entry {
                    *entry = h;
                }
            }
        }

        let mut day_carrier_picks: Vec<(&ScorecardCarrierRef, RecentSignalCase, bool)> = Vec::new();
        for st in &cur.carriers {
            let Some(out) =
                eval_stock_outcome(&st.security_id, &st.security_name, win_ctx, bars_by_sec)
            else {
                continue;
            };
            total_carrier_signals += 1;
            let win = out.close_1d.map(|c| c > 0.0);
            let lim_th = approx_limit_threshold_on(&st.security_id, &st.security_name, d_t);
            let is_late = st.seal_quality.as_deref() == Some("late_raid")
                || st.first_seal_time.as_deref().is_some_and(|t| t >= "14:15")
                || st.last_seal_time.as_deref().is_some_and(|t| t >= "14:15");
            let is_messy = st.open_board_count.is_some_and(|n| n >= 3)
                || matches!(
                    st.turnover_health.as_deref(),
                    Some("爆量分歧" | "突发爆量" | "高位强换手")
                );
            let has_minute = st.first_seal_time.is_some() || st.seal_quality.is_some();
            let is_early = !is_late
                && !is_messy
                && st.first_seal_time.as_deref().is_some_and(|t| t <= "10:00");
            let is_anom_risk =
                matches!(st.anomaly_status.as_deref(), Some("imminent" | "triggered"));
            let is_safe_streak = st.streak_days.is_some_and(|k| k >= 2) && !is_anom_risk;
            let ow_h = board_max_ow_streak
                .get(st.board_name.as_str())
                .copied()
                .unwrap_or(0);
            // Tightened definition: >=2-board one-word height anchor + minute-verified early/safe turnover runner-up.
            let is_anchor_turnover = ow_h >= 2
                && !st.is_one_word
                && has_minute
                && !is_late
                && !is_messy
                && (is_early || is_safe_streak);
            let is_startup_2b_core = !st.is_one_word
                && has_minute
                && !is_late
                && !is_messy
                && st.streak_days == Some(2)
                && !is_anom_risk
                && clean_startup_boards.contains(st.board_name.as_str());

            let upg = out.upgraded_1d.unwrap_or(false);
            let verdict = if upg
                || out.close_1d.is_some_and(|c| c >= 0.03)
                || (out.max_gain_3d.is_some_and(|m| m >= 0.08)
                    && out.close_1d.is_none_or(|c| c > -0.03))
            {
                "兑现"
            } else if out.close_1d.is_some_and(|c| c <= -0.03) {
                "证伪"
            } else {
                "平庸"
            };
            let mut bits = Vec::new();
            if st.is_one_word {
                if st.streak_days.is_some_and(|k| k >= 3) {
                    bits.push("高位一字锚·防一致".to_string());
                } else if st.streak_days == Some(2) {
                    bits.push("2板一字锚·仅观望".to_string());
                } else {
                    bits.push("首板一字".to_string());
                }
            } else if is_anchor_turnover {
                bits.push(format!("{ow_h}板一字锚·次强换手"));
            } else if is_startup_2b_core {
                bits.push("稳健启动·2板换手".to_string());
            } else if let Some(rt) = st.role_tag.as_deref() {
                bits.push(rt.to_string());
            }
            if let Some(k) = st.streak_days {
                bits.push(format!("{k}板"));
            }
            if let Some(t) = st.first_seal_time.as_deref() {
                bits.push(t.to_string());
            }
            let s_case = RecentSignalCase {
                signal_date: d_t,
                outcome_1d_date: d_1,
                kind: "startup_carrier".into(),
                name: st.security_name.clone(),
                code: st.security_id.clone(),
                board_name: Some(st.board_name.clone()),
                signal_tag: bits.join("·"),
                open_premium_1d: round_opt(out.open_1d),
                close_ret_1d: round_opt(out.close_1d),
                excess_ret_1d: round_opt(out.excess_1d),
                close_ret_3d: round_opt(out.close_3d),
                max_gain_3d: round_opt(out.max_gain_3d),
                retained_or_upgraded_1d: upg,
                verdict: verdict.into(),
            };

            if st.is_one_word {
                c_one_word.push(&out, win, out.upgraded_1d, s_case.clone());
            } else {
                if is_startup_2b_core {
                    c_startup_2b_core.push(&out, win, out.upgraded_1d, s_case.clone());
                }
                if is_anchor_turnover {
                    c_anchor_turn.push(&out, win, out.upgraded_1d, s_case.clone());
                }
                if is_late {
                    c_late_raid.push(&out, win, out.upgraded_1d, s_case.clone());
                } else if is_early {
                    c_early_turn.push(&out, win, out.upgraded_1d, s_case.clone());
                } else if st.first_seal_time.is_some() {
                    c_mid_turn.push(&out, win, out.upgraded_1d, s_case.clone());
                }
                if lim_th >= 0.19 {
                    c_20cm.push(&out, win, out.upgraded_1d, s_case.clone());
                }
            }

            if st.streak_days.is_some_and(|k| k >= 2) {
                if is_anom_risk {
                    c_streak_anom.push(&out, win, out.upgraded_1d, s_case.clone());
                } else {
                    c_streak_safe.push(&out, win, out.upgraded_1d, s_case.clone());
                }
            }

            if i >= recent_start && st.board_rank <= 3 && !st.is_one_word {
                day_carrier_picks.push((st, s_case, is_startup_2b_core || is_anchor_turnover));
            }
        }

        if i >= recent_start {
            day_carrier_picks.sort_by(|a, b| {
                b.2.cmp(&a.2)
                    .then_with(|| {
                        b.0.streak_days
                            .unwrap_or(1)
                            .cmp(&a.0.streak_days.unwrap_or(1))
                    })
                    .then_with(|| {
                        a.0.first_seal_time
                            .as_deref()
                            .unwrap_or("99:99")
                            .cmp(b.0.first_seal_time.as_deref().unwrap_or("99:99"))
                    })
                    .then_with(|| b.0.amount_billion_cny.total_cmp(&a.0.amount_billion_cny))
            });
            for (_, s_case, _) in day_carrier_picks.into_iter().take(2) {
                recent_cases.push(s_case);
            }
        }
    }

    finalize_scorecard_response(ScorecardAccBundle {
        window_days,
        regime,
        days_asc,
        base_disclosure,
        price_outcomes_available,
        total_board_signals,
        total_carrier_signals,
        matched_sessions,
        matched_minute_sessions,
        recent_sessions_matched,
        recent_minute_matched,
        baseline_sessions_matched,
        recent_cases,
        m_clean_startup,
        m_all,
        m_startup,
        m_late,
        m_clean,
        m_hdiv,
        m_trap,
        m_big,
        m_small,
        e_t12,
        e_t34,
        e_low,
        e_front,
        c_startup_2b_core,
        c_anchor_turn,
        c_early_turn,
        c_mid_turn,
        c_late_raid,
        c_one_word,
        c_20cm,
        c_streak_safe,
        c_streak_anom,
    })
}
