//! Stage 4a (part 1): 5-dimension dynamic stock-to-theme peer index and candidate board scoring.
use crate::domain::{
    daily_brief::{BoardLinkageSnapshot, StockSnapshot},
    market_catalog::BoardKeywordIndex,
};
use std::collections::{HashMap, HashSet};

#[derive(Clone)]
pub(super) struct DynamicAttribution {
    pub primary_theme: String,
    pub primary_theme_code: Option<String>,
    pub co_themes: Vec<String>,
    pub evidence: String,
    pub evidence_detail: String,
    pub concepts: Vec<String>,
}

pub(super) struct PeerLuEntry<'a> {
    pub code: &'a str,
    pub seal_tmin: Option<u16>,
    pub streak: usize,
    pub is_one_word: bool,
}

pub(super) struct ScoredBoard<'a> {
    pub snap: &'a BoardLinkageSnapshot,
    pub tier: u8,
    pub peer_resonant: bool,
    pub peer_lu_n: usize,
    pub time_neighbor_lu_n: usize,
    pub prior_peer_lu_n: usize,
    pub peer_max_streak: usize,
    pub peer_has_ow_anchor: bool,
    pub peer_lu_density: f64,
    pub peer_up_ratio: f64,
    pub peer_mean_ret: f64,
    pub heat_sc: f64,
    pub base_score: f64,
    pub score: f64,
    pub is_core: bool,
    pub mcnt: usize,
}

pub(super) fn parse_trading_minute(hhmm: &str) -> Option<u16> {
    let (hh, mm) = hhmm.split_once(':')?;
    let h: u16 = hh.parse().ok()?;
    let m: u16 = mm.parse().ok()?;
    let abs = h.checked_mul(60)?.checked_add(m)?;
    if (570..=690).contains(&abs) {
        Some(abs - 570)
    } else if (780..=900).contains(&abs) {
        Some(120 + (abs - 780))
    } else {
        None
    }
}

pub(super) struct PeerLuIndex<'a> {
    pub cls_peer_lus_by_code: HashMap<&'a str, Vec<PeerLuEntry<'a>>>,
    pub stock_cls_code_set: HashMap<&'a str, HashSet<&'a str>>,
}

impl<'a> PeerLuIndex<'a> {
    pub(super) fn build(
        cls_index: &'a BoardKeywordIndex,
        stock_cls_memberships: &'a HashMap<String, Vec<(usize, bool, usize)>>,
        stock_snaps: &'a HashMap<String, StockSnapshot>,
    ) -> Self {
        let mut cls_peer_lus_by_code: HashMap<&'a str, Vec<PeerLuEntry<'a>>> =
            HashMap::with_capacity(cls_index.boards.len());
        let mut stock_cls_code_set: HashMap<&'a str, HashSet<&'a str>> =
            HashMap::with_capacity(stock_cls_memberships.len());
        for (code, mems) in stock_cls_memberships {
            let set: HashSet<&'a str> = mems
                .iter()
                .map(|&(b_idx, _, _)| cls_index.boards[b_idx].board_code.as_str())
                .collect();
            stock_cls_code_set.insert(code.as_str(), set);
        }
        for b in &cls_index.boards {
            let mut entries = Vec::new();
            for m in &b.members {
                if let Some(st) = stock_snaps.get(&m.code)
                    && !st.is_st
                    && st.is_limit_up
                {
                    let tmin = st
                        .microstructure
                        .as_ref()
                        .and_then(|ms| ms.first_seal_time.as_deref())
                        .and_then(parse_trading_minute);
                    entries.push(PeerLuEntry {
                        code: st.code.as_str(),
                        seal_tmin: tmin,
                        streak: st.streak_days,
                        is_one_word: st.is_one_word_lu,
                    });
                }
            }
            cls_peer_lus_by_code.insert(b.board_code.as_str(), entries);
        }
        Self {
            cls_peer_lus_by_code,
            stock_cls_code_set,
        }
    }

    pub(super) fn pure_peer_lu_count(
        &self,
        board_a: &str,
        board_b: &str,
        self_code: &str,
    ) -> usize {
        let Some(entries) = self.cls_peer_lus_by_code.get(board_a) else {
            return 0;
        };
        entries
            .iter()
            .filter(|e| {
                e.code != self_code
                    && self
                        .stock_cls_code_set
                        .get(e.code)
                        .is_none_or(|s| !s.contains(board_b))
            })
            .count()
    }
}

