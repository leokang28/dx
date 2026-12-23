//! Multi-board watchlist assembly, low-first-board candidates, and macro-light gating.
use super::{
    NextDayWatchItem, anchors::fill_watch_item_execution,
    selector::select_board_watchlist_with_policy,
};
use crate::domain::{
    daily_brief::{
        BoardLinkageSnapshot, BoardStockRankRow, DailyLinkageBrief, MacroLights,
        evaluate_charter_position_tier_with_policy,
    },
    policy_config::{DxPolicyConfig, WatchlistPolicy},
};
use std::collections::{BTreeSet, HashMap};

/// Trading Charter v1.0 complementary selector: surfaces up to 2 clean `10cm` main-board
/// core/capacity candidates per active mainline board that have NOT yet hit limit-up today,
/// so early-session (`09:30-09:45`) first-board leaders (like `鸣志电器` / `东方通信` on their
/// pre-limit-up day) are never missed. Displays trailing 5-day return factually without hard cutoffs.
pub fn select_board_low_first_board_candidates(
    board: &BoardLinkageSnapshot,
    exclude_ids: &BTreeSet<&str>,
) -> Vec<NextDayWatchItem> {
    let is_10cm = |s: &BoardStockRankRow| -> bool {
        !s.security_id.starts_with("30")
            && !s.security_id.starts_with("68")
            && !s.security_id.ends_with(".BJ")
    };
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
    let is_high_rec = |s: &BoardStockRankRow| -> bool {
        s.is_core
            || s.role_tag.as_deref() == Some("容量中军")
            || s.news_relevance_score.is_some_and(|v| v >= 0.65)
            || s.amount_billion_cny >= 10.0
    };

    let mut cands: Vec<&BoardStockRankRow> = board
        .top_stocks
        .iter()
        .filter(|s| {
            !s.security_name.contains("ST")
                && is_10cm(s)
                && !exclude_ids.contains(s.security_id.as_str())
                && belongs_to_board_drive(s)
                && !s.is_limit_up_approx
                && !s.is_one_word
                && !s.touched_limit_up_broken
                && !matches!(s.anomaly_status.as_deref(), Some("imminent" | "triggered"))
                && !matches!(
                    s.turnover_health.as_deref(),
                    Some("爆量分歧" | "突发爆量" | "高位强换手")
                )
                && s.daily_ret.is_some_and(|r| (0.01..0.095).contains(&r))
                && s.amount_billion_cny >= 3.0
                && is_high_rec(s)
        })
        .collect();

    cands.sort_by(|a, b| {
        let ca = a.is_core || a.role_tag.as_deref() == Some("容量中军");
        let cb = b.is_core || b.role_tag.as_deref() == Some("容量中军");
        cb.cmp(&ca)
            .then_with(|| {
                b.daily_ret
                    .unwrap_or(0.0)
                    .total_cmp(&a.daily_ret.unwrap_or(0.0))
            })
            .then_with(|| b.amount_billion_cny.total_cmp(&a.amount_billion_cny))
    });

    cands
        .into_iter()
        .take(2)
        .map(|s| {
            let r5_txt = s
                .ret_5d
                .map(|r| format!("5日{:+.1}%", r * 100.0))
                .unwrap_or_else(|| "5日—".to_string());
            let role_hint = if s.role_tag.as_deref() == Some("容量中军") {
                "10cm容量中军"
            } else if s.is_core {
                "10cm核心标的"
            } else {
                "10cm高流动性标的"
            };
            fill_watch_item_execution(
                "core_cap",
                "首板备选",
                board,
                s,
                0,
                None,
                format!("{role_hint}({r5_txt})·明早09:30-09:45看板块龙头表态后主动走强/首板确认"),
            )
        })
        .collect()
}

/// Build focused market-wide next-day watchlist (<= 6 deduped strong-seal stocks across up to 2
/// independent clean core mainline families within Top 8 hot boards; strictly NO forced fallback
/// stuffing when no board qualifies, and NO speculative non-limit-up first-board guessing).
pub fn build_next_day_watchlist_full(brief: &DailyLinkageBrief) -> Vec<NextDayWatchItem> {
    build_next_day_watchlist_full_with_policy(brief, &WatchlistPolicy::default())
}

