//! Stage 4a (part 2): Pure-peer anti-contamination, dual-line resonance, and row attachment.
use super::theme_scoring::{DynamicAttribution, PeerLuIndex, score_candidate_boards};
use crate::domain::{
    daily_brief::{BoardLinkageSnapshot, StockSnapshot},
    market_catalog::BoardKeywordIndex,
};
use std::collections::HashMap;

pub(super) fn compute_dynamic_attributions(
    cls_index: &BoardKeywordIndex,
    cls_all: &[BoardLinkageSnapshot],
    stock_cls_memberships: &HashMap<String, Vec<(usize, bool, usize)>>,
    stock_snaps: &HashMap<String, StockSnapshot>,
    stock_board_news_co: &HashMap<(String, String), (f64, String)>,
) -> HashMap<String, DynamicAttribution> {
    let cls_snap_by_code: HashMap<&str, &BoardLinkageSnapshot> =
        cls_all.iter().map(|b| (b.board_code.as_str(), b)).collect();
    let peer_index = PeerLuIndex::build(cls_index, stock_cls_memberships, stock_snaps);
    let pure_peer_lu_count = |board_a: &str, board_b: &str, self_code: &str| -> usize {
        peer_index.pure_peer_lu_count(board_a, board_b, self_code)
    };

    let resolve_dynamic_theme = |st: &StockSnapshot| -> DynamicAttribution {
        let Some(mems) = stock_cls_memberships.get(&st.code) else {
            let ind = if st.sw_industry.is_empty() {
                "未分类"
            } else {
                st.sw_industry.as_str()
            };
            return DynamicAttribution {
                primary_theme: "独立逻辑".into(),
                primary_theme_code: None,
                co_themes: Vec::new(),
                evidence: "independent".into(),
                evidence_detail: format!("独立逻辑·无细分概念归属（申万主营：{ind}）"),
                concepts: Vec::new(),
            };
        };

        let all_cands: Vec<(usize, bool, usize, &BoardLinkageSnapshot)> = mems
            .iter()
            .filter_map(|&(b_idx, is_core, mcnt)| {
                let code = cls_index.boards[b_idx].board_code.as_str();
                cls_snap_by_code
                    .get(code)
                    .copied()
                    .map(|snap| (b_idx, is_core, mcnt, snap))
            })
            .collect();
        let fine_cands: Vec<_> = all_cands
            .iter()
            .copied()
            .filter(|(_, _, mcnt, _)| *mcnt <= 340)
            .collect();
        let pool = if !fine_cands.is_empty() {
            fine_cands
        } else {
            all_cands
        };
        let (mut scored, self_tmin) =
            score_candidate_boards(st, pool, &peer_index, stock_board_news_co);

        // Pure-peer anti-contamination check: if slot 0 is a Tier-1 peer board whose limit-up
        // peers are 100% subsets of a runner-up board that has >=2 independent pure limit-up peers,
        // promote the purer root theme.
        if scored.len() >= 2 && scored[0].tier == 1 {
            let mut promote_idx: Option<usize> = None;
            let top_code = scored[0].snap.board_code.as_str();
            for (j, cand) in scored.iter().enumerate().skip(1) {
                if cand.tier < 1 {
                    break;
                }
                let pure_top =
                    pure_peer_lu_count(top_code, cand.snap.board_code.as_str(), &st.code);
                let pure_cand =
                    pure_peer_lu_count(cand.snap.board_code.as_str(), top_code, &st.code);
                if pure_top == 0 && pure_cand >= 2 {
                    promote_idx = Some(j);
                    break;
                }
            }
            if let Some(j) = promote_idx {
                let winner = scored.remove(j);
                scored.insert(0, winner);
            }
        }

        // Detect genuine dual-line resonance (`co_themes`): secondary board must carry >=2
        // independent non-overlapping limit-up peers, broad intraday strength, competitive score,
        // and causal seal alignment when minute data exists.
        let mut co_themes = Vec::new();
        let mut co_detail: Option<String> = None;
        if let Some(best) = scored.first().filter(|x| x.tier >= 1) {
            for cand in scored.iter().skip(1) {
                if cand.tier < 1 {
                    break;
                }
                let pure_cand = pure_peer_lu_count(
                    cand.snap.board_code.as_str(),
                    best.snap.board_code.as_str(),
                    &st.code,
                );
                let pure_best = pure_peer_lu_count(
                    best.snap.board_code.as_str(),
                    cand.snap.board_code.as_str(),
                    &st.code,
                );
                let causal_ok = self_tmin.is_none()
                    || cand.time_neighbor_lu_n >= 1
                    || cand.prior_peer_lu_n >= 1;
                // Compare pure market/peer `base_score` on the same scale so a Tier-2 news
                // primary can still surface a genuine Tier-1 co-resonating mainline.
                let score_ok = cand.tier == 2 || cand.base_score >= 0.65 * best.base_score;
                let compact_hot_neighbor = pure_cand >= 1
                    && cand.time_neighbor_lu_n >= 1
                    && cand.peer_lu_density >= 0.05
                    && cand.heat_sc >= 72.0;
                if (pure_cand >= 2 || compact_hot_neighbor)
                    && pure_best >= 1
                    && cand.peer_up_ratio >= 0.50
                    && cand.peer_mean_ret >= 0.005
                    && score_ok
                    && causal_ok
                {
                    co_themes.push(cand.snap.board_name.clone());
                    co_detail = Some(format!(
                        "{}(独立同伴{}停·红盘{:.0}%)",
                        cand.snap.board_name,
                        pure_cand,
                        cand.peer_up_ratio * 100.0
                    ));
                    break;
                }
            }
        }

        let mut concepts = Vec::new();
        if let Some(best) = scored.first() {
            concepts.push(best.snap.board_name.clone());
        }
        for ct in &co_themes {
            if !concepts.contains(ct) && concepts.len() < 2 {
                concepts.push(ct.clone());
            }
        }
        for item in &scored {
            if !concepts.contains(&item.snap.board_name) && concepts.len() < 2 {
                concepts.push(item.snap.board_name.clone());
            }
        }

        if let Some(best) = scored.first().filter(|x| x.tier >= 1) {
            let anchor_txt = if best.peer_has_ow_anchor {
                format!("·{}板一字锚", best.peer_max_streak)
            } else if best.peer_max_streak >= 2 {
                format!("·{}板锚", best.peer_max_streak)
            } else {
                String::new()
            };
            let (ev, detail) = if best.tier == 2 {
                if best.peer_resonant {
                    let co_bit = co_detail
                        .as_deref()
                        .map(|c| format!(" + 共振{c}"))
                        .unwrap_or_default();
                    (
                        "news_peer".to_string(),
                        format!(
                            "快讯直证+同伴共振（除自身{}停·同窗{}停·热度{:.0}{anchor_txt}{co_bit}）",
                            best.peer_lu_n, best.time_neighbor_lu_n, best.heat_sc
                        ),
                    )
                } else {
                    (
                        "news_direct".to_string(),
                        format!("盘中/复盘快讯直接点名归属（板块热度{:.0}）", best.heat_sc),
                    )
                }
            } else if let Some(co_s) = co_detail {
                (
                    "dual_resonance".to_string(),
                    format!(
                        "双线共振：{}(除自身{}停·同窗{}停{anchor_txt}) + {co_s}",
                        best.snap.board_name, best.peer_lu_n, best.time_neighbor_lu_n
                    ),
                )
            } else if best.time_neighbor_lu_n >= 2 {
                (
                    "time_peer".to_string(),
                    format!(
                        "时间邻居{}停·除自身{}停(密度{:.0}%)·红盘{:.0}%{anchor_txt}",
                        best.time_neighbor_lu_n,
                        best.peer_lu_n,
                        best.peer_lu_density * 100.0,
                        best.peer_up_ratio * 100.0
                    ),
                )
            } else {
                (
                    "peer_resonance".to_string(),
                    format!(
                        "同伴共振：除自身外{}停(密度{:.0}%)·红盘{:.0}%·热度{:.0}{anchor_txt}",
                        best.peer_lu_n,
                        best.peer_lu_density * 100.0,
                        best.peer_up_ratio * 100.0,
                        best.heat_sc
                    ),
                )
            };
            DynamicAttribution {
                primary_theme: best.snap.board_name.clone(),
                primary_theme_code: Some(best.snap.board_code.clone()),
                co_themes,
                evidence: ev,
                evidence_detail: detail,
                concepts,
            }
        } else {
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
                evidence_detail: format!("独立逻辑·关联细分板块同伴无涨停共振（申万主营：{ind}）"),
                concepts,
            }
        }
    };

    let mut map = HashMap::new();
    for st in stock_snaps.values() {
        if st.is_st {
            continue;
        }
        let needs_attr = st.is_limit_up
            || st.touched_limit_up_broken
            || st.streak_days >= 2
            || st.prev_streak_days >= 2
            || st.is_big_loss
            || st.anomaly.status != "safe"
            || st.daily_ret.is_some_and(|r| r >= 0.05);
        if needs_attr {
            map.insert(st.code.clone(), resolve_dynamic_theme(st));
        }
    }
    map
}

pub(super) fn attach_board_row_attributions(
    boards: &mut [BoardLinkageSnapshot],
    stock_attr_map: &HashMap<String, DynamicAttribution>,
) {
    for b in boards {
        for row in &mut b.top_stocks {
            let active_row = row.is_limit_up_approx
                || row.touched_limit_up_broken
                || row.streak_days.is_some_and(|n| n >= 2)
                || row.daily_ret.is_some_and(|r| r >= 0.05);
            if active_row && let Some(attr) = stock_attr_map.get(&row.security_id) {
                row.primary_theme = Some(attr.primary_theme.clone());
                row.primary_theme_code = attr.primary_theme_code.clone();
                row.co_themes = attr.co_themes.clone();
                row.theme_evidence = Some(attr.evidence.clone());
                row.theme_evidence_detail = Some(attr.evidence_detail.clone());
            }
        }
    }
}
