//! Stage 4 (part 2): Per-board news ranking, echelon stock sorting, ignition leaders, and 5-way union pool.
use super::{
    board_catalyst::board_news_item_weight as item_weight, board_traps::BoardBuildContext,
};
use crate::domain::{
    daily_brief::{BoardNewsItem, BoardStockRankRow, StockSnapshot, round_opt, round6},
    market_catalog::{ConceptBoardDef, ConceptMemberInfo},
    microstructure::{classify_stock_role, classify_turnover_health},
    news_enrichment::is_recap_or_digest_title,
    news_scoring::{AuthorityTier, NoticeFlag},
};
use std::collections::BTreeSet;

pub(super) struct BoardStocksOutput {
    pub clarification_count: usize,
    pub notice_risk_count: usize,
    pub top_authority_tier: Option<AuthorityTier>,
    pub ignition_leaders: Vec<String>,
    pub top_stocks: Vec<BoardStockRankRow>,
    pub weak_stocks: Vec<BoardStockRankRow>,
}

pub(super) fn build_board_news_and_stocks<'a>(
    ctx: &BoardBuildContext<'a>,
    b: &ConceptBoardDef,
    active_mems: &mut [(&'a ConceptMemberInfo, &'a StockSnapshot)],
    news_list: &mut Vec<BoardNewsItem>,
    policy_backing_tier: Option<AuthorityTier>,
    max_streak_in_board: usize,
) -> BoardStocksOutput {
    let stock_relevance_map = ctx.stock_relevance_map;
    let mentioned_stocks_today = ctx.mentioned_stocks_today;

    let clarification_count = news_list
        .iter()
        .filter(|n| n.notice_flag == Some(NoticeFlag::Clarification))
        .count();
    let notice_risk_count = news_list
        .iter()
        .filter(|n| {
            matches!(
                n.notice_flag,
                Some(NoticeFlag::RegulatoryRisk | NoticeFlag::ExternalHeadwind)
            )
        })
        .count();
    let top_authority_tier = news_list
        .iter()
        .filter_map(|n| n.authority_tier)
        .filter(|t| *t != AuthorityTier::Digest)
        .max()
        .or(policy_backing_tier)
        .or_else(|| news_list.iter().filter_map(|n| n.authority_tier).max());

    // Sort latest news: non-digest before omnibus digests, evening before daytime,
    // higher authority tier first (T1 > T2 > T3 > T4 > Digest), then effective weight,
    // then raw level (A > B > C), then latest published_at.
    let level_rank = |lvl: &str| match lvl {
        "A" => 0u8,
        "B" => 1,
        _ => 2,
    };
    news_list.sort_by(|a, b| {
        let da = usize::from(
            a.authority_tier == Some(AuthorityTier::Digest) || is_recap_or_digest_title(&a.title),
        );
        let db = usize::from(
            b.authority_tier == Some(AuthorityTier::Digest) || is_recap_or_digest_title(&b.title),
        );
        let pa = usize::from(a.session_phase != "evening_after_close");
        let pb = usize::from(b.session_phase != "evening_after_close");
        let ta = a.authority_tier.unwrap_or(AuthorityTier::T4);
        let tb = b.authority_tier.unwrap_or(AuthorityTier::T4);
        da.cmp(&db)
            .then_with(|| pa.cmp(&pb))
            .then_with(|| tb.cmp(&ta))
            .then_with(|| item_weight(b).total_cmp(&item_weight(a)))
            .then_with(|| level_rank(&a.level).cmp(&level_rank(&b.level)))
            .then_with(|| b.published_at.cmp(&a.published_at))
    });
    news_list.truncate(10);

    // Rank stocks inside this board by Hot-Money Echelon priority (P0-2 + P1-1):
    //   Tier 0: Non-ST continuous limit-ups (streak DESC -> earliest seal -> amount DESC)
    //   Tier 1: Non-ST 20cm/30cm limit-ups (earliest seal -> daily_ret DESC -> amount DESC)
    //   Tier 2: Non-ST 10cm first-board limit-ups (earliest seal -> amount DESC)
    //   Tier 3: Non-limit-up or ST stocks (daily_ret DESC -> amount DESC)
    let echelon_tier = |st: &StockSnapshot| -> u8 {
        if !st.is_st && st.is_limit_up {
            if st.streak_days >= 2 {
                0
            } else if st.lim_th >= 0.19 {
                1
            } else {
                2
            }
        } else {
            3
        }
    };
    fn seal_key(st: &StockSnapshot) -> &str {
        st.microstructure
            .as_ref()
            .and_then(|ms| ms.first_seal_time.as_deref())
            .unwrap_or("99:99")
    }
    active_mems.sort_by(|a, b| {
        let ta = echelon_tier(a.1);
        let tb = echelon_tier(b.1);
        ta.cmp(&tb)
            .then_with(|| {
                if ta == 0 {
                    b.1.streak_days.cmp(&a.1.streak_days)
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| {
                if ta <= 2 {
                    seal_key(a.1).cmp(seal_key(b.1))
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| {
                if ta == 3 {
                    b.1.daily_ret
                        .unwrap_or(-99.0)
                        .total_cmp(&a.1.daily_ret.unwrap_or(-99.0))
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| b.1.amount_cny.total_cmp(&a.1.amount_cny))
            .then_with(|| a.1.code.cmp(&b.1.code))
    });

    // Build chronological intraday ignition sequence (earliest sealed limit-ups in board).
    let ignition_leaders: Vec<String> = {
        let mut sealed_mems: Vec<(&str, &str, usize, f64)> = active_mems
            .iter()
            .filter(|(_, st)| !st.is_st && st.is_limit_up)
            .filter_map(|(_, st)| {
                let ft = st
                    .microstructure
                    .as_ref()
                    .and_then(|ms| ms.first_seal_time.as_deref())?;
                Some((ft, st.name.as_str(), st.streak_days, st.amount_cny))
            })
            .collect();
        sealed_mems.sort_by(|a, b| a.0.cmp(b.0).then_with(|| b.3.total_cmp(&a.3)));
        sealed_mems
            .into_iter()
            .take(3)
            .map(|(ft, name, st, _)| {
                if st >= 2 {
                    format!("{name}({ft}·{st}板)")
                } else {
                    format!("{name}({ft})")
                }
            })
            .collect()
    };

    let max_one_word_streak: usize = active_mems
        .iter()
        .filter(|(_, st)| !st.is_st && st.is_one_word_lu)
        .map(|(_, st)| st.streak_days)
        .max()
        .unwrap_or(0);

    let to_rank_row = |rank: usize, m: &ConceptMemberInfo, st: &StockSnapshot| {
        let rel = stock_relevance_map.get(&(b.board_code.clone(), st.code.clone()));
        let anom_active = st.anomaly.status != "safe";
        let ms = st.microstructure.as_ref();
        let first_seal = ms.and_then(|x| x.first_seal_time.as_deref());
        let role_tag = classify_stock_role(
            st.is_st,
            st.streak_days,
            max_streak_in_board,
            st.is_limit_up,
            st.lim_th,
            st.daily_ret,
            st.ret_5d,
            st.float_cap_yi,
            st.amount_cny / 1e8,
            first_seal,
        )
        .map(str::to_string);
        let turnover_health = classify_turnover_health(
            st.is_one_word_lu,
            st.is_limit_up,
            st.turnover_pct,
            st.amount_vs_prev,
        )
        .map(str::to_string);
        let seal_quality = ms.and_then(|x| x.seal_quality.clone());
        let is_late_seal = seal_quality.as_deref() == Some("late_raid")
            || first_seal.is_some_and(|t| t >= "14:15");
        let is_early_seal = first_seal.is_some_and(|t| t <= "10:00") && !is_late_seal;
        let is_safe_streak =
            st.streak_days >= 2 && !matches!(st.anomaly.status.as_str(), "imminent" | "triggered");
        // Only >=2-board one-word stocks establish true height-setting anchor guidance
        // (isolated 1-board announcement one-words do NOT anchor a sector).
        // Runner-up turnover carriers must be genuinely early-buyable (<=10:00) or >=2-board safe cores.
        let carrier_note = if !st.is_st && st.is_limit_up {
            if max_one_word_streak >= 2 {
                if st.is_one_word_lu {
                    if st.streak_days >= 3 {
                        Some("高位一字锚·防一致".to_string())
                    } else if st.streak_days >= 2 {
                        Some("2板一字锚·仅观望".to_string())
                    } else {
                        None
                    }
                } else if !is_late_seal && (is_early_seal || is_safe_streak) {
                    Some("一字锚·次强换手".to_string())
                } else {
                    None
                }
            } else if !st.is_one_word_lu && is_early_seal && is_safe_streak {
                Some("早盘核心换手".to_string())
            } else {
                None
            }
        } else {
            None
        };
        BoardStockRankRow {
            rank,
            security_id: st.code.clone(),
            security_name: st.name.clone(),
            is_core: m.is_core,
            close: st.close,
            daily_ret: round_opt(st.daily_ret),
            excess_ret: round_opt(st.excess_ret),
            ret_3d: round_opt(st.ret_3d),
            ret_5d: round_opt(st.ret_5d),
            amount_billion_cny: round6(st.amount_cny / 1e8),
            amount_ratio_20d: round_opt(st.amount_ratio_20d),
            is_limit_up_approx: st.is_limit_up,
            news_mentioned_today: mentioned_stocks_today.contains(&st.code),
            assoc_desc: m.assoc_desc.clone(),
            news_relevance_score: rel.map(|(s, _)| *s),
            matched_news_title: rel.map(|(_, t)| t.clone()),
            streak_days: (st.streak_days >= 2).then_some(st.streak_days),
            is_one_word: st.is_one_word_lu,
            touched_limit_up_broken: st.touched_limit_up_broken,
            anomaly_10d_dev: anom_active.then_some(st.anomaly.dev_10d).flatten(),
            anomaly_30d_dev: anom_active.then_some(st.anomaly.dev_30d).flatten(),
            anomaly_next_headroom: anom_active
                .then_some(st.anomaly.next_day_min_headroom)
                .flatten(),
            anomaly_status: anom_active.then(|| st.anomaly.status.clone()),
            float_cap_yi: round_opt(st.float_cap_yi),
            turnover_pct: round_opt(st.turnover_pct),
            amount_vs_prev: round_opt(st.amount_vs_prev),
            role_tag,
            turnover_health,
            first_seal_time: ms.and_then(|x| x.first_seal_time.clone()),
            last_seal_time: ms.and_then(|x| x.last_seal_time.clone()),
            open_board_count: ms.map(|x| x.open_board_count),
            late_session_amt_ratio: ms.and_then(|x| x.late_session_amt_ratio),
            intraday_rebound_amp: ms.and_then(|x| x.intraday_rebound_amp),
            vwap_support_ratio: ms.and_then(|x| x.vwap_support_ratio),
            underwater_time_ratio: ms.and_then(|x| x.underwater_time_ratio),
            seal_quality,
            carrier_note,
            primary_theme: None,
            primary_theme_code: None,
            co_themes: Vec::new(),
            theme_evidence: None,
            theme_evidence_detail: None,
        }
    };
    // 5-way union candidate pool per board (prevents oversized intraday spikes or non-core
    // cross-theme mega-caps from hiding 5-day trend leaders, genuine sector core capacity,
    // low-position core volume ignitions, or RAG-matched stocks):
    //   1) Intraday echelon Top 12
    //   2) 5-day trend leaders Top 6 (`ret_5d`)
    //   3) High-turnover institutional cores Top 6 (`amount_cny`)
    //   4) Semantically business-relevant stocks Top 4 (`news_relevance_score`)
    //   5) Sector-core (`is_core`) capacity Top 4 + low-position volume-ignition Top 3
    let mut picked_indices: Vec<usize> = Vec::with_capacity(34);
    let mut seen_idx: BTreeSet<usize> = BTreeSet::new();
    let mut push_idx = |idx: usize| {
        if seen_idx.insert(idx) {
            picked_indices.push(idx);
        }
    };
    for i in 0..active_mems.len().min(12) {
        push_idx(i);
    }
    // 2) 5-day trend leaders Top 6
    let mut by_5d: Vec<(usize, f64)> = active_mems
        .iter()
        .enumerate()
        .filter_map(|(i, (_, st))| st.ret_5d.map(|r| (i, r)))
        .collect();
    by_5d.sort_by(|a, c| c.1.total_cmp(&a.1));
    for (i, _) in by_5d.into_iter().take(6) {
        push_idx(i);
    }
    // 3) High-turnover institutional cores Top 6
    let mut by_amt: Vec<(usize, f64)> = active_mems
        .iter()
        .enumerate()
        .map(|(i, (_, st))| (i, st.amount_cny))
        .collect();
    by_amt.sort_by(|a, c| c.1.total_cmp(&a.1));
    for (i, _) in by_amt.into_iter().take(6) {
        push_idx(i);
    }
    // 4) Semantically business-relevant stocks Top 4
    let mut by_rel: Vec<(usize, f64)> = active_mems
        .iter()
        .enumerate()
        .filter_map(|(i, (_, st))| {
            stock_relevance_map
                .get(&(b.board_code.clone(), st.code.clone()))
                .map(|(sc, _)| (i, *sc))
        })
        .collect();
    by_rel.sort_by(|a, c| c.1.total_cmp(&a.1));
    for (i, _) in by_rel.into_iter().take(4) {
        push_idx(i);
    }
    // 5a) Genuine sector-core (`is_core`) capacity leaders Top 4 not yet picked (prevents
    //     non-core cross-theme giants from crowding out core robotics/auto/chip bellwethers).
    let mut core_cap: Vec<(usize, f64)> = active_mems
        .iter()
        .enumerate()
        .filter(|(i, (m, st))| {
            !seen_idx.contains(i)
                && !st.is_st
                && m.is_core
                && st.amount_cny >= 3e8
                && st.daily_ret.is_some_and(|r| r > -0.02)
        })
        .map(|(i, (_, st))| (i, st.amount_cny))
        .collect();
    core_cap.sort_by(|a, c| c.1.total_cmp(&a.1));
    for (i, _) in core_cap.into_iter().take(4) {
        if seen_idx.insert(i) {
            picked_indices.push(i);
        }
    }
    // 5b) Sector-core low-position volume-ignition sleepers Top 3 not yet picked (once
    //     clearing the >=5亿 capacity floor, rank by actual ignition strength `daily_ret`
    //     rather than duplicating 5a's raw turnover sort).
    let mut core_ignite: Vec<(usize, bool, f64, f64)> = active_mems
        .iter()
        .enumerate()
        .filter_map(|(i, (m, st))| {
            if seen_idx.contains(&i) || st.is_st || !m.is_core || st.amount_cny < 3e8 {
                return None;
            }
            let dr = st.daily_ret?;
            let r5 = st.ret_5d.unwrap_or(dr);
            let vol_exp = st.amount_vs_prev.is_some_and(|v| v >= 1.25)
                || st.amount_ratio_20d.is_some_and(|v| v >= 1.15);
            if dr >= 0.015 && r5 <= 0.16 && vol_exp {
                Some((i, st.amount_cny >= 5e8, dr, st.amount_cny))
            } else {
                None
            }
        })
        .collect();
    core_ignite.sort_by(|a, c| {
        c.1.cmp(&a.1)
            .then_with(|| c.2.total_cmp(&a.2))
            .then_with(|| c.3.total_cmp(&a.3))
    });
    for (i, _, _, _) in core_ignite.into_iter().take(3) {
        if seen_idx.insert(i) {
            picked_indices.push(i);
        }
    }
    // Keep canonical intraday rank order in JSON; frontend supports instant 5-mode sorting.
    picked_indices.sort_unstable();
    let top_stocks: Vec<BoardStockRankRow> = picked_indices
        .into_iter()
        .map(|i| {
            let (m, st) = active_mems[i];
            to_rank_row(i + 1, m, st)
        })
        .collect();
    let weak_stocks: Vec<BoardStockRankRow> = if active_mems.len() > 15 {
        let total_m = active_mems.len();
        active_mems
            .iter()
            .rev()
            .take(3)
            .enumerate()
            .map(|(i, (m, st))| to_rank_row(total_m - i, m, st))
            .collect()
    } else {
        Vec::new()
    };

    BoardStocksOutput {
        clarification_count,
        notice_risk_count,
        top_authority_tier,
        ignition_leaders,
        top_stocks,
        weak_stocks,
    }
}
