//! Stage 2 & 3: Shenwan/CLS keyword indices, PIT news scanning, and cross-day policy backing.
use crate::domain::{
    anomaly::classify_news_catalyst_quality,
    daily_brief::{
        BoardNewsItem, min_char_distance, round_opt, round6, trading_days_since_publication,
    },
    market_catalog::{
        BoardKeywordIndex, ConceptBoardDef, ConceptMemberInfo, EnrichedNewsArticle, EntityIndex,
        SectorTrack, SecurityMeta, official_sw_industry_specs,
    },
    news_enrichment::{MatchMethod, NewsEnrichmentRecord, is_recap_or_digest_title},
    news_scoring::{
        AuthorityTier, classify_news_signal, diminishing_weighted_sum, effective_board_news_weight,
        normalize_news_level, policy_backing_decayed_weight,
    },
};
use chrono::{DateTime, NaiveDate, Utc};
use std::collections::{BTreeSet, HashMap};

pub(super) struct NewsLinkageStage {
    pub cls_index: BoardKeywordIndex,
    pub sw_index: BoardKeywordIndex,
    pub stock_cls_memberships: HashMap<String, Vec<(usize, bool, usize)>>,
    pub cls_news_map: HashMap<usize, Vec<BoardNewsItem>>,
    pub sw_news_map: HashMap<usize, Vec<BoardNewsItem>>,
    pub stock_relevance_map: HashMap<(String, String), (f64, String)>,
    pub stock_board_news_co: HashMap<(String, String), (f64, String)>,
    pub stock_news_titles_today: HashMap<String, Vec<String>>,
    pub stock_news_titles_recent: HashMap<String, Vec<String>>,
    pub mentioned_stocks_today: BTreeSet<String>,
    pub daytime_news_total: usize,
    pub evening_news_total: usize,
    pub total_news_scanned: usize,
    pub policy_backing_by_board: HashMap<String, (f64, String, AuthorityTier)>,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build_indices_and_scan_news(
    market_session_date: NaiveDate,
    t0_pos: usize,
    as_of: DateTime<Utc>,
    market_close_cutoff: DateTime<Utc>,
    prev_close_start: DateTime<Utc>,
    darkline_news_start: DateTime<Utc>,
    open_days: &[NaiveDate],
    securities: Vec<SecurityMeta>,
    cls_boards: Vec<ConceptBoardDef>,
    articles: &[EnrichedNewsArticle],
    enrichments: &HashMap<String, NewsEnrichmentRecord>,
) -> NewsLinkageStage {
    // 2. Build Shenwan 31 official industry board definitions & keyword indices.
    let mut sw_boards = Vec::new();
    let mut sw_kw_map: HashMap<String, Vec<String>> = HashMap::new();
    for (idx_code, ind_name, kws) in official_sw_industry_specs() {
        let members: Vec<ConceptMemberInfo> = securities
            .iter()
            .filter(|m| m.industry == ind_name)
            .map(|m| ConceptMemberInfo {
                code: m.code.clone(),
                name: m.name.clone(),
                is_core: false,
                weight: 1,
                assoc_desc: format!("申万一级行业: {ind_name}"),
            })
            .collect();
        if !members.is_empty() {
            sw_kw_map.insert(
                idx_code.to_string(),
                kws.iter().map(|s| (*s).to_string()).collect(),
            );
            sw_boards.push(ConceptBoardDef {
                board_code: idx_code.into(),
                board_name: ind_name.into(),
                track: SectorTrack::SwIndustry,
                members,
                official_index_code: Some(idx_code.into()),
            });
        }
    }

    let cls_index = BoardKeywordIndex::build(cls_boards, None);
    // Map each stock -> its CLS concept memberships `(b_idx, is_core, member_count)` for O(1) lookup
    // during Tier-1 news co-occurrence scanning and Tier-2 peer-resonance dynamic theme attribution.
    let mut stock_cls_memberships: HashMap<String, Vec<(usize, bool, usize)>> = HashMap::new();
    for (b_idx, b) in cls_index.boards.iter().enumerate() {
        let mcnt = b.members.len();
        for m in &b.members {
            stock_cls_memberships
                .entry(m.code.clone())
                .or_default()
                .push((b_idx, m.is_core, mcnt));
        }
    }
    let cls_code_to_idx: HashMap<String, usize> = cls_index
        .boards
        .iter()
        .enumerate()
        .map(|(i, b)| (b.board_code.clone(), i))
        .collect();
    let sw_index = BoardKeywordIndex::build(sw_boards, Some(&sw_kw_map));
    let entity_index = EntityIndex::build(securities);

    // 3. Scan strictly PIT news (`prev_close_start <= published_at <= as_of`), split daytime vs evening!
    let mut cls_news_map: HashMap<usize, Vec<BoardNewsItem>> = HashMap::new();
    let mut sw_news_map: HashMap<usize, Vec<BoardNewsItem>> = HashMap::new();
    // (board_code, security_id) -> (best_relevance_score, matched_news_title)
    let mut stock_relevance_map: HashMap<(String, String), (f64, String)> = HashMap::new();
    // Tier-1 Dynamic Attribution: (security_id, board_code) -> (co_occurrence_score, best_title)
    let mut stock_board_news_co: HashMap<(String, String), (f64, String)> = HashMap::new();
    let mut stock_news_titles_today: HashMap<String, Vec<String>> = HashMap::new();
    let mut stock_news_titles_recent: HashMap<String, Vec<String>> = HashMap::new();
    let mut mentioned_stocks_today: BTreeSet<String> = BTreeSet::new();
    let mut daytime_news_total = 0usize;
    let mut evening_news_total = 0usize;
    let mut total_news_scanned = 0usize;

    for art in articles {
        if art.published_at < darkline_news_start || art.published_at > as_of {
            continue;
        }
        if art.published_at < prev_close_start {
            // Prior 2-session dark-line co-mention memory only; never alters today's news counts or heat.
            let title_trim: String = art.title.trim().chars().take(160).collect();
            if is_recap_or_digest_title(&title_trim) {
                continue;
            }
            let content_trim: String = art.content.trim().chars().take(320).collect();
            let level_norm = normalize_news_level(&art.level);
            let cat_quality =
                classify_news_catalyst_quality(&title_trim, &content_trim, level_norm);
            if cat_quality == "risk" {
                continue;
            }
            let combined_sec = format!(
                "{}\n{}",
                art.title,
                art.content.chars().take(600).collect::<String>()
            );
            for (si, _) in entity_index.match_text(&combined_sec, market_session_date) {
                let code = &entity_index.meta(si).code;
                let list = stock_news_titles_recent.entry(code.clone()).or_default();
                if list.len() < 4 && !list.contains(&title_trim) {
                    list.push(title_trim.clone());
                }
            }
            continue;
        }
        total_news_scanned += 1;
        let is_evening = art.published_at >= market_close_cutoff;
        if is_evening {
            evening_news_total += 1;
        } else {
            daytime_news_total += 1;
        }
        let phase = if is_evening {
            "evening_after_close"
        } else {
            "daytime_catalyst"
        };
        let level_norm = normalize_news_level(&art.level);
        let is_b = matches!(level_norm, "A" | "B");
        let scan_text = if is_b {
            format!(
                "{}\n{}",
                art.title,
                art.content.chars().take(280).collect::<String>()
            )
        } else {
            art.title.clone()
        };
        let pub_sh = art
            .published_at
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .format("%Y-%m-%d %H:%M:%S")
            .to_string();
        let combined_sec = format!(
            "{}\n{}",
            art.title,
            art.content.chars().take(600).collect::<String>()
        );
        let sec_hits_pairs: Vec<(String, String)> = entity_index
            .match_text(&combined_sec, market_session_date)
            .into_iter()
            .map(|(si, _)| {
                let m = entity_index.meta(si);
                mentioned_stocks_today.insert(m.code.clone());
                (m.code.clone(), m.name.clone())
            })
            .collect();
        let sec_hits: Vec<String> = sec_hits_pairs
            .iter()
            .take(6)
            .map(|(code, name)| format!("{name}({code})"))
            .collect();

        let title_trim: String = art.title.trim().chars().take(160).collect();
        let content_trim: String = art.content.trim().chars().take(320).collect();
        let cat_quality = classify_news_catalyst_quality(&title_trim, &content_trim, level_norm);
        let signal = enrichments
            .get(&art.public_id)
            .and_then(|e| e.signal.clone())
            .unwrap_or_else(|| {
                classify_news_signal(&title_trim, &content_trim, level_norm, &art.source)
            });

        // Single/dual-stock notices that explicitly cite the market's speculation label
        // (e.g. `针对市场关注公司为“DeepSeek概念股”的情况`) keep their original `cat_quality`
        // for catalyst scoring, while preserving the theme mention snippet strictly for dark-line clustering.
        if !sec_hits_pairs.is_empty()
            && sec_hits_pairs.len() <= 2
            && !is_recap_or_digest_title(&title_trim)
            && (content_trim.contains("概念股")
                || (cat_quality == "risk" && title_trim.contains("概念")))
        {
            let clue_text = format!("{title_trim} {content_trim}");
            for (code, _) in &sec_hits_pairs {
                let list = stock_news_titles_today.entry(code.clone()).or_default();
                if list.len() < 4 && !list.contains(&clue_text) {
                    list.push(clue_text.clone());
                }
            }
        }

        // Record Tier-1 direct news co-occurrence (`stock + member_board` in title or <=24 chars apart).
        // Excludes risk/denial notices so denial announcements don't forge positive theme links.
        if !sec_hits_pairs.is_empty() && cat_quality != "risk" {
            if !is_recap_or_digest_title(&title_trim) {
                for (code, _) in &sec_hits_pairs {
                    let list = stock_news_titles_today.entry(code.clone()).or_default();
                    if list.len() < 4 && !list.contains(&title_trim) {
                        list.push(title_trim.clone());
                    }
                }
            }
            let cls_hits_full = cls_index.match_text(&combined_sec);
            if !cls_hits_full.is_empty() {
                for (code, name) in &sec_hits_pairs {
                    let Some(mems) = stock_cls_memberships.get(code) else {
                        continue;
                    };
                    for (b_idx, kw) in &cls_hits_full {
                        if !mems.iter().any(|(idx, _, _)| idx == b_idx) {
                            continue;
                        }
                        let b_def = &cls_index.boards[*b_idx];
                        let in_title = title_trim.contains(name.as_str())
                            && (title_trim.contains(kw.as_str())
                                || title_trim.contains(b_def.board_name.as_str()));
                        let delta = if in_title {
                            3.0
                        } else {
                            let d_kw = min_char_distance(&combined_sec, name, kw);
                            let d_bn = min_char_distance(&combined_sec, name, &b_def.board_name);
                            let min_d = match (d_kw, d_bn) {
                                (Some(a), Some(b)) => Some(a.min(b)),
                                (Some(a), None) => Some(a),
                                (None, Some(b)) => Some(b),
                                (None, None) => None,
                            };
                            if min_d.is_some_and(|d| d <= 24) {
                                1.8
                            } else {
                                0.0
                            }
                        };
                        if delta > 0.0 {
                            let key = (code.clone(), b_def.board_code.clone());
                            let entry = stock_board_news_co
                                .entry(key)
                                .or_insert_with(|| (0.0, title_trim.clone()));
                            entry.0 += delta;
                            if in_title {
                                entry.1 = title_trim.clone();
                            }
                        }
                    }
                }
            }
        }

        let cls_hits = cls_index.match_text(&scan_text);
        let mut exact_cls_boards = BTreeSet::new();
        let mut pending_cls_items: Vec<(usize, String, &'static str, Option<f64>, f64)> =
            Vec::new();
        if !cls_hits.is_empty() && cls_hits.len() <= 6 {
            for (b_idx, kw) in cls_hits {
                if exact_cls_boards.insert(b_idx) {
                    pending_cls_items.push((b_idx, kw, "exact_rule", None, 1.0));
                }
            }
        }
        // Merge pre-computed async CDC RAG semantic enrichments (0ms sync RAG overhead!).
        if let Some(enr) = enrichments.get(&art.public_id) {
            for tl in &enr.theme_links {
                if tl.match_method != MatchMethod::RagHybridRerank {
                    continue;
                }
                if let Some(&b_idx) = cls_code_to_idx.get(&tl.board_code)
                    && exact_cls_boards.insert(b_idx)
                {
                    let conf = 0.6 + 0.4 * tl.relevance_score.unwrap_or(0.5).clamp(0.0, 1.0);
                    pending_cls_items.push((
                        b_idx,
                        tl.matched_evidence.clone(),
                        "rag_hybrid_rerank",
                        round_opt(tl.relevance_score),
                        conf,
                    ));
                }
            }
            for sl in &enr.stock_links {
                if let Some(score) = sl.relevance_score.filter(|s| s.is_finite()) {
                    let key = (sl.board_code.clone(), sl.security_id.clone());
                    let replace = stock_relevance_map
                        .get(&key)
                        .is_none_or(|(prev, _)| score > *prev);
                    if replace {
                        stock_relevance_map.insert(key, (round6(score), title_trim.clone()));
                    }
                }
            }
        }
        let cls_hit_count = pending_cls_items.len().max(1);
        for (b_idx, kw, method, match_score, match_conf) in pending_cls_items {
            let eff_w = effective_board_news_weight(signal.base_weight, match_conf, cls_hit_count);
            cls_news_map.entry(b_idx).or_default().push(BoardNewsItem {
                public_id: art.public_id.clone(),
                published_at: art.published_at,
                published_at_shanghai: pub_sh.clone(),
                session_phase: phase.into(),
                level: level_norm.into(),
                primary_topic: art.primary_topic.clone(),
                matched_keyword: kw,
                title: title_trim.clone(),
                content_excerpt: content_trim.clone(),
                mentioned_stocks: sec_hits.clone(),
                match_method: Some(method.into()),
                match_score,
                catalyst_quality: Some(cat_quality.into()),
                authority_tier: Some(signal.authority_tier),
                horizon: Some(signal.horizon),
                novelty: Some(signal.novelty),
                notice_flag: Some(signal.notice_flag),
                effective_weight: Some(eff_w),
                signal_reason: signal.reason.clone(),
            });
        }
        let sw_hits = sw_index.match_text(&scan_text);
        if !sw_hits.is_empty() && sw_hits.len() <= 5 {
            let sw_hit_count = sw_hits.len().max(1);
            let eff_w = effective_board_news_weight(signal.base_weight, 1.0, sw_hit_count);
            for (b_idx, kw) in sw_hits {
                sw_news_map.entry(b_idx).or_default().push(BoardNewsItem {
                    public_id: art.public_id.clone(),
                    published_at: art.published_at,
                    published_at_shanghai: pub_sh.clone(),
                    session_phase: phase.into(),
                    level: level_norm.into(),
                    primary_topic: art.primary_topic.clone(),
                    matched_keyword: kw,
                    title: title_trim.clone(),
                    content_excerpt: content_trim.clone(),
                    mentioned_stocks: sec_hits.clone(),
                    match_method: Some("exact_rule".into()),
                    match_score: None,
                    catalyst_quality: Some(cat_quality.into()),
                    authority_tier: Some(signal.authority_tier),
                    horizon: Some(signal.horizon),
                    novelty: Some(signal.novelty),
                    notice_flag: Some(signal.notice_flag),
                    effective_weight: Some(eff_w),
                    signal_reason: signal.reason.clone(),
                });
            }
        }
    }

    // 3b. Cross-day structural policy backing from historical `news_enrichment` records strictly
    //     `< prev_close_start` (up to `POLICY_BACKING_LOOKBACK_DAYS` trading sessions back,
    //     half-life = 5 trading days) so T1/T2 long-term plans do not vanish overnight.
    let policy_backing_by_board: HashMap<String, (f64, String, AuthorityTier)> = {
        let mut weights_by_board: HashMap<String, Vec<f64>> = HashMap::new();
        // Best backing badge per board: prioritize higher tier, then fresher trading-day distance.
        let mut best_badge_by_board: HashMap<String, (AuthorityTier, usize)> = HashMap::new();
        for rec in enrichments.values() {
            if rec.published_at >= prev_close_start || rec.theme_links.is_empty() {
                continue;
            }
            let Some(days_ago) =
                trading_days_since_publication(rec.published_at, open_days, t0_pos)
            else {
                continue;
            };
            let sig = rec
                .signal
                .clone()
                .unwrap_or_else(|| classify_news_signal(&rec.title, "", &rec.level, &rec.source));
            if !sig.authority_tier.is_policy_backing_eligible() || !sig.horizon.is_structural() {
                continue;
            }
            let hit_boards = rec.theme_links.len().max(1);
            for tl in &rec.theme_links {
                let conf = match tl.match_method {
                    MatchMethod::ExactRule => 1.0,
                    MatchMethod::RagHybridRerank => {
                        0.6 + 0.4 * tl.relevance_score.unwrap_or(0.5).clamp(0.0, 1.0)
                    }
                };
                let ew = effective_board_news_weight(sig.base_weight, conf, hit_boards);
                let decayed = policy_backing_decayed_weight(ew, days_ago);
                if decayed > 0.0 {
                    weights_by_board
                        .entry(tl.board_code.clone())
                        .or_default()
                        .push(decayed);
                    let replace = best_badge_by_board.get(&tl.board_code).is_none_or(
                        |&(prev_tier, prev_days)| {
                            sig.authority_tier > prev_tier
                                || (sig.authority_tier == prev_tier && days_ago < prev_days)
                        },
                    );
                    if replace {
                        best_badge_by_board
                            .insert(tl.board_code.clone(), (sig.authority_tier, days_ago));
                    }
                }
            }
        }
        let mut out = HashMap::with_capacity(weights_by_board.len());
        for (bc, ws) in weights_by_board {
            let score = diminishing_weighted_sum(&ws);
            if score > 0.0
                && let Some(&(tier, days_ago)) = best_badge_by_board.get(&bc)
            {
                let label = format!("{}·D+{days_ago}", tier.short_label());
                out.insert(bc, (score, label, tier));
            }
        }
        out
    };

    NewsLinkageStage {
        cls_index,
        sw_index,
        stock_cls_memberships,
        cls_news_map,
        sw_news_map,
        stock_relevance_map,
        stock_board_news_co,
        stock_news_titles_today,
        stock_news_titles_recent,
        mentioned_stocks_today,
        daytime_news_total,
        evening_news_total,
        total_news_scanned,
        policy_backing_by_board,
    }
}
