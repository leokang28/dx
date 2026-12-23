//! T+1..T+3 realized outcome evaluation and sealed brief scorecard summary extraction.
use super::{
    finite_mean,
    guardian::EvalWindow,
    round6,
    types::{ScorecardBar, ScorecardBoardRef, ScorecardCarrierRef, ScorecardDaySummary},
};
use crate::domain::{
    anomaly::approx_limit_threshold_on,
    daily_brief::{BoardLinkageSnapshot, DailyLinkageBrief},
};
use chrono::NaiveDate;
use std::collections::{HashMap, HashSet};

pub(super) struct RealizedOutcome {
    pub(super) open_1d: Option<f64>,
    pub(super) close_1d: Option<f64>,
    pub(super) excess_1d: Option<f64>,
    pub(super) upgraded_1d: Option<bool>,
    pub(super) close_3d: Option<f64>,
    pub(super) max_gain_3d: Option<f64>,
}

pub(super) fn eval_stock_outcome(
    sec_id: &str,
    sec_name: &str,
    win: EvalWindow,
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, ScorecardBar>>,
) -> Option<RealizedOutcome> {
    let mp = bars_by_sec.get(sec_id)?;
    let bt = mp.get(&win.d_t)?;
    let b1 = mp.get(&win.d_1)?;
    let adj_ct = bt.close * bt.adj_factor;
    let adj_o1 = b1.open * b1.adj_factor;
    let adj_h1 = b1.high * b1.adj_factor;
    let adj_c1 = b1.close * b1.adj_factor;
    if !adj_ct.is_finite() || adj_ct <= 0.0 || !adj_c1.is_finite() || adj_c1 <= 0.0 {
        return None;
    }
    let open_1d = if adj_o1.is_finite() && adj_o1 > 0.0 {
        Some((adj_o1 / adj_ct) - 1.0)
    } else {
        None
    };
    let close_1d = (adj_c1 / adj_ct) - 1.0;
    let excess_1d = win.mkt_1d.map(|m| close_1d - m);
    let lim_th = approx_limit_threshold_on(sec_id, sec_name, win.d_1);
    let upgraded_1d = Some(close_1d >= lim_th);

    let (close_3d, max_gain_3d) = if let Some(date3) = win.d_3
        && let Some(b3) = mp.get(&date3)
    {
        let adj_c3 = b3.close * b3.adj_factor;
        let adj_h3 = b3.high * b3.adj_factor;
        let adj_h2 = win
            .d_2
            .and_then(|d| mp.get(&d))
            .map(|b| b.high * b.adj_factor)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.0);
        let max_h = adj_h1.max(adj_h2).max(adj_h3);
        let c3 = if adj_c3.is_finite() && adj_c3 > 0.0 {
            Some((adj_c3 / adj_ct) - 1.0)
        } else {
            None
        };
        let mg3 = if max_h.is_finite() && max_h > 0.0 {
            Some((max_h / adj_ct) - 1.0)
        } else {
            None
        };
        (c3, mg3)
    } else {
        (None, None)
    };

    Some(RealizedOutcome {
        open_1d,
        close_1d: Some(close_1d),
        excess_1d,
        upgraded_1d,
        close_3d,
        max_gain_3d,
    })
}

fn extract_board_ref(board: &BoardLinkageSnapshot) -> ScorecardBoardRef {
    let mut seen = HashSet::new();
    let mut members = Vec::new();
    for st in board
        .top_stocks
        .iter()
        .take(12)
        .chain(board.weak_stocks.iter().take(4))
    {
        if seen.insert(st.security_id.as_str()) {
            members.push((st.security_id.clone(), st.security_name.clone()));
        }
    }
    ScorecardBoardRef {
        board_code: board.board_code.clone(),
        board_name: board.board_name.clone(),
        rank: board.rank,
        board_amount_billion_cny: round6(board.board_amount_billion_cny),
        trap_verdict: board.trap.as_ref().map(|t| t.verdict.clone()),
        trap_label: board.trap.as_ref().map(|t| t.label.clone()),
        top_authority_tier: board.top_authority_tier,
        front_run_risk: board.front_run_risk,
        members,
    }
}

