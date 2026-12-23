//! Stage 5 (part 1): Multi-view board rankings, mainline families, P1-3 dark-line clues, and 4-quadrant pills.
use crate::domain::{
    daily_brief::{
        BoardLinkageSnapshot, LinkageQuadrants, MainlineFamily, MarketSentiment, QuadrantBoardPill,
        StockSnapshot, build_mainline_families, round_opt, round6,
    },
    darkline::{
        DarkLineCandidate, EmergingClueStock, EmergingDarkLineClue, detect_emerging_dark_lines,
    },
    market_catalog::BoardKeywordIndex,
    news_scoring::AuthorityTier,
};
use std::collections::HashMap;

pub(super) struct RankedViewsOutput {
    pub mainline_families: Vec<MainlineFamily>,
    pub emerging_clues: Vec<EmergingDarkLineClue>,
    pub top_hot_concepts: Vec<BoardLinkageSnapshot>,
    pub top_strong_concepts: Vec<BoardLinkageSnapshot>,
    pub top_weak_concepts: Vec<BoardLinkageSnapshot>,
    pub all_sw_industries: Vec<BoardLinkageSnapshot>,
    pub evening_buzz_concepts: Vec<BoardLinkageSnapshot>,
    pub silent_news_concepts: Vec<BoardLinkageSnapshot>,
    pub quadrants: LinkageQuadrants,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_ranked_views_and_quadrants(
    mut cls_all: Vec<BoardLinkageSnapshot>,
    mut sw_all: Vec<BoardLinkageSnapshot>,
    cls_index: &BoardKeywordIndex,
    stock_cls_memberships: &HashMap<String, Vec<(usize, bool, usize)>>,
    stock_snaps: &HashMap<String, StockSnapshot>,
    sentiment: &MarketSentiment,
    stock_news_titles_today: &HashMap<String, Vec<String>>,
    stock_news_titles_recent: &HashMap<String, Vec<String>>,
) -> RankedViewsOutput {
    // Rank CLS concepts by composite short-term Heat & Strength score (primary short-term view).
    let mut cls_by_heat = cls_all.clone();
    cls_by_heat.sort_by(|a, b| {
        let ha = a.heat.as_ref().map(|h| h.composite_score).unwrap_or(-1.0);
        let hb = b.heat.as_ref().map(|h| h.composite_score).unwrap_or(-1.0);
        let xa = a
            .heat
            .as_ref()
            .and_then(|h| h.weighted_excess_ret)
            .unwrap_or(-99.0);
        let xb = b
            .heat
            .as_ref()
            .and_then(|h| h.weighted_excess_ret)
            .unwrap_or(-99.0);
        hb.total_cmp(&ha)
            .then_with(|| xb.total_cmp(&xa))
            .then_with(|| {
                b.board_amount_billion_cny
                    .total_cmp(&a.board_amount_billion_cny)
            })
            .then_with(|| a.board_code.cmp(&b.board_code))
    });
    let top_hot_concepts: Vec<BoardLinkageSnapshot> = cls_by_heat
        .into_iter()
        .take(25)
        .enumerate()
        .map(|(i, mut c)| {
            c.rank = i + 1;
            c
        })
        .collect();
    let mainline_families = build_mainline_families(&top_hot_concepts);

    // P1-3: Detect emerging dark-line clues among strong stocks NOT explained by Top-12 hot concepts.
    let emerging_clues: Vec<EmergingDarkLineClue> = {
        let top12_codes: std::collections::HashSet<&str> = top_hot_concepts
            .iter()
            .take(12)
            .map(|b| b.board_code.as_str())
            .collect();
        let top12_names: std::collections::HashSet<String> = top_hot_concepts
            .iter()
            .take(12)
            .map(|b| b.board_name.clone())
            .collect();
        let mut top12_member_codes: std::collections::HashSet<&str> =
            std::collections::HashSet::new();
        for b in &cls_index.boards {
            if top12_codes.contains(b.board_code.as_str()) {
                for m in &b.members {
                    top12_member_codes.insert(m.code.as_str());
                }
            }
        }
        let indep_ladder_codes: std::collections::HashSet<&str> = sentiment
            .ladder_stocks
            .iter()
            .filter(|s| s.theme_evidence.as_deref() == Some("independent"))
            .map(|s| s.security_id.as_str())
            .collect();

        let mut ordered_snaps: Vec<&StockSnapshot> = stock_snaps.values().collect();
        ordered_snaps.sort_by(|a, b| a.code.cmp(&b.code));
        let mut cands = Vec::new();
        for st in ordered_snaps {
            if st.is_st {
                continue;
            }
            let is_strong = st.is_limit_up || st.daily_ret.is_some_and(|r| r >= 0.07);
            if !is_strong {
                continue;
            }
            let unexplained = !top12_member_codes.contains(st.code.as_str())
                || indep_ladder_codes.contains(st.code.as_str());
            if !unexplained {
                continue;
            }
            let mut niche_concepts = Vec::new();
            let mut assoc_descs = Vec::new();
            if let Some(mems) = stock_cls_memberships.get(&st.code) {
                for &(b_idx, _, _) in mems {
                    let bdef = &cls_index.boards[b_idx];
                    if !top12_codes.contains(bdef.board_code.as_str()) {
                        niche_concepts.push(bdef.board_name.clone());
                    }
                    if let Some(m) = bdef.members.iter().find(|x| x.code == st.code)
                        && !m.assoc_desc.trim().is_empty()
                    {
                        assoc_descs.push(m.assoc_desc.clone());
                    }
                }
            }
            let mut news_titles = stock_news_titles_today
                .get(&st.code)
                .cloned()
                .unwrap_or_default();
            if let Some(recent) = stock_news_titles_recent.get(&st.code) {
                for t in recent {
                    if news_titles.len() >= 6 {
                        break;
                    }
                    if !news_titles.contains(t) {
                        news_titles.push(t.clone());
                    }
                }
            }
            let first_seal_time = st
                .microstructure
                .as_ref()
                .and_then(|ms| ms.first_seal_time.clone());
            cands.push(DarkLineCandidate {
                stock: EmergingClueStock {
                    security_id: st.code.clone(),
                    security_name: st.name.clone(),
                    daily_ret: round_opt(st.daily_ret),
                    streak_days: st.streak_days,
                    is_limit_up: st.is_limit_up,
                    is_one_word: st.is_one_word_lu,
                    first_seal_time,
                    amount_yi: round6(st.amount_cny / 1e8),
                    turnover_pct: round_opt(st.turnover_pct),
                },
                niche_concepts,
                news_titles,
                assoc_descs,
            });
        }
        detect_emerging_dark_lines(&cands, &top12_names, 6)
    };

    // Rank CLS concepts strongest -> weakest by intraday return (kept as secondary toggle).
    cls_all.sort_by(|a, b| {
        b.board_ret
            .unwrap_or(-99.0)
            .total_cmp(&a.board_ret.unwrap_or(-99.0))
            .then_with(|| b.limit_up_count.cmp(&a.limit_up_count))
            .then_with(|| a.board_code.cmp(&b.board_code))
    });
    let top_strong_concepts: Vec<BoardLinkageSnapshot> = cls_all
        .iter()
        .take(25)
        .enumerate()
        .map(|(i, b)| {
            let mut c = b.clone();
            c.rank = i + 1;
            c
        })
        .collect();
    let top_weak_concepts: Vec<BoardLinkageSnapshot> = cls_all
        .iter()
        .rev()
        .take(12)
        .enumerate()
        .map(|(i, b)| {
            let mut c = b.clone();
            c.rank = i + 1;
            c
        })
        .collect();

    // Rank evening buzz concepts (15:00..as_of) by authority-weighted evening catalyst score
    // (T1=5.0 / T2=3.0 / T3=1.8 / T4=0.5 / Digest=0.2, with diminishing returns & hit-board dilution).
    // All evening boards stay eligible (positive baselines; clarifications keep presence & factual tags).
    let top_evening_tier = |b: &BoardLinkageSnapshot| -> AuthorityTier {
        b.latest_news
            .iter()
            .filter(|n| n.session_phase == "evening_after_close")
            .filter_map(|n| n.authority_tier)
            .max()
            .unwrap_or(AuthorityTier::Digest)
    };
    let mut evening_candidates: Vec<BoardLinkageSnapshot> = cls_all
        .iter()
        .filter(|b| b.evening_news_count > 0)
        .cloned()
        .collect();
    evening_candidates.sort_by(|a, b| {
        b.evening_catalyst_weight
            .unwrap_or(0.0)
            .total_cmp(&a.evening_catalyst_weight.unwrap_or(0.0))
            .then_with(|| top_evening_tier(b).cmp(&top_evening_tier(a)))
            .then_with(|| b.evening_b_count.cmp(&a.evening_b_count))
            .then_with(|| b.evening_news_count.cmp(&a.evening_news_count))
            .then_with(|| {
                b.board_ret
                    .unwrap_or(-99.0)
                    .total_cmp(&a.board_ret.unwrap_or(-99.0))
            })
            .then_with(|| a.board_code.cmp(&b.board_code))
    });
    let evening_buzz_concepts: Vec<BoardLinkageSnapshot> = evening_candidates
        .into_iter()
        .take(15)
        .enumerate()
        .map(|(i, mut b)| {
            b.rank = i + 1;
            b
        })
        .collect();

    // Rank all 31 Shenwan official industries strongest -> weakest
    sw_all.sort_by(|a, b| {
        b.board_ret
            .unwrap_or(-99.0)
            .total_cmp(&a.board_ret.unwrap_or(-99.0))
            .then_with(|| a.board_code.cmp(&b.board_code))
    });
    let all_sw_industries: Vec<BoardLinkageSnapshot> = sw_all
        .into_iter()
        .enumerate()
        .map(|(i, mut b)| {
            b.rank = i + 1;
            b
        })
        .collect();

    // Build 4-quadrant linkage summary pills from CLS concepts
    let to_pill = |b: &BoardLinkageSnapshot| -> QuadrantBoardPill {
        let top_stock_summary = b
            .top_stocks
            .iter()
            .take(3)
            .map(|s| {
                let r = s
                    .daily_ret
                    .map(|v| format!("{:+.1}%", v * 100.0))
                    .unwrap_or_else(|| "-".into());
                format!("{}{}", s.security_name, r)
            })
            .collect::<Vec<_>>()
            .join(" / ");
        let headline_excerpt = b
            .latest_news
            .first()
            .map(|n| n.title.clone())
            .unwrap_or_else(|| "当日无直接匹配新闻".into());
        QuadrantBoardPill {
            track: b.track,
            board_code: b.board_code.clone(),
            board_name: b.board_name.clone(),
            board_ret: b.board_ret,
            excess_ret: b.excess_ret,
            pre_ret_3d: b.pre_ret_3d,
            limit_up_count: b.limit_up_count,
            daytime_news_count: b.daytime_news_count,
            evening_news_count: b.evening_news_count,
            evening_b_count: b.evening_b_count,
            evening_catalyst_weight: b.evening_catalyst_weight,
            top_authority_tier: b.top_authority_tier,
            policy_backing_label: b.policy_backing_label.clone(),
            front_run_risk: b.front_run_risk,
            top_stock_summary,
            headline_excerpt,
        }
    };

    let resonance_leaders: Vec<QuadrantBoardPill> = cls_all
        .iter()
        .filter(|b| b.board_ret.is_some_and(|r| r >= 0.015) && b.daytime_news_count > 0)
        .take(8)
        .map(to_pill)
        .collect();
    let pure_capital_movers: Vec<QuadrantBoardPill> = cls_all
        .iter()
        .filter(|b| b.board_ret.is_some_and(|r| r >= 0.015) && b.daytime_news_count == 0)
        .take(8)
        .map(to_pill)
        .collect();
    let mut silent_cands: Vec<&BoardLinkageSnapshot> = cls_all
        .iter()
        .filter(|b| b.daytime_b_count > 0 && b.excess_ret.is_some_and(|e| e <= 0.003))
        .collect();
    silent_cands.sort_by(|a, b| {
        b.daytime_b_count.cmp(&a.daytime_b_count).then_with(|| {
            a.excess_ret
                .unwrap_or(0.0)
                .total_cmp(&b.excess_ret.unwrap_or(0.0))
        })
    });
    let silent_news_concepts: Vec<BoardLinkageSnapshot> = silent_cands
        .iter()
        .take(10)
        .enumerate()
        .map(|(i, b)| {
            let mut c = (*b).clone();
            c.rank = i + 1;
            c
        })
        .collect();
    let news_silent_or_fade: Vec<QuadrantBoardPill> =
        silent_cands.into_iter().take(8).map(to_pill).collect();
    let evening_watch: Vec<QuadrantBoardPill> =
        evening_buzz_concepts.iter().take(8).map(to_pill).collect();

    let quadrants = LinkageQuadrants {
        resonance_leaders,
        pure_capital_movers,
        news_silent_or_fade,
        evening_watch,
    };

    RankedViewsOutput {
        mainline_families,
        emerging_clues,
        top_hot_concepts,
        top_strong_concepts,
        top_weak_concepts,
        all_sw_industries,
        evening_buzz_concepts,
        silent_news_concepts,
        quadrants,
    }
}
