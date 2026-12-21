//! P1-3 Emerging Dark-Line Detector ("未归类强势股暗线萌芽发现器").
//!
//! Pure deterministic, strictly point-in-time (`<= as_of`) clustering of non-ST strong stocks
//! (`is_limit_up` or `daily_ret >= +7%`) that are NOT yet explained by the Top-12 hot concepts.
//! Extracts shared niche CLS concepts, co-mentioned news phrases, and concrete `assoc_desc`
//! business terms to surface early-stage emerging themes BEFORE they hit the mainstream Top-10.
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

fn is_false(v: &bool) -> bool {
    !*v
}

fn round6(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        let r = (v * 1_000_000.0).round() / 1_000_000.0;
        if r == 0.0 { 0.0 } else { r }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmergingClueStock {
    pub security_id: String,
    pub security_name: String,
    pub daily_ret: Option<f64>,
    pub streak_days: usize,
    pub is_limit_up: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub is_one_word: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seal_time: Option<String>,
    pub amount_yi: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turnover_pct: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EmergingDarkLineClue {
    pub clue_phrase: String,
    /// `"news_co_mention"` | `"niche_concept"` | `"assoc_desc"`
    pub clue_source: String,
    pub stock_count: usize,
    pub limit_up_count: usize,
    pub max_streak: usize,
    pub one_word_count: usize,
    pub total_amount_yi: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earliest_seal_time: Option<String>,
    /// Tradeable non-one-word turnover strong stocks inside this emerging thread.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actionable_candidates: Vec<String>,
    pub sample_evidence: String,
    pub stocks: Vec<EmergingClueStock>,
}

pub struct DarkLineCandidate {
    pub stock: EmergingClueStock,
    pub niche_concepts: Vec<String>,
    pub news_titles: Vec<String>,
    pub assoc_descs: Vec<String>,
}

const GENERIC_BROAD_CONCEPTS: &[&str] = &[
    "国企改革",
    "央企改革",
    "地方国资",
    "一带一路",
    "西部大开发",
    "专精特新",
    "华为概念",
    "人工智能",
    "新能源汽车",
    "比亚迪概念",
    "小米概念",
    "宁德时代概念",
    "特斯拉",
    "股权转让",
    "业绩预增",
    "中报预增",
    "年报预增",
    "三季报预增",
    "摘帽",
    "破净股",
    "高股息",
    "出海",
    "跨境电商",
];

const NEWS_STOPWORDS: &[&str] = &[
    "涨停",
    "连板",
    "首板",
    "炸板",
    "反包",
    "跌停",
    "异动",
    "复牌",
    "停牌",
    "公告",
    "公司",
    "股份",
    "有限",
    "集团",
    "科技",
    "控股",
    "实业",
    "发展",
    "投资",
    "建设",
    "管理",
    "服务",
    "运营",
    "业务",
    "主营",
    "产品",
    "研发",
    "生产",
    "销售",
    "制造",
    "行业",
    "市场",
    "板块",
    "概念",
    "题材",
    "龙头",
    "核心",
    "主要",
    "目前",
    "今年",
    "同比",
    "环比",
    "增长",
    "下降",
    "提升",
    "推进",
    "加快",
    "加强",
    "支持",
    "促进",
    "布局",
    "合作",
    "项目",
    "订单",
    "客户",
    "领域",
    "方向",
    "全国",
    "中国",
    "国家",
    "全球",
    "国际",
    "国内",
    "海外",
    "今日",
    "盘中",
    "盘后",
    "早盘",
    "午后",
    "尾盘",
    "财联社",
    "电",
    "快讯",
    "证券",
    "机构",
    "研报",
    "表示",
    "称",
    "发布",
    "启动",
    "举行",
    "召开",
    "拟",
    "亿元",
    "万元",
    "股份有限",
    "有限公司",
    "子公司",
    "全资",
    "控股股东",
    "实际控制人",
    "上市公司",
    "互动平台",
    "投资者",
    "回复",
    "风险提示",
    "股价",
    "交易",
    "涨幅",
    "走强",
    "拉升",
    "活跃",
    "大涨",
    "暴涨",
    "封板",
    "一字",
    "主力",
    "资金",
];

const DOMAIN_TERM_ANCHORS: &[&str] = &[
    "脑机接口",
    "可控核聚变",
    "商业航天",
    "卫星互联网",
    "低空经济",
    "人形机器人",
    "具身智能",
    "固态电池",
    "全固态电池",
    "半固态电池",
    "液冷",
    "铜缆高速连接",
    "光模块",
    "光刻机",
    "光刻胶",
    "先进封装",
    "存储芯片",
    "算力芯片",
    "国产算力",
    "量子计算",
    "量子通信",
    "AI眼镜",
    "智能眼镜",
    "AI智能体",
    "AI玩具",
    "AI手机",
    "AIPC",
    "AI医疗",
    "AI教育",
    "AI搜索",
    "谷子经济",
    "首发经济",
    "银发经济",
    "冰雪经济",
    "宠物经济",
    "海洋经济",
    "深海科技",
    "低空飞行",
    "飞行汽车",
    "无人机",
    "无人驾驶",
    "智驾",
    "车路云",
    "灵巧手",
    "行星滚柱丝杠",
    "丝杠",
    "减速器",
    "PEEK",
    "eVTOL",
    "RISC-V",
    "HBM",
    "CPO",
    "PCB",
    "BBU",
    "HVDC",
    "AIDC",
    "BC电池",
    "钙钛矿",
    "核聚变",
    "核电",
    "超导",
    "稀土",
    "稀土永磁",
    "锑",
    "钨",
    "锗",
    "镓",
    "黄金",
    "白银",
    "磷化工",
    "氟化工",
    "民爆",
    "化债",
    "并购重组",
    "借壳",
    "跨境支付",
    "数字货币",
    "稳定币",
    "RWA",
    "数据要素",
    "算力租赁",
    "信创",
    "鸿蒙",
    "昇腾",
    "海思",
    "星闪",
    "6G",
    "商业火箭",
    "可回收火箭",
    "卫星导航",
    "低轨卫星",
    "生物制造",
    "合成生物",
    "创新药",
    "减肥药",
    "细胞治疗",
    "基因编辑",
    "中药",
    "育儿补贴",
    "三胎",
    "托育",
    "养老",
    "免税",
    "预制菜",
    "零食",
    "短剧",
    "潮玩",
    "IP经济",
    "可控核",
    "水电站",
    "抽水蓄能",
    "虚拟电厂",
    "特高压",
    "燃气轮机",
    "柴油发电机",
    "算力电源",
    "液冷服务器",
    "人形",
    "机器人",
    "传感器",
    "激光雷达",
    "折叠屏",
    "硅光",
    "玻璃基板",
    "碳化硅",
    "氮化镓",
    "第三代半导体",
    "半导体设备",
    "半导体材料",
    "工业母机",
    "航空发动机",
    "大飞机",
    "军工电子",
    "船舶",
    "港口航运",
    "统一大市场",
    "供销社",
    "种业",
    "转基因",
    "智慧农业",
];

fn is_cjk(ch: char) -> bool {
    ('\u{4E00}'..='\u{9FFF}').contains(&ch)
}

fn is_stopword(s: &str) -> bool {
    if NEWS_STOPWORDS.contains(&s) {
        return true;
    }
    // Reject pure numbers or single characters
    let chars: Vec<char> = s.chars().collect();
    if chars.len() < 2 || chars.iter().all(|c| c.is_ascii_digit() || *c == '.') {
        return true;
    }
    // Reject strings containing boilerplate verbs/markers
    for bad in [
        "有限公司",
        "股份",
        "涨停",
        "连板",
        "公告",
        "财联社",
        "提示",
        "同比",
        "环比",
        "季度",
        "亿元",
        "万元",
        "主营业务",
        "全资子",
        "控股子",
    ] {
        if s.contains(bad) {
            return true;
        }
    }
    false
}

fn overlaps_hot_boards(phrase: &str, top_hot_board_names: &HashSet<String>) -> bool {
    let p_low = phrase.to_ascii_lowercase();
    let p_len = p_low.chars().count();
    for bn in top_hot_board_names {
        let b_low = bn.to_ascii_lowercase();
        let b_len = b_low.chars().count();
        if b_low == p_low {
            return true;
        }
        // Only suppress a broad echo when the hot board is MORE specific than the candidate phrase
        // (e.g. hot board `固态电池` suppresses generic `电池`), NOT vice versa (`机器人` must NOT
        // swallow niche dark line `人形机器人`).
        if p_len >= 2 && b_len > p_len && b_low.contains(&p_low) {
            return true;
        }
    }
    false
}

const THEME_PREFIX_STOPWORDS: &[&str] = &[
    "热门",
    "权重",
    "消费",
    "大消费",
    "科技",
    "大科技",
    "周期",
    "成长",
    "价值",
    "红利",
    "高股息",
    "高位",
    "低位",
    "强势",
    "活跃",
    "领涨",
    "领跌",
    "主流",
    "主线",
    "细分",
    "核心",
    "龙头",
    "人气",
    "相关",
    "其他",
    "其余",
    "部分",
    "多只",
    "多个",
    "多家",
    "上述",
    "这些",
    "局部",
    "市场",
    "两市",
    "全市场",
    "盘面",
    "今日",
    "昨日",
    "早盘",
    "午后",
    "尾盘",
    "盘中",
    "盘前",
    "盘后",
    "竞价",
    "涨停",
    "连板",
    "首板",
    "异动",
    "概念",
    "板块",
    "题材",
    "行业",
    "产业",
    "产业链",
    "公司",
    "标的",
    "个股",
    "资金",
    "主力",
    "情绪",
    "方向",
    "风格",
    "指数",
    "权重股",
    "题材股",
    "概念股",
];

fn normalize_theme_candidate(raw: &str) -> Option<String> {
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
fn extract_theme_suffix_phrases(trimmed: &str) -> Vec<String> {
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
fn extract_domain_terms(text: &str) -> Vec<String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_stock(
        id: &str,
        name: &str,
        streak: usize,
        one_word: bool,
        seal: Option<&str>,
    ) -> EmergingClueStock {
        EmergingClueStock {
            security_id: id.into(),
            security_name: name.into(),
            daily_ret: Some(0.10),
            streak_days: streak,
            is_limit_up: true,
            is_one_word: one_word,
            first_seal_time: seal.map(str::to_string),
            amount_yi: 8.5,
            turnover_pct: Some(12.0),
        }
    }

    #[test]
    fn detects_news_and_niche_dark_lines_and_excludes_top_hot_boards() {
        let top_hot: HashSet<String> = ["食品饮料".to_string(), "华为昇腾".to_string()].into();
        let cands = vec![
            DarkLineCandidate {
                stock: mk_stock("001001.SZ", "火箭甲", 2, true, Some("09:30")),
                niche_concepts: vec!["商业火箭".into(), "食品饮料".into()],
                news_titles: vec!["可回收火箭试飞取得突破 商业火箭产业链迎催化".into()],
                assoc_descs: vec!["公司主营商业火箭发动机零部件".into()],
            },
            DarkLineCandidate {
                stock: mk_stock("001002.SZ", "火箭乙", 1, false, Some("09:42")),
                niche_concepts: vec!["商业火箭".into()],
                news_titles: vec!["多地出台政策支持商业火箭发射基地建设".into()],
                assoc_descs: vec!["公司参与商业火箭结构件配套".into()],
            },
            DarkLineCandidate {
                stock: mk_stock("300888.SZ", "材料甲", 1, false, Some("10:15")),
                niche_concepts: vec!["PEEK材料".into()],
                news_titles: vec![],
                assoc_descs: vec!["子公司具备PEEK材料量产能力".into()],
            },
            DarkLineCandidate {
                stock: mk_stock("300889.SZ", "材料乙", 1, false, Some("10:30")),
                niche_concepts: vec!["PEEK材料".into()],
                news_titles: vec![],
                assoc_descs: vec!["公司研发PEEK轻量化材料用于机器人".into()],
            },
        ];

        let clues = detect_emerging_dark_lines(&cands, &top_hot, 6);
        assert_eq!(clues.len(), 2);
        // News-backed 商业火箭 ranks cleanly and excludes one-word 火箭甲 from actionable_candidates!
        let rocket = clues.iter().find(|c| c.clue_phrase == "商业火箭").unwrap();
        assert_eq!(rocket.clue_source, "news_co_mention");
        assert_eq!(rocket.stock_count, 2);
        assert_eq!(rocket.one_word_count, 1);
        assert_eq!(rocket.earliest_seal_time.as_deref(), Some("09:30"));
        assert_eq!(rocket.actionable_candidates, vec!["火箭乙(09:42封)"]);
        // Already-hot 食品饮料 MUST NOT appear in dark lines!
        assert!(!clues.iter().any(|c| c.clue_phrase == "食品饮料"));
        // Niche concept PEEK材料 surfaced cleanly!
        assert!(clues.iter().any(|c| c.clue_phrase == "PEEK材料"));
    }

    #[test]
    fn extracts_unlisted_mixed_ascii_and_cjk_themes_without_hardcoding() {
        // Brand-new theme headlines NOT in DOMAIN_TERM_ANCHORS must be extracted cleanly.
        let ds_terms = extract_domain_terms("DeepSeek概念震荡拉升 浙大网新等多股涨停");
        assert!(
            ds_terms.iter().any(|t| t == "DeepSeek"),
            "expected DeepSeek from headline, got {ds_terms:?}"
        );
        let hw_terms = extract_domain_terms("早盘华为算力概念震荡走强 恒为科技等多股涨停");
        assert!(
            hw_terms.iter().any(|t| t == "华为算力"),
            "expected 华为算力 from headline, got {hw_terms:?}"
        );
        let clarify_terms = extract_domain_terms(
            "针对市场关注公司为“DeepSeek概念股”的情况，公司与深度求索无任何业务往来",
        );
        assert!(
            clarify_terms.iter().any(|t| t == "DeepSeek"),
            "expected DeepSeek from clarification quote, got {clarify_terms:?}"
        );
        // Generic noisy umbrella phrases must NOT become dark-line clues.
        let noisy_terms = extract_domain_terms("大消费板块反复活跃 公司澄清不属于热门概念股");
        assert!(
            !noisy_terms.iter().any(|t| t == "大消费" || t == "热门"),
            "unexpected noisy terms: {noisy_terms:?}"
        );

        // End-to-end clustering: merges headline + clarification + case variant into one clue
        // when DeepSeek概念 is not in Top-12 hot boards.
        let top_hot: HashSet<String> = ["电力".to_string(), "汽车".to_string()].into();
        let cands = vec![
            DarkLineCandidate {
                stock: mk_stock("002432.SZ", "九安医疗", 2, true, Some("09:30")),
                niche_concepts: vec!["DeepSeek概念".into()],
                news_titles: vec!["DeepSeek概念震荡拉升 浙大网新等多股涨停".into()],
                assoc_descs: vec![],
            },
            DarkLineCandidate {
                stock: mk_stock("000818.SZ", "航锦科技", 2, true, Some("09:30")),
                niche_concepts: vec![],
                news_titles: vec!["针对市场关注公司为“deepseek概念股”的情况".into()],
                assoc_descs: vec![],
            },
            DarkLineCandidate {
                stock: mk_stock("000409.SZ", "云鼎科技", 2, false, Some("09:30")),
                niche_concepts: vec!["DeepSeek概念".into()],
                news_titles: vec![],
                assoc_descs: vec![],
            },
        ];
        let clues = detect_emerging_dark_lines(&cands, &top_hot, 6);
        let ds = clues
            .iter()
            .find(|c| c.clue_phrase == "DeepSeek")
            .expect("expected merged DeepSeek dark-line clue");
        assert_eq!(ds.clue_source, "news_co_mention");
        assert_eq!(ds.stock_count, 3);
        assert_eq!(ds.one_word_count, 2);
        assert_eq!(ds.actionable_candidates, vec!["云鼎科技(2板·09:30)"]);

        // Once DeepSeek概念 enters Top-12 hot boards, dark-line detector cleanly suppresses it.
        let top_hot_with_ds: HashSet<String> =
            ["电力".to_string(), "DeepSeek概念".to_string()].into();
        let clues_after = detect_emerging_dark_lines(&cands, &top_hot_with_ds, 6);
        assert!(!clues_after.iter().any(|c| c.clue_phrase == "DeepSeek"));

        // Generic hot board `机器人` must NOT swallow niche dark line `人形机器人`;
        // conversely, specific hot board `固态电池` suppresses generic `电池`.
        let generic_hot: HashSet<String> = ["机器人".to_string(), "固态电池".to_string()].into();
        assert!(!overlaps_hot_boards("人形机器人", &generic_hot));
        assert!(overlaps_hot_boards("电池", &generic_hot));
    }
}