pub(super) fn score_candidate_boards<'a>(
    st: &StockSnapshot,
    pool: Vec<(usize, bool, usize, &'a BoardLinkageSnapshot)>,
    peer_index: &PeerLuIndex<'a>,
    stock_board_news_co: &'a HashMap<(String, String), (f64, String)>,
) -> (Vec<ScoredBoard<'a>>, Option<u16>) {
    let cls_peer_lus_by_code = &peer_index.cls_peer_lus_by_code;
    let self_s5 = usize::from(st.daily_ret.is_some_and(|r| r >= 0.05));
    let self_up = usize::from(st.daily_ret.is_some_and(|r| r > 0.0001));
    let self_ret = st.daily_ret.unwrap_or(0.0);
    let self_tmin = if st.is_limit_up {
        st.microstructure
            .as_ref()
            .and_then(|ms| ms.first_seal_time.as_deref())
            .and_then(parse_trading_minute)
    } else {
        None
    };

    let mut scored: Vec<ScoredBoard<'_>> = Vec::with_capacity(pool.len());
    for (_, is_core, mcnt, snap) in pool {
        let n_peers = snap.traded_members.saturating_sub(1);
        if n_peers == 0 {
            continue;
        }
        let mut peer_lu_n = 0usize;
        let mut time_neighbor_lu_n = 0usize;
        let mut prior_peer_lu_n = 0usize;
        let mut peer_max_streak = 0usize;
        let mut peer_has_ow_anchor = false;
        let mut known_peer_times = 0usize;
        let mut late_peer_times = 0usize;

        if let Some(entries) = cls_peer_lus_by_code.get(snap.board_code.as_str()) {
            for p in entries {
                if p.code == st.code {
                    continue;
                }
                peer_lu_n += 1;
                if p.streak > peer_max_streak {
                    peer_max_streak = p.streak;
                }
                if p.is_one_word && p.streak >= 2 {
                    peer_has_ow_anchor = true;
                }
                if let (Some(sm), Some(pm)) = (self_tmin, p.seal_tmin) {
                    known_peer_times += 1;
                    if pm + 25 >= sm && pm <= sm + 10 {
                        time_neighbor_lu_n += 1;
                    }
                    if pm <= sm {
                        prior_peer_lu_n += 1;
                    }
                    if pm > sm + 30 {
                        late_peer_times += 1;
                    }
                }
            }
        }

        // Causal guard: if this stock sealed early and EVERY peer limit-up with known seal
        // time happened >30 trading minutes later, those afternoon raids did not drive it.
        let late_only_peers = self_tmin.is_some()
            && peer_lu_n > 0
            && known_peer_times > 0
            && late_peer_times == known_peer_times;
        let effective_peer_lu = if late_only_peers { 0 } else { peer_lu_n };

        let peer_strong_n = snap.strong_5pct_count.saturating_sub(self_s5);
        let peer_up_n = snap.up_count.saturating_sub(self_up);
        let peer_up_ratio = (peer_up_n as f64) / (n_peers as f64);
        let peer_mean_ret = (snap.board_ret.unwrap_or(0.0) * (snap.traded_members as f64)
            - self_ret)
            / (n_peers as f64);
        let peer_lu_density = ((effective_peer_lu as f64) / (n_peers as f64)).clamp(0.0, 1.0);
        let heat_sc = snap
            .heat
            .as_ref()
            .map(|h| h.composite_score)
            .unwrap_or(50.0);
        let peer_resonant = effective_peer_lu >= 1
            || (peer_strong_n >= 2 && peer_up_ratio >= 0.45 && peer_mean_ret >= 0.003);

        let news_sc = stock_board_news_co
            .get(&(st.code.clone(), snap.board_code.clone()))
            .map(|(sc, _)| *sc)
            .unwrap_or(0.0);
        // Only grant Tier-2 news override when the named board is actually net-positive
        // (or has time-aligned peer limit-ups), preventing falling boards with generic
        // news mentions from overriding a rising time-neighbor mainline.
        let is_tier1 = news_sc >= 1.5
            && (peer_mean_ret >= 0.0
                || (peer_resonant && (time_neighbor_lu_n >= 1 || self_tmin.is_none())));

        let specificity = 1.0 / ((snap.traded_members.max(5) as f64).ln());
        let ret3_bonus = snap.pre_ret_3d.unwrap_or(0.0).clamp(-0.05, 0.12) * 50.0;
        let density_bonus = 45.0 * peer_lu_density.min(0.40);
        let time_bonus = 18.0 * ((time_neighbor_lu_n.min(6) as f64).ln_1p())
            + 8.0 * ((prior_peer_lu_n.min(6) as f64).ln_1p());
        let anchor_bonus = if peer_has_ow_anchor {
            12.0
        } else if peer_max_streak >= 3 {
            9.0
        } else if peer_max_streak == 2 {
            5.0
        } else {
            0.0
        };
        let base_score = 0.35 * heat_sc
            + 20.0 * ((effective_peer_lu.min(10) as f64).ln_1p())
            + 18.0 * peer_up_ratio
            + density_bonus
            + time_bonus
            + anchor_bonus
            + 14.0 * specificity
            + ret3_bonus
            + (news_sc * 6.0).min(18.0)
            + if is_core { 4.0 } else { 0.0 };

        let (tier, score) = if is_tier1 {
            (
                2u8,
                200.0
                    + news_sc * 20.0
                    + 0.45 * heat_sc
                    + 12.0 * ((effective_peer_lu.min(10) as f64).ln_1p())
                    + 0.5 * time_bonus
                    + 0.5 * density_bonus,
            )
        } else if peer_resonant {
            (1u8, base_score)
        } else {
            (0u8, base_score)
        };

        scored.push(ScoredBoard {
            snap,
            tier,
            peer_resonant,
            peer_lu_n: effective_peer_lu,
            time_neighbor_lu_n,
            prior_peer_lu_n,
            peer_max_streak,
            peer_has_ow_anchor,
            peer_lu_density,
            peer_up_ratio,
            peer_mean_ret,
            heat_sc,
            base_score,
            score,
            is_core,
            mcnt,
        });
    }

    scored.sort_by(|a, b| {
        b.tier
            .cmp(&a.tier)
            .then_with(|| b.score.total_cmp(&a.score))
            .then_with(|| b.time_neighbor_lu_n.cmp(&a.time_neighbor_lu_n))
            .then_with(|| b.peer_lu_n.cmp(&a.peer_lu_n))
            .then_with(|| b.is_core.cmp(&a.is_core))
            .then_with(|| a.mcnt.cmp(&b.mcnt))
            .then_with(|| a.snap.board_code.cmp(&b.snap.board_code))
    });

    (scored, self_tmin)
}
