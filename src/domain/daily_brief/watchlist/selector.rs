//! Per-board quality-first next-day watchlist selector.
use super::{NextDayWatchItem, anchors::fill_watch_item_execution};
use crate::domain::{
    daily_brief::{BoardLinkageSnapshot, BoardStockRankRow},
    policy_config::WatchlistPolicy,
};
use std::collections::BTreeSet;

/// Pure first-principles next-day watchlist selector for a single hot board (strictly quality-first,
/// no low-win-rate non-limit-up padding):
///   1) `风向锚` (max 1): `>=2`-board one-word or anomaly-risk `>=3`-board space anchor (watch order book only)
///   2) `主力盯盘` (max 2): clean actionable turnover limit-ups (excludes `>=14:15` first/last re-seal,
///      `>=3` open-board blows, `爆量分歧`, anomaly-risk, and prefers 10cm主板 so 20cm doesn't crowd out
///      10cm early seals; ordered strictly by streak DESC -> early seal `<=10:00` -> seal time ASC -> core -> amount DESC)
///   3) `20cm弹性` (max 1): clean non-late, non-messy 20cm/30cm limit-up vanguard.
pub fn select_board_watchlist(board: &BoardLinkageSnapshot) -> Vec<NextDayWatchItem> {
    select_board_watchlist_with_policy(board, &WatchlistPolicy::default())
}

