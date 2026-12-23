//! Theme candidate normalization, suffix phrase extraction, and domain term mining.
use super::lexicon::{
    DOMAIN_TERM_ANCHORS, GENERIC_BROAD_CONCEPTS, THEME_PREFIX_STOPWORDS, is_cjk, is_stopword,
};
use std::collections::HashSet;

pub(super) fn normalize_theme_candidate(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    for suffix in ["概念股", "概念", "产业链", "板块", "题材"] {
        if let Some(base) = s.strip_suffix(suffix) {
            s = base.trim();
            break;
        }
    }
    // Split off preceding multi-char verb/clause markers inside an unpunctuated span
    // (avoids single-char splits like "为" breaking brand names such as "华为算力").
    for sep in [
        "不属于",
        "不涉及",
        "并非",
        "不是",
        "属于",
        "涉及",
        "公司为",
        "认定为",
        "打造",
        "聚焦",
        "围绕",
        "关注",
        "炒作",
        "成为",
        "包括",
        "以及",
        "作为",
        "接入",
        "适配",
        "部署",
        "相关",
    ] {
        if let Some(pos) = s.rfind(sep) {
            let tail = s[pos + sep.len()..].trim();
            if tail.chars().count() >= 2 {
                s = tail;
            }
        }
    }
    // Strip leading date / boilerplate / connector fragments iteratively.
    loop {
        let before = s;
        // Strip leading digits + Chinese date/board counters like "12月14日电", "2连板", "3板"
        if let Some(rest) = s.strip_prefix(|c: char| c.is_ascii_digit()) {
            let trimmed_num = rest.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.');
            if let Some(after_u) = trimmed_num
                .strip_prefix("连板")
                .or_else(|| trimmed_num.strip_prefix("日电"))
                .or_else(|| trimmed_num.strip_prefix("月"))
                .or_else(|| trimmed_num.strip_prefix("日"))
                .or_else(|| trimmed_num.strip_prefix("板"))
                .or_else(|| trimmed_num.strip_prefix("只"))
                .or_else(|| trimmed_num.strip_prefix("个"))
            {
                s = after_u.trim();
            }
        }
        for lead in [
            "财联社",
            "市场关注公司为",
            "公司为",
            "市场关注",
            "针对市场关注",
            "针对",
            "关于",
            "早盘",
            "午后",
            "尾盘",
            "盘中",
            "盘前",
            "盘后",
            "今日",
            "昨日",
            "竞价",
            "多只",
            "多个",
            "部分",
            "相关",
            "旗下",
            "涉及",
            "布局",
            "聚焦",
            "围绕",
            "包括",
            "以及",
            "此前",
            "最新",
            "公司",
            "市场",
            "国内",
            "我国",
            "全球",
            "多地",
            "加速",
            "推动",
            "赋能",
            "打造",
            "A股",
            "等",
            "为",
            "是",
            "的",
            "与",
            "和",
            "及",
            "对",
            "向",
            "在",
            "从",
            "由",
            "被",
            "让",
        ] {
            if let Some(rest) = s.strip_prefix(lead)
                && rest.chars().count() >= 2
            {
                s = rest.trim();
            }
        }
        if s == before {
            break;
        }
    }
    let clen = s.chars().count();
    if !(2..=12).contains(&clen) {
        return None;
    }
    if is_stopword(s) || THEME_PREFIX_STOPWORDS.contains(&s) || GENERIC_BROAD_CONCEPTS.contains(&s)
    {
        return None;
    }
    let has_cjk = s.chars().any(is_cjk);
    let has_alpha = s.chars().any(|c| c.is_ascii_alphabetic());
    if !has_cjk && (!has_alpha || clen < 3) {
        return None;
    }
    Some(s.to_string())
}