/// Policy-parameterized market-wide next-day watchlist builder honoring `dx-policy.toml`.
pub fn build_next_day_watchlist_full_with_policy(
    brief: &DailyLinkageBrief,
    wl_policy: &WatchlistPolicy,
) -> Vec<NextDayWatchItem> {
    let mut code_to_family: HashMap<&str, usize> = HashMap::new();
    for (idx, fam) in brief.mainline_families.iter().enumerate() {
        code_to_family.insert(fam.anchor_board_code.as_str(), idx);
        for cd in &fam.member_board_codes {
            code_to_family.insert(cd.as_str(), idx);
        }
    }

    let total_mkt = brief.market_pulse.total_amount_billion_cny;
    let min_share = wl_policy.min_board_mkt_share;
    let max_families = wl_policy.max_families.max(1);
    let max_total = wl_policy.max_total_stocks.max(1);
    let clean_boards: Vec<&BoardLinkageSnapshot> = brief
        .top_hot_concepts
        .iter()
        .take(8)
        .filter(|b| {
            let tv = b
                .trap
                .as_ref()
                .map(|t| t.verdict.as_str())
                .unwrap_or("clean");
            let share_ok =
                total_mkt <= 0.0 || (b.board_amount_billion_cny / total_mkt) >= min_share;
            tv != "trap_warning" && share_ok
        })
        .collect();
    if clean_boards.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut used_families: BTreeSet<usize> = BTreeSet::new();
    let mut picked_boards = 0usize;

    for b in clean_boards {
        if let Some(&fi) = code_to_family.get(b.board_code.as_str())
            && used_families.contains(&fi)
        {
            continue;
        }
        let picks: Vec<NextDayWatchItem> = select_board_watchlist_with_policy(b, wl_policy)
            .into_iter()
            .filter(|item| !seen.contains(&item.security_id))
            .collect();
        if !picks.iter().any(|p| p.slot_kind != "anchor") {
            continue;
        }
        if let Some(&fi) = code_to_family.get(b.board_code.as_str()) {
            used_families.insert(fi);
        }
        picked_boards += 1;
        let seal_take: Vec<NextDayWatchItem> = picks
            .into_iter()
            .take(3.min(max_total.saturating_sub(out.len())))
            .collect();
        for item in seal_take {
            if out.len() >= max_total {
                break;
            }
            if seen.insert(item.security_id.clone()) {
                out.push(item);
            }
        }
        if picked_boards >= max_families || out.len() >= max_total {
            break;
        }
    }
    out
}

/// Macro-gated next-day watchlist: enforces strict empty buyable list (`[]`) on chaos days
/// (`mainline == none`) or defense days (`0成空仓`), preserving discipline over forced picks.
pub fn build_next_day_watchlist_with_lights(
    brief: &DailyLinkageBrief,
    lights: Option<&MacroLights>,
) -> Vec<NextDayWatchItem> {
    build_next_day_watchlist_with_policy(brief, lights, &DxPolicyConfig::default())
}

/// Policy-parameterized macro-gated next-day watchlist builder.
pub fn build_next_day_watchlist_with_policy(
    brief: &DailyLinkageBrief,
    lights: Option<&MacroLights>,
    policy: &DxPolicyConfig,
) -> Vec<NextDayWatchItem> {
    if let Some(ml) = lights {
        if ml.mainline.code == "none" {
            return Vec::new();
        }
        if evaluate_charter_position_tier_with_policy(brief, Some(ml), policy).tier_code
            == "defense"
        {
            return Vec::new();
        }
    }
    build_next_day_watchlist_full_with_policy(brief, &policy.watchlist)
}

/// Core strong-seal next-day watchlist (<= 6 deduped stocks across up to 2 independent clean
/// mainline families).
pub fn build_next_day_watchlist(brief: &DailyLinkageBrief) -> Vec<NextDayWatchItem> {
    build_next_day_watchlist_full(brief)
        .into_iter()
        .filter(|item| item.slot_kind != "core_cap")
        .take(6)
        .collect()
}