/// Policy-parameterized per-board watchlist selector honoring `dx-policy.toml` thresholds.
pub fn select_board_watchlist_with_policy(
    board: &BoardLinkageSnapshot,
    wl_policy: &WatchlistPolicy,
) -> Vec<NextDayWatchItem> {
    let mut out: Vec<NextDayWatchItem> = Vec::with_capacity(4);
    let mut used: BTreeSet<&str> = BTreeSet::new();
    let late_cutoff = wl_policy.late_raid_cutoff.as_str();
    let early_cutoff = wl_policy.early_seal_cutoff.as_str();
    let messy_open_min = wl_policy.max_open_board_count.saturating_add(1);
    let min_primary_amt = wl_policy.min_primary_amount_yi;

    let is_late = |s: &BoardStockRankRow| -> bool {
        s.seal_quality.as_deref() == Some("late_raid")
            || s.first_seal_time
                .as_deref()
                .is_some_and(|t| t >= late_cutoff)
            || s.last_seal_time
                .as_deref()
                .is_some_and(|t| t >= late_cutoff)
    };
    let is_messy = |s: &BoardStockRankRow| -> bool {
        s.open_board_count.is_some_and(|n| n >= messy_open_min)
            || matches!(
                s.turnover_health.as_deref(),
                Some("爆量分歧" | "突发爆量" | "高位强换手")
            )
    };
    let morning_seal_bucket = |s: &BoardStockRankRow| -> u8 {
        match s.first_seal_time.as_deref() {
            Some(t) if t <= "09:40" => 0,
            Some(t) if t <= early_cutoff => 1,
            Some(_) => 2,
            None => 3,
        }
    };
    let is_pure_primary = |s: &BoardStockRankRow| -> bool {
        s.primary_theme_code.as_deref() == Some(board.board_code.as_str())
    };
    let is_early = |s: &BoardStockRankRow| -> bool {
        !is_late(s)
            && !is_messy(s)
            && s.first_seal_time
                .as_deref()
                .is_some_and(|t| t <= early_cutoff)
    };
    let is_anom_risk = |s: &BoardStockRankRow| -> bool {
        matches!(s.anomaly_status.as_deref(), Some("imminent" | "triggered"))
    };
    let is_20cm = |s: &BoardStockRankRow| -> bool {
        s.security_id.starts_with("30")
            || s.security_id.starts_with("68")
            || s.security_id.ends_with(".BJ")
    };
    let streak_of = |s: &BoardStockRankRow| -> usize {
        s.streak_days
            .unwrap_or(if s.is_limit_up_approx { 1 } else { 0 })
    };
    let non_st = |s: &BoardStockRankRow| -> bool { !s.security_name.contains("ST") };
    // Exclude cross-board "borrowed" stocks whose primary intraday driving funds belong to another
    // theme (unless genuine dual-line resonance includes this board).
    // Exclude cross-board "borrowed" stocks whose primary intraday driving funds belong to another
    // theme (unless genuine dual-line resonance includes this board) AND exclude "独立逻辑" stocks.
    let belongs_to_board_drive = |s: &BoardStockRankRow| -> bool {
        if s.theme_evidence.as_deref() == Some("independent")
            || s.primary_theme.as_deref() == Some("独立逻辑")
        {
            return false;
        }
        match s.primary_theme_code.as_deref() {
            None => true,
            Some(code) => {
                code == board.board_code || s.co_themes.iter().any(|t| t == &board.board_name)
            }
        }
    };
    let resonance_suffix = |s: &BoardStockRankRow| -> String {
        if s.co_themes.is_empty() {
            return String::new();
        }
        if s.primary_theme.as_deref() == Some(board.board_name.as_str()) {
            format!(" · 双线共振+{}", s.co_themes.join("+"))
        } else if let Some(pt) = s.primary_theme.as_deref() {
            format!(" · 双线共振(主:{pt})")
        } else {
            String::new()
        }
    };

    // Slot 1: 风向锚 / 分歧高标 (max 1) — >=2-board one-word anchor, >=3-board anomaly-risk
    // space anchor, or >=2-board high-streak messy/divergence turnover leader (never hide real
    // space leaders; surface them honestly with objective risk flags for watch-only reference).
    let mut ow_anchors: Vec<&BoardStockRankRow> = board
        .top_stocks
        .iter()
        .filter(|s| non_st(s) && belongs_to_board_drive(s) && s.is_one_word && streak_of(s) >= 2)
        .collect();
    ow_anchors.sort_by(|a, b| {
        streak_of(b)
            .cmp(&streak_of(a))
            .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
    });
    let anchor_pick = ow_anchors
        .first()
        .copied()
        .or_else(|| {
            board
                .top_stocks
                .iter()
                .filter(|s| {
                    non_st(s)
                        && belongs_to_board_drive(s)
                        && s.is_limit_up_approx
                        && streak_of(s) >= 3
                        && is_anom_risk(s)
                })
                .max_by(|a, b| {
                    streak_of(a)
                        .cmp(&streak_of(b))
                        .then_with(|| a.amount_billion_cny.total_cmp(&b.amount_billion_cny))
                })
        })
        .or_else(|| {
            board
                .top_stocks
                .iter()
                .filter(|s| {
                    non_st(s)
                        && belongs_to_board_drive(s)
                        && s.is_limit_up_approx
                        && !s.is_one_word
                        && !is_late(s)
                        && !s.touched_limit_up_broken
                        && streak_of(s) >= 2
                        && is_messy(s)
                })
                .max_by(|a, b| {
                    streak_of(a)
                        .cmp(&streak_of(b))
                        .then_with(|| a.amount_billion_cny.total_cmp(&b.amount_billion_cny))
                })
        });
    let has_anchor = anchor_pick.is_some();
    if let Some(s) = anchor_pick {
        used.insert(s.security_id.as_str());
        let st = streak_of(s);
        let (slot_lbl, note) = if s.is_one_word && st >= 3 {
            (
                "风向锚",
                format!("{st}板高位一字锚·明早看封单防一致分歧（只看风向不追买）"),
            )
        } else if s.is_one_word {
            (
                "风向锚",
                "2板启动一字锚·明早看封单强度定板块高度（只看风向不追买）".to_string(),
            )
        } else if is_anom_risk(s) {
            (
                "风向锚",
                format!("{st}板触异动高标·只作板块高度锚（防异动核按钮）"),
            )
        } else {
            let mut flags = Vec::new();
            if let Some(ob) = s.open_board_count
                && ob >= 3
            {
                flags.push(format!("{ob}炸"));
            }
            if let Some(th) = s.turnover_health.as_deref() {
                flags.push(th.to_string());
            }
            let f_txt = if flags.is_empty() {
                "分歧换手".to_string()
            } else {
                flags.join("·")
            };
            (
                "分歧高标",
                format!("{st}板分歧高标({f_txt})·明早观察弱转强承接与风向（高波动防核按钮）"),
            )
        };
        out.push(fill_watch_item_execution(
            "anchor",
            slot_lbl,
            board,
            s,
            st,
            s.first_seal_time.clone(),
            note,
        ));
    }

    // Shared clean turnover limit-up pool: excludes late/re-sealed-after-14:15, >=3 blows, 爆量分歧,
    // anomaly risk, and cross-board borrowed stocks driven by another theme.
    let clean_limit_ups: Vec<&BoardStockRankRow> = board
        .top_stocks
        .iter()
        .filter(|s| {
            non_st(s)
                && belongs_to_board_drive(s)
                && !used.contains(s.security_id.as_str())
                && s.is_limit_up_approx
                && !s.is_one_word
                && !is_late(s)
                && !is_messy(s)
                && !is_anom_risk(s)
                && !s.touched_limit_up_broken
        })
        .collect();

    // Slot 2: 主力盯盘 (max 2) — clean 10cm strong turnover seals first (falling back to 20cm only if no 10cm exists)
    let mut primaries: Vec<&BoardStockRankRow> = clean_limit_ups
        .iter()
        .copied()
        .filter(|s| !is_20cm(s))
        .collect();
    if primaries.is_empty() {
        primaries = clean_limit_ups.clone();
    }
    if primaries
        .iter()
        .any(|s| s.amount_billion_cny >= min_primary_amt)
    {
        primaries.retain(|s| s.amount_billion_cny >= min_primary_amt);
    }
    primaries.sort_by(|a, b| {
        let sa = streak_of(a);
        let sb = streak_of(b);
        let a_cont = sa >= 2;
        let b_cont = sb >= 2;
        let a_core = a.is_core
            || !a.co_themes.is_empty()
            || a.news_relevance_score.is_some_and(|v| v >= 0.72);
        let b_core = b.is_core
            || !b.co_themes.is_empty()
            || b.news_relevance_score.is_some_and(|v| v >= 0.72);
        b_cont
            .cmp(&a_cont)
            .then_with(|| sb.cmp(&sa))
            .then_with(|| is_early(b).cmp(&is_early(a)))
            // Bucket ONLY morning seals (<=09:40, 09:41-10:00) so 1-min opening resonance noise
            // doesn't override pure primary-theme ownership and capacity; after 10:00, restore strict
            // seal-time order so late afternoon giants don't displace earlier seals.
            .then_with(|| morning_seal_bucket(a).cmp(&morning_seal_bucket(b)))
            .then_with(|| is_pure_primary(b).cmp(&is_pure_primary(a)))
            .then_with(|| {
                if morning_seal_bucket(a) <= 1 {
                    b_core
                        .cmp(&a_core)
                        .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
                        .then_with(|| {
                            a.first_seal_time
                                .as_deref()
                                .unwrap_or("99:99")
                                .cmp(b.first_seal_time.as_deref().unwrap_or("99:99"))
                        })
                } else {
                    a.first_seal_time
                        .as_deref()
                        .unwrap_or("99:99")
                        .cmp(b.first_seal_time.as_deref().unwrap_or("99:99"))
                        .then_with(|| b_core.cmp(&a_core))
                        .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
                }
            })
    });
    for s in primaries.into_iter().take(2) {
        used.insert(s.security_id.as_str());
        let st = streak_of(s);
        let base_note = if st >= 2 {
            format!(
                "盯{st}进{}·看早盘承接或换手封板（忌09:25无量虚高追单）",
                st + 1
            )
        } else if has_anchor {
            "盯1进2·看风向锚封单 + 开盘承接转强/扫板确认".to_string()
        } else {
            "盯1进2·看早盘承接/换手封板确认".to_string()
        };
        let note = format!("{base_note}{}", resonance_suffix(s));
        out.push(fill_watch_item_execution(
            "primary",
            "主力盯盘",
            board,
            s,
            st,
            s.first_seal_time.clone(),
            note,
        ));
    }

    // Slot 3: Complementary clean 20cm/30cm elastic limit-up (max 1; no non-limit-up padding)
    let mut elastics: Vec<&BoardStockRankRow> = clean_limit_ups
        .into_iter()
        .filter(|s| !used.contains(s.security_id.as_str()) && is_20cm(s))
        .collect();
    elastics.sort_by(|a, b| {
        let a_core = a.is_core
            || !a.co_themes.is_empty()
            || a.news_relevance_score.is_some_and(|v| v >= 0.72);
        let b_core = b.is_core
            || !b.co_themes.is_empty()
            || b.news_relevance_score.is_some_and(|v| v >= 0.72);
        a.first_seal_time
            .as_deref()
            .unwrap_or("99:99")
            .cmp(b.first_seal_time.as_deref().unwrap_or("99:99"))
            .then_with(|| b_core.cmp(&a_core))
            .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
    });
    if let Some(s) = elastics.first().copied() {
        used.insert(s.security_id.as_str());
        out.push(fill_watch_item_execution(
            "elastic",
            "20cm弹性",
            board,
            s,
            streak_of(s),
            s.first_seal_time.clone(),
            format!(
                "创业/科创高弹性先锋·看早盘承接或板块共振套利{}",
                resonance_suffix(s)
            ),
        ));
    }

    out
}