/// Extract brand-new or emerging theme prefixes before standard A-share markers
/// (`概念股` / `概念` / `产业链` / `板块` / `题材`), supporting CJK and mixed ASCII+CJK
/// themes (e.g. `DeepSeek概念震荡拉升` -> `DeepSeek`, `华为算力概念震荡走强` -> `华为算力`).
pub(super) fn extract_theme_suffix_phrases(trimmed: &str) -> Vec<String> {
    let mut out = Vec::new();
    const MARKERS: &[&str] = &["概念股", "概念", "产业链", "板块", "题材"];
    for &marker in MARKERS {
        let mut search_from = 0usize;
        while let Some(rel) = trimmed[search_from..].find(marker) {
            let m_start = search_from + rel;
            let prefix_slice = &trimmed[..m_start];
            let mut chars: Vec<char> = Vec::new();
            for ch in prefix_slice.chars().rev() {
                if is_cjk(ch) || ch.is_ascii_alphanumeric() || ch == '-' || ch == '+' || ch == '·'
                {
                    chars.push(ch);
                    if chars.len() >= 14 {
                        break;
                    }
                } else {
                    break;
                }
            }
            chars.reverse();
            let raw_prefix: String = chars.into_iter().collect();
            if let Some(norm) = normalize_theme_candidate(&raw_prefix)
                && !out.contains(&norm)
            {
                out.push(norm);
            }
            search_from = m_start + marker.len();
        }
    }
    out
}

/// Extract concrete, high-signal domain terms from a headline or `assoc_desc` snippet.
pub(super) fn extract_domain_terms(text: &str) -> Vec<String> {
    let mut terms = Vec::new();
    let mut seen = HashSet::new();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return terms;
    }

    // 1. Exact matches against curated A-share industry/technology anchor lexicon.
    let upper = trimmed.to_ascii_uppercase();
    for &anchor in DOMAIN_TERM_ANCHORS {
        let hit = if anchor.is_ascii() {
            upper.contains(&anchor.to_ascii_uppercase())
        } else {
            trimmed.contains(anchor)
        };
        if hit && seen.insert(anchor.to_string()) {
            terms.push(anchor.to_string());
        }
    }

    // 2. Pattern-based extraction for standard A-share theme headlines (`<X>概念`/`板块`/`产业链`).
    for phrase in extract_theme_suffix_phrases(trimmed) {
        if seen.insert(phrase.clone()) {
            terms.push(phrase);
        }
    }

    // 3. Quoted explicit proper nouns/themes inside `“...”`, `《...》`, `「...」` (2..=12 chars).
    let quotes = [('“', '”'), ('《', '》'), ('「', '」'), ('【', '】')];
    for (open_q, close_q) in quotes {
        let mut rest = trimmed;
        while let Some(s_idx) = rest.find(open_q) {
            let after = &rest[s_idx + open_q.len_utf8()..];
            if let Some(e_idx) = after.find(close_q) {
                let inner = after[..e_idx].trim();
                if let Some(norm) = normalize_theme_candidate(inner)
                    && seen.insert(norm.clone())
                {
                    terms.push(norm);
                }
                rest = &after[e_idx + close_q.len_utf8()..];
            } else {
                break;
            }
        }
    }

    // 4. Clean short CJK noun phrases delimited by punctuation (2..=6 chars) that end in
    //    concrete industry/product/theme markers (avoids noisy arbitrary n-grams).
    const CONCRETE_SUFFIXES: &[&str] = &[
        "芯片",
        "电池",
        "材料",
        "设备",
        "机器人",
        "算力",
        "火箭",
        "卫星",
        "眼镜",
        "电源",
        "电机",
        "传感器",
        "光学",
        "雷达",
        "医药",
        "创新药",
        "疫苗",
        "算子",
        "模型",
        "经济",
        "生态",
        "化工",
        "金属",
        "矿业",
        "能源",
        "电力",
        "电网",
        "氢能",
        "核电",
        "光伏",
        "风电",
        "储能",
        "航运",
        "物流",
        "消费",
        "零售",
        "旅游",
        "影视",
        "游戏",
        "传媒",
        "教育",
        "地产",
        "金融",
        "支付",
        "重组",
        "并购",
        "化债",
    ];
    for seg in
        trimmed.split(|c: char| !is_cjk(c) && !c.is_ascii_alphanumeric() && c != '-' && c != '+')
    {
        let seg = seg.trim();
        let clen = seg.chars().count();
        if (2..=6).contains(&clen)
            && !is_stopword(seg)
            && CONCRETE_SUFFIXES
                .iter()
                .any(|suf| seg.ends_with(suf) && seg != *suf)
            && seen.insert(seg.to_string())
        {
            terms.push(seg.to_string());
        }
    }

    terms
}
