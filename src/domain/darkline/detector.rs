//! Deterministic PIT clustering of unexplained strong stocks into emerging dark-line clues.
use super::{
    DarkLineCandidate, EmergingClueStock, EmergingDarkLineClue,
    extract::extract_domain_terms,
    lexicon::{GENERIC_BROAD_CONCEPTS, is_stopword, overlaps_hot_boards},
    round6,
};
use std::collections::{BTreeMap, HashMap, HashSet};

/// Detect emerging dark-line theme clues from strong stocks NOT explained by Top-12 hot concepts.
pub fn detect_emerging_dark_lines(
    candidates: &[DarkLineCandidate],
    top_hot_board_names: &HashSet<String>,
    max_clues: usize,
) -> Vec<EmergingDarkLineClue> {
    if candidates.len() < 2 || max_clues == 0 {
        return Vec::new();
    }

    // Key: (clue_phrase, source_rank, clue_source) -> list of (candidate_idx, sample_evidence)
    struct Bucket {
        phrase: String,
        source_rank: u8, // 0=news_co_mention, 1=niche_concept, 2=assoc_desc
        source: &'static str,
        member_indices: Vec<usize>,
        evidence: String,
    }

    let canonical_key = |phrase: &str| -> String {
        let mut s = phrase.trim();
        for suf in ["概念股", "概念", "板块", "题材"] {
            if let Some(base) = s.strip_suffix(suf)
                && base.chars().count() >= 2
            {
                s = base.trim();
                break;
            }
        }
        s.to_ascii_lowercase()
    };

    let mut buckets: BTreeMap<(String, u8), Bucket> = BTreeMap::new();
    let mut add_hit = |phrase: String,
                       source_rank: u8,
                       source: &'static str,
                       cand_idx: usize,
                       evidence: String| {
        if phrase.trim().is_empty()
            || is_stopword(&phrase)
            || GENERIC_BROAD_CONCEPTS.contains(&phrase.as_str())
            || overlaps_hot_boards(&phrase, top_hot_board_names)
        {
            return;
        }
        let key = canonical_key(&phrase);
        let entry = buckets.entry((key, source_rank)).or_insert_with(|| Bucket {
            phrase: phrase.clone(),
            source_rank,
            source,
            member_indices: Vec::new(),
            evidence: evidence.clone(),
        });
        // Prefer mixed/uppercase display casing (e.g. "DeepSeek" over "deepseek").
        if phrase.chars().filter(|c| c.is_ascii_uppercase()).count()
            > entry
                .phrase
                .chars()
                .filter(|c| c.is_ascii_uppercase())
                .count()
        {
            entry.phrase = phrase;
        }
        if !entry.member_indices.contains(&cand_idx) {
            entry.member_indices.push(cand_idx);
        }
        if entry.evidence.is_empty() && !evidence.is_empty() {
            entry.evidence = evidence;
        }
    };

    for (idx, c) in candidates.iter().enumerate() {
        // 1. News co-mentioned terms (highest precision for brand-new themes)
        let mut seen_news_terms = HashSet::new();
        for title in &c.news_titles {
            for term in extract_domain_terms(title) {
                if seen_news_terms.insert(term.clone()) {
                    add_hit(term, 0, "news_co_mention", idx, title.clone());
                }
            }
        }
        // 2. Non-Top-12 fine-grained CLS niche concepts
        let mut seen_niche = HashSet::new();
        for nc in &c.niche_concepts {
            if seen_niche.insert(nc.clone()) {
                add_hit(
                    nc.clone(),
                    1,
                    "niche_concept",
                    idx,
                    format!("同属未上主线前12的细分概念「{nc}」"),
                );
            }
        }
        // 3. Concrete domain terms extracted from `assoc_desc`
        let mut seen_desc = HashSet::new();
        for desc in &c.assoc_descs {
            for term in extract_domain_terms(desc) {
                if seen_desc.insert(term.clone()) {
                    let snippet: String = desc.chars().take(64).collect();
                    add_hit(term, 2, "assoc_desc", idx, snippet);
                }
            }
        }
    }

    // Merge identical phrases across sources (keep highest-priority source while taking stock union)
    let mut merged_by_phrase: HashMap<String, Bucket> = HashMap::new();
    for ((key, _), b) in buckets {
        match merged_by_phrase.get_mut(&key) {
            Some(existing) => {
                if b.source_rank < existing.source_rank {
                    existing.source_rank = b.source_rank;
                    existing.source = b.source;
                    if !b.evidence.is_empty() {
                        existing.evidence = b.evidence;
                    }
                }
                if b.phrase.chars().filter(|c| c.is_ascii_uppercase()).count()
                    > existing
                        .phrase
                        .chars()
                        .filter(|c| c.is_ascii_uppercase())
                        .count()
                {
                    existing.phrase = b.phrase;
                }
                for m in b.member_indices {
                    if !existing.member_indices.contains(&m) {
                        existing.member_indices.push(m);
                    }
                }
            }
            None => {
                merged_by_phrase.insert(key, b);
            }
        }
    }

    let mut raw_clues: Vec<(u8, HashSet<usize>, EmergingDarkLineClue)> = Vec::new();
    for b in merged_by_phrase.into_values() {
        if b.member_indices.len() < 2 {
            continue;
        }
        let mut stocks: Vec<EmergingClueStock> = b
            .member_indices
            .iter()
            .map(|&i| candidates[i].stock.clone())
            .collect();
        // Sort stocks inside clue: consecutive streak -> limit-up -> earliest seal -> amount DESC
        stocks.sort_by(|a, c| {
            c.is_limit_up
                .cmp(&a.is_limit_up)
                .then_with(|| c.streak_days.cmp(&a.streak_days))
                .then_with(|| {
                    a.first_seal_time
                        .as_deref()
                        .unwrap_or("99:99")
                        .cmp(c.first_seal_time.as_deref().unwrap_or("99:99"))
                })
                .then_with(|| c.amount_yi.total_cmp(&a.amount_yi))
                .then_with(|| a.security_id.cmp(&c.security_id))
        });

        let stock_count = stocks.len();
        let limit_up_count = stocks.iter().filter(|s| s.is_limit_up).count();
        let total_amount_yi: f64 = stocks.iter().map(|s| s.amount_yi).sum();
        if limit_up_count == 0 && total_amount_yi < 8.0 {
            continue;
        }
        let max_streak = stocks.iter().map(|s| s.streak_days).max().unwrap_or(0);
        let one_word_count = stocks.iter().filter(|s| s.is_one_word).count();
        let earliest_seal_time = stocks
            .iter()
            .filter_map(|s| s.first_seal_time.as_deref())
            .min()
            .map(str::to_string);

        let actionable_candidates: Vec<String> = stocks
            .iter()
            .filter(|s| !s.is_one_word)
            .take(3)
            .map(|s| {
                if s.streak_days >= 2 {
                    match s.first_seal_time.as_deref() {
                        Some(t) => format!("{}({}板·{t})", s.security_name, s.streak_days),
                        None => format!("{}({}板)", s.security_name, s.streak_days),
                    }
                } else if s.is_limit_up {
                    match s.first_seal_time.as_deref() {
                        Some(t) => format!("{}({t}封)", s.security_name),
                        None => format!("{}(涨停)", s.security_name),
                    }
                } else {
                    format!(
                        "{}({:+.1}%)",
                        s.security_name,
                        s.daily_ret.unwrap_or(0.0) * 100.0
                    )
                }
            })
            .collect();

        let id_set: HashSet<usize> = b.member_indices.into_iter().collect();
        raw_clues.push((
            b.source_rank,
            id_set,
            EmergingDarkLineClue {
                clue_phrase: b.phrase,
                clue_source: b.source.to_string(),
                stock_count,
                limit_up_count,
                max_streak,
                one_word_count,
                total_amount_yi: round6(total_amount_yi),
                earliest_seal_time,
                actionable_candidates,
                sample_evidence: b.evidence,
                stocks,
            },
        ));
    }

    // Rank: news_co_mention > niche_concept > assoc_desc, then limit-up count, stock count, amount.
    raw_clues.sort_by(|a, c| {
        c.2.limit_up_count
            .cmp(&a.2.limit_up_count)
            .then_with(|| a.0.cmp(&c.0))
            .then_with(|| c.2.stock_count.cmp(&a.2.stock_count))
            .then_with(|| c.2.total_amount_yi.total_cmp(&a.2.total_amount_yi))
            .then_with(|| a.2.clue_phrase.cmp(&c.2.clue_phrase))
    });

    // Deduplicate overlapping clues sharing >= 60% of the smaller stock set.
    let mut kept_sets: Vec<HashSet<usize>> = Vec::new();
    let mut out = Vec::new();
    for (_, set, clue) in raw_clues {
        if out.len() >= max_clues {
            break;
        }
        let redundant = kept_sets.iter().any(|prev| {
            let inter = prev.intersection(&set).count();
            let denom = prev.len().min(set.len()).max(1);
            (inter as f64) / (denom as f64) >= 0.60
        });
        if !redundant {
            kept_sets.push(set);
            out.push(clue);
        }
    }
    out
}