/// Extract a compact, lossless `ScorecardDaySummary` from a sealed `DailyLinkageBrief`.
pub fn extract_scorecard_day_summary(brief: &DailyLinkageBrief) -> ScorecardDaySummary {
    let top10_board_codes: Vec<String> = brief
        .top_hot_concepts
        .iter()
        .take(10)
        .map(|c| c.board_code.clone())
        .collect();
    let mainline_top5: Vec<ScorecardBoardRef> = brief
        .top_hot_concepts
        .iter()
        .take(5)
        .map(extract_board_ref)
        .collect();
    let evening_top5: Vec<ScorecardBoardRef> = brief
        .evening_buzz_concepts
        .iter()
        .take(5)
        .map(extract_board_ref)
        .collect();
    let has_minute_data = brief.top_hot_concepts.iter().take(10).any(|b| {
        b.top_stocks
            .iter()
            .any(|s| s.first_seal_time.is_some() || s.seal_quality.is_some())
    });

    let mut carriers_by_sec: HashMap<String, (bool, ScorecardCarrierRef)> = HashMap::new();
    let mut carrier_order: Vec<String> = Vec::new();
    for board in brief.top_hot_concepts.iter().take(10) {
        let board_has_one_word = board
            .trap
            .as_ref()
            .is_some_and(|t| t.one_word_limit_up_count > 0)
            || board.top_stocks.iter().any(|s| s.is_one_word);
        for st in &board.top_stocks {
            if !st.is_limit_up_approx {
                continue;
            }
            let is_primary_match =
                st.primary_theme_code.as_deref() == Some(board.board_code.as_str());
            let candidate = ScorecardCarrierRef {
                security_id: st.security_id.clone(),
                security_name: st.security_name.clone(),
                board_name: board.board_name.clone(),
                board_rank: board.rank,
                board_has_one_word,
                is_one_word: st.is_one_word,
                streak_days: st.streak_days,
                first_seal_time: st.first_seal_time.clone(),
                last_seal_time: st.last_seal_time.clone(),
                open_board_count: st.open_board_count,
                turnover_health: st.turnover_health.clone(),
                primary_theme_code: st.primary_theme_code.clone(),
                seal_quality: st.seal_quality.clone(),
                carrier_note: st.carrier_note.clone(),
                role_tag: st.role_tag.clone(),
                anomaly_status: st.anomaly_status.clone(),
                amount_billion_cny: round6(st.amount_billion_cny),
            };
            match carriers_by_sec.get(&st.security_id) {
                None => {
                    carrier_order.push(st.security_id.clone());
                    carriers_by_sec.insert(st.security_id.clone(), (is_primary_match, candidate));
                }
                Some((prev_primary, _)) if is_primary_match && !*prev_primary => {
                    carriers_by_sec.insert(st.security_id.clone(), (true, candidate));
                }
                _ => {}
            }
        }
    }
    let carriers: Vec<ScorecardCarrierRef> = carrier_order
        .into_iter()
        .filter_map(|id| carriers_by_sec.remove(&id).map(|(_, c)| c))
        .collect();

    ScorecardDaySummary {
        market_session_date: brief.market_session_date,
        equal_weight_mean_ret: brief.market_pulse.equal_weight_mean_ret,
        has_minute_data,
        top10_board_codes,
        mainline_top5,
        evening_top5,
        carriers,
    }
}

pub(super) fn eval_board_ref_outcome(
    board: &ScorecardBoardRef,
    win: EvalWindow,
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, ScorecardBar>>,
) -> RealizedOutcome {
    let mut o1s = Vec::new();
    let mut c1s = Vec::new();
    let mut e1s = Vec::new();
    let mut c3s = Vec::new();
    let mut m3s = Vec::new();
    let mut seen = HashSet::new();

    for (sec_id, sec_name) in &board.members {
        if !seen.insert(sec_id.as_str()) {
            continue;
        }
        if let Some(res) = eval_stock_outcome(sec_id, sec_name, win, bars_by_sec) {
            if let Some(v) = res.open_1d {
                o1s.push(v);
            }
            if let Some(v) = res.close_1d {
                c1s.push(v);
            }
            if let Some(v) = res.excess_1d {
                e1s.push(v);
            }
            if let Some(v) = res.close_3d {
                c3s.push(v);
            }
            if let Some(v) = res.max_gain_3d {
                m3s.push(v);
            }
        }
    }

    RealizedOutcome {
        open_1d: finite_mean(&o1s),
        close_1d: finite_mean(&c1s),
        excess_1d: finite_mean(&e1s),
        upgraded_1d: None,
        close_3d: finite_mean(&c3s),
        max_gain_3d: finite_mean(&m3s),
    }
}

/// Collect exact deduplicated `(date, code)` bar keys needed across chronological day summaries,
/// sorted in `stock_daily_pkey (time, code)` order for fast batched PK lookups.
pub fn collect_scorecard_bar_keys(days_asc: &[ScorecardDaySummary]) -> Vec<(NaiveDate, String)> {
    if days_asc.len() < 2 {
        return Vec::new();
    }
    let mut keys: HashSet<(NaiveDate, String)> = HashSet::new();
    let eval_count = days_asc.len() - 1;
    for i in 0..eval_count {
        let cur = &days_asc[i];
        let target_dates = [
            Some(cur.market_session_date),
            Some(days_asc[i + 1].market_session_date),
            days_asc.get(i + 2).map(|d| d.market_session_date),
            days_asc.get(i + 3).map(|d| d.market_session_date),
        ];
        let mut day_codes: HashSet<&str> = HashSet::new();
        for board in cur.mainline_top5.iter().chain(cur.evening_top5.iter()) {
            for (code, _) in &board.members {
                day_codes.insert(code.as_str());
            }
        }
        for c in &cur.carriers {
            day_codes.insert(c.security_id.as_str());
        }
        for code in day_codes {
            for d in target_dates.into_iter().flatten() {
                keys.insert((d, code.to_string()));
            }
        }
    }
    let mut out: Vec<(NaiveDate, String)> = keys.into_iter().collect();
    out.sort();
    out
}

/// Collect all stock codes needed from sealed briefs to fetch bounded `stock_daily` bars in 1 query.
pub fn collect_scorecard_security_ids(briefs: &[DailyLinkageBrief]) -> Vec<String> {
    let mut codes = HashSet::new();
    for b in briefs {
        for board in b
            .top_hot_concepts
            .iter()
            .take(10)
            .chain(b.evening_buzz_concepts.iter().take(8))
        {
            for st in board
                .top_stocks
                .iter()
                .take(12)
                .chain(board.weak_stocks.iter().take(4))
            {
                codes.insert(st.security_id.clone());
            }
        }
    }
    let mut out: Vec<String> = codes.into_iter().collect();
    out.sort();
    out
}
