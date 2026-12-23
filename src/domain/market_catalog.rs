//! Core A-share market primitives, fine-grained concept/industry catalogs,
//! and deterministic entity/keyword matchers used by post-close review,
//! async news enrichment, and single-stock X-Ray.
use super::error::{DomainError, Result};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

pub fn exchange_for_code(code: &str) -> Result<&'static str> {
    let (number, suffix) = code
        .split_once('.')
        .ok_or_else(|| DomainError::invalid("code", "expected six digits and exchange suffix"))?;
    if number.len() != 6 || !number.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DomainError::invalid(
            "code",
            "expected six digits and exchange suffix",
        ));
    }
    match suffix {
        "SH" => Ok("SSE"),
        "SZ" => Ok("SZSE"),
        "BJ" => Ok("BSE"),
        _ => Err(DomainError::invalid("code", "unsupported exchange suffix")),
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SecurityMeta {
    pub code: String,
    pub name: String,
    pub exchange: String,
    pub industry: String,
    pub status: String,
    pub list_date: Option<NaiveDate>,
    pub delist_date: Option<NaiveDate>,
}

#[derive(Clone, Copy, Debug)]
pub struct CompactDailyBar {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub adj_factor: f64,
    pub volume: i64,
    pub amount: f64,
    pub turnover: Option<f64>,
    /// Circulating market capitalization in CNY (`floatcapital` from `stock_daily`), when observed.
    pub float_cap_cny: Option<f64>,
}

impl CompactDailyBar {
    pub fn adj_close(&self) -> Option<f64> {
        if self.close.is_finite()
            && self.close > 0.0
            && self.adj_factor.is_finite()
            && self.adj_factor > 0.0
        {
            Some(self.close * self.adj_factor)
        } else {
            None
        }
    }

    pub fn adj_open(&self) -> Option<f64> {
        if self.open.is_finite()
            && self.open > 0.0
            && self.adj_factor.is_finite()
            && self.adj_factor > 0.0
        {
            Some(self.open * self.adj_factor)
        } else {
            None
        }
    }

    pub fn is_traded(&self) -> bool {
        self.volume > 0 && self.adj_close().is_some()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectorTrack {
    ClsConcept,
    SwIndustry,
}

impl SectorTrack {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClsConcept => "cls_concept",
            Self::SwIndustry => "sw_industry",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConceptMemberInfo {
    pub code: String,
    pub name: String,
    #[serde(default)]
    pub is_core: bool,
    #[serde(default)]
    pub weight: i32,
    #[serde(default)]
    pub assoc_desc: String,
}

/// Stored representation of a concept board constituent inside `cls_concept_board.members` JSONB
/// with optional bi-temporal lifecycle metadata (RFC-0009 §2.2). Backward compatible with legacy
/// entries that omit lifecycle timestamps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredConceptMember {
    #[serde(flatten)]
    pub info: ConceptMemberInfo,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_seen_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_seen_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed_at: Option<DateTime<Utc>>,
}

impl StoredConceptMember {
    /// Returns true if the member is currently active (`removed_at` is absent).
    pub fn is_active(&self) -> bool {
        self.removed_at.is_none()
    }

    /// Point-in-time membership predicate (RFC-0009 §2.2 rule 5):
    /// `(first_seen_at IS NULL OR first_seen_at <= as_of) AND (removed_at IS NULL OR removed_at > as_of)`.
    pub fn is_active_as_of(&self, as_of: DateTime<Utc>) -> bool {
        let seen_ok = self.first_seen_at.is_none_or(|t| t <= as_of);
        let not_removed = self.removed_at.is_none_or(|t| t > as_of);
        seen_ok && not_removed
    }
}

/// Maximum number of archived (`removed_at IS NOT NULL`) historical members retained per board
/// to keep JSONB storage strictly bounded over multi-year operation.
const MAX_REMOVED_MEMBERS_ARCHIVE: usize = 200;

/// Normalize and merge incoming constituent snapshots with previously stored bi-temporal members.
/// - Newly seen members receive `first_seen_at = captured_at`, `last_seen_at = captured_at`, `removed_at = None`.
/// - Retained members preserve their existing `first_seen_at` (including `None` for pre-lifecycle rows),
///   refresh `last_seen_at = captured_at`, and clear `removed_at` if previously removed.
/// - Previously active members absent from `incoming` receive `removed_at = captured_at`.
pub fn merge_concept_members_lifecycle(
    existing: &[StoredConceptMember],
    incoming: &[ConceptMemberInfo],
    captured_at: DateTime<Utc>,
) -> Vec<StoredConceptMember> {
    let mut prev_by_code: HashMap<String, &StoredConceptMember> =
        HashMap::with_capacity(existing.len());
    for m in existing {
        prev_by_code.insert(m.info.code.trim().to_ascii_uppercase(), m);
    }

    // Deduplicate incoming members deterministically by normalized security code.
    let mut incoming_dedup: BTreeMap<String, ConceptMemberInfo> = BTreeMap::new();
    for m in incoming {
        let norm_code = m.code.trim().to_ascii_uppercase();
        if norm_code.is_empty() {
            continue;
        }
        let mut clean = m.clone();
        clean.code = norm_code.clone();
        clean.name = clean.name.trim().to_string();
        clean.assoc_desc = clean.assoc_desc.trim().to_string();
        incoming_dedup
            .entry(norm_code)
            .and_modify(|cur| {
                cur.is_core |= clean.is_core;
                if clean.weight > cur.weight {
                    cur.weight = clean.weight;
                }
                if cur.name.is_empty() && !clean.name.is_empty() {
                    cur.name = clean.name.clone();
                }
                if cur.assoc_desc.is_empty() && !clean.assoc_desc.is_empty() {
                    cur.assoc_desc = clean.assoc_desc.clone();
                }
            })
            .or_insert(clean);
    }

    let mut active_out: Vec<StoredConceptMember> = Vec::with_capacity(incoming_dedup.len());
    for (norm_code, info) in &incoming_dedup {
        if let Some(prev) = prev_by_code.get(norm_code) {
            active_out.push(StoredConceptMember {
                info: info.clone(),
                first_seen_at: prev.first_seen_at,
                last_seen_at: Some(captured_at),
                removed_at: None,
            });
        } else {
            active_out.push(StoredConceptMember {
                info: info.clone(),
                first_seen_at: Some(captured_at),
                last_seen_at: Some(captured_at),
                removed_at: None,
            });
        }
    }
    active_out.sort_by(|a, b| {
        b.info
            .is_core
            .cmp(&a.info.is_core)
            .then_with(|| b.info.weight.cmp(&a.info.weight))
            .then_with(|| a.info.code.cmp(&b.info.code))
    });

    let mut removed_out: Vec<StoredConceptMember> = Vec::new();
    for prev in existing {
        let norm_code = prev.info.code.trim().to_ascii_uppercase();
        if incoming_dedup.contains_key(&norm_code) {
            continue;
        }
        let mut archived = prev.clone();
        archived.info.code = norm_code;
        if archived.removed_at.is_none() {
            archived.removed_at = Some(captured_at);
        }
        removed_out.push(archived);
    }
    // Keep most recently removed entries first, tie-break by code, then bound archive size.
    removed_out.sort_by(|a, b| {
        b.removed_at
            .cmp(&a.removed_at)
            .then_with(|| a.info.code.cmp(&b.info.code))
    });
    removed_out.truncate(MAX_REMOVED_MEMBERS_ARCHIVE);

    active_out.extend(removed_out);
    active_out
}

/// Filter stored concept members to active constituents, either currently (`as_of = None`)
/// or at a specific PIT timestamp (`as_of = Some(ts)`).
pub fn filter_active_members(
    stored: Vec<StoredConceptMember>,
    as_of: Option<DateTime<Utc>>,
) -> Vec<ConceptMemberInfo> {
    stored
        .into_iter()
        .filter(|m| match as_of {
            Some(ts) => m.is_active_as_of(ts),
            None => m.is_active(),
        })
        .map(|m| m.info)
        .collect()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConceptBoardDef {
    pub board_code: String,
    pub board_name: String,
    pub track: SectorTrack,
    pub members: Vec<ConceptMemberInfo>,
    /// Official index code if available (e.g. `801080.SL` for Shenwan Electronics).
    pub official_index_code: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EnrichedNewsArticle {
    pub public_id: String,
    pub source: String,
    pub published_at: DateTime<Utc>,
    pub title: String,
    pub content: String,
    pub level: String,
    pub primary_topic: String,
}

#[derive(Clone, Copy, Debug)]
pub struct IndexDailyBar {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: i64,
    pub amount: f64,
}

impl IndexDailyBar {
    pub fn valid_close(&self) -> Option<f64> {
        if self.close.is_finite() && self.close > 0.0 {
            Some(self.close)
        } else {
            None
        }
    }
}

type PrefixPatterns = HashMap<(char, char), Vec<(Vec<char>, usize)>>;

const GENERIC_COLLISION_STOCK_NAMES: &[&str] = &[
    "机器人",
    "农产品",
    "太平洋",
    "太阳能",
    "新产业",
    "中国软件",
    "中国电影",
    "中国出版",
    "国际医学",
    "数字政通",
    "航天信息",
    "第一创业",
    "商业城",
    "医药商业",
    "新材料",
    "新能源",
    "人工智能",
    "大数据",
    "云计算",
    "物联网",
    "半导体",
];

const RESEARCH_CITE_TOKENS: &[&str] = &[
    "研报",
    "报告",
    "指出",
    "认为",
    "表示",
    "点评",
    "预测",
    "维持",
    "评级",
    "测算",
    "预计",
    "分析师",
    "团队",
    "观点",
    "首席",
    "发布研究",
    "研判",
    "称",
];

const CORPORATE_SUBJECT_FOLLOWERS: &[&str] = &[
    "：", ":", "(", "（", "公告", "涨停", "跌停", "股份", "公司", "拟", "披露", "发布", "签署",
    "签订", "中标", "回应", "互动", "一字", "盘中", "午后", "拉升", "大涨", "大跌",
];

fn is_generic_collision_name(name: &str) -> bool {
    GENERIC_COLLISION_STOCK_NAMES.contains(&name)
}

fn is_financial_institution_name(name: &str) -> bool {
    name.ends_with("证券")
        || matches!(
            name,
            "中金公司"
                | "东方财富"
                | "同花顺"
                | "大智慧"
                | "指南针"
                | "招商银行"
                | "中国银行"
                | "工商银行"
                | "建设银行"
                | "农业银行"
                | "交通银行"
                | "兴业银行"
                | "平安银行"
                | "民生银行"
                | "中信银行"
                | "光大银行"
                | "浦发银行"
                | "中国人寿"
                | "中国平安"
        )
}

fn context_window_after(chars: &[char], end: usize, max_len: usize) -> String {
    chars[end..chars.len().min(end + max_len)].iter().collect()
}

fn context_window_before(chars: &[char], start: usize, max_len: usize) -> String {
    chars[start.saturating_sub(max_len)..start].iter().collect()
}

/// Fast deterministic multi-pattern Chinese equity matcher (zero extra crates).
/// Guards against generic Chinese noun collisions (e.g. "机器人", "农产品", "太阳能", "太平洋")
/// and excludes broker/bank analyst research-report citations (e.g. "中信证券研报指出...").
pub struct EntityIndex {
    metas: Vec<SecurityMeta>,
    by_code6: HashMap<String, usize>,
    by_prefix2: PrefixPatterns,
}

impl EntityIndex {
    pub fn build(metas: Vec<SecurityMeta>) -> Self {
        let mut by_code6 = HashMap::with_capacity(metas.len());
        let mut by_prefix2: PrefixPatterns = HashMap::new();
        for (idx, m) in metas.iter().enumerate() {
            if let Some(code6) = m.code.split('.').next()
                && code6.len() == 6
                && code6.bytes().all(|b| b.is_ascii_digit())
            {
                by_code6.insert(code6.to_string(), idx);
            }
            let clean = m.name.trim().replace([' ', '\u{3000}'], "");
            let chars: Vec<char> = clean.chars().collect();
            if chars.len() >= 3 {
                by_prefix2
                    .entry((chars[0], chars[1]))
                    .or_default()
                    .push((chars.clone(), idx));
            }
            let stripped = clean
                .strip_prefix("*ST")
                .or_else(|| clean.strip_prefix("ST"))
                .unwrap_or("");
            let schars: Vec<char> = stripped.chars().collect();
            if schars.len() >= 3 && schars != chars {
                by_prefix2
                    .entry((schars[0], schars[1]))
                    .or_default()
                    .push((schars, idx));
            }
        }
        for list in by_prefix2.values_mut() {
            list.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.1.cmp(&b.1)));
            list.dedup_by(|a, b| a.0 == b.0 && a.1 == b.1);
        }
        Self {
            metas,
            by_code6,
            by_prefix2,
        }
    }

    /// Returns `(security_index, matched_by)` sorted & deduped.
    pub fn match_text(
        &self,
        text: &str,
        effective_session: NaiveDate,
    ) -> Vec<(usize, &'static str)> {
        let mut found: BTreeMap<usize, &'static str> = BTreeMap::new();
        let chars: Vec<char> = text.chars().take(1800).collect();
        let n = chars.len();
        let mut i = 0;
        while i < n {
            if chars[i].is_ascii_digit() {
                let start = i;
                while i < n && chars[i].is_ascii_digit() {
                    i += 1;
                }
                if i - start == 6 {
                    let prev_ok = start == 0 || !chars[start - 1].is_ascii_alphanumeric();
                    let next_ok = i == n || !chars[i].is_ascii_alphanumeric();
                    if prev_ok && next_ok {
                        let code6: String = chars[start..i].iter().collect();
                        if let Some(&idx) = self.by_code6.get(&code6)
                            && self.eligible_on(idx, effective_session)
                        {
                            found.insert(idx, "code");
                        }
                    }
                }
                continue;
            }
            if i + 2 < n
                && let Some(cands) = self.by_prefix2.get(&(chars[i], chars[i + 1]))
            {
                for (pat, idx) in cands {
                    let plen = pat.len();
                    if i + plen <= n && chars[i..i + plen] == pat[..] {
                        if self.eligible_on(*idx, effective_session)
                            && self.passes_context_guard(*idx, &chars, i, i + plen)
                        {
                            found.entry(*idx).or_insert("name_hint");
                        }
                        break;
                    }
                }
            }
            i += 1;
        }
        found.into_iter().collect()
    }

    fn passes_context_guard(&self, idx: usize, chars: &[char], start: usize, end: usize) -> bool {
        let name = self.metas[idx].name.trim();
        let after = context_window_after(chars, end, 16);
        let before = context_window_before(chars, start, 6);

        if is_generic_collision_name(name) {
            let preceded_by_compound = before.chars().last().is_some_and(|c| {
                !matches!(
                    c,
                    '【' | '[' | ' ' | '\n' | '，' | '、' | '。' | '；' | '：' | ':' | '"' | '“'
                )
            });
            if preceded_by_compound {
                return false;
            }
            let has_subject_cue = CORPORATE_SUBJECT_FOLLOWERS
                .iter()
                .any(|cue| after.starts_with(cue));
            if !has_subject_cue {
                return false;
            }
        }

        if is_financial_institution_name(name)
            && RESEARCH_CITE_TOKENS.iter().any(|tok| after.contains(tok))
        {
            return false;
        }

        true
    }

    fn eligible_on(&self, idx: usize, session: NaiveDate) -> bool {
        let m = &self.metas[idx];
        if let Some(list_d) = m.list_date
            && list_d > session
        {
            return false;
        }
        if let Some(delist_d) = m.delist_date
            && delist_d < session
        {
            return false;
        }
        true
    }

    pub fn meta(&self, idx: usize) -> &SecurityMeta {
        &self.metas[idx]
    }
}

/// Official 31 Shenwan Level-1 Industry -> Index code + high-precision domain keyword list.
pub fn official_sw_industry_specs() -> Vec<(&'static str, &'static str, &'static [&'static str])> {
    vec![
        (
            "801010.SL",
            "农林牧渔",
            &[
                "农林牧渔",
                "生猪",
                "猪肉",
                "猪价",
                "鸡肉",
                "白羽鸡",
                "饲料",
                "种业",
                "转基因",
                "粮食安全",
                "水产养殖",
            ],
        ),
        (
            "801030.SL",
            "基础化工",
            &[
                "基础化工",
                "化工",
                "聚氨酯",
                "MDI",
                "钛白粉",
                "磷化工",
                "草甘膦",
                "化肥",
                "农药",
                "氟化工",
                "制冷剂",
                "聚酯",
                "PTA",
                "纯碱",
                "甲醇",
            ],
        ),
        (
            "801040.SL",
            "钢铁",
            &["钢铁", "粗钢", "钢价", "螺纹钢", "铁矿石", "特钢", "钢企"],
        ),
        (
            "801050.SL",
            "有色金属",
            &[
                "有色金属",
                "稀土",
                "黄金",
                "金价",
                "铜价",
                "电解铝",
                "氧化铝",
                "锂矿",
                "碳酸锂",
                "金属锑",
                "钨价",
                "白银",
                "钴",
                "镍价",
                "小金属",
            ],
        ),
        (
            "801080.SL",
            "电子",
            &[
                "半导体",
                "芯片",
                "光刻机",
                "晶圆",
                "存储芯片",
                "HBM",
                "PCB",
                "消费电子",
                "AI手机",
                "AI眼镜",
                "面板",
                "OLED",
                "先进封装",
                "算力芯片",
                "GPU",
            ],
        ),
        (
            "801110.SL",
            "家用电器",
            &[
                "家用电器",
                "家电",
                "白色家电",
                "空调",
                "扫地机器人",
                "以旧换新",
                "黑电",
                "小家电",
            ],
        ),
        (
            "801120.SL",
            "食品饮料",
            &[
                "食品饮料",
                "白酒",
                "茅台",
                "啤酒",
                "乳业",
                "奶粉",
                "调味品",
                "零食",
                "预制菜",
                "饮料",
            ],
        ),
        (
            "801130.SL",
            "纺织服饰",
            &["纺织服饰", "纺织服装", "服装", "鞋服", "户外服饰", "纺服"],
        ),
        (
            "801140.SL",
            "轻工制造",
            &[
                "轻工制造",
                "造纸",
                "纸浆",
                "家居",
                "定制家居",
                "包装印刷",
                "文具",
            ],
        ),
        (
            "801150.SL",
            "医药生物",
            &[
                "医药生物",
                "创新药",
                "CXO",
                "CRO",
                "生物医药",
                "减肥药",
                "GLP-1",
                "医疗器械",
                "疫苗",
                "中药",
                "集采",
                "临床试验",
                "血制品",
                "脑机接口",
            ],
        ),
        (
            "801160.SL",
            "公用事业",
            &[
                "公用事业",
                "电力",
                "火电",
                "水电",
                "核电",
                "绿电",
                "天然气",
                "电力改革",
                "虚拟电厂",
                "算电协同",
            ],
        ),
        (
            "801170.SL",
            "交通运输",
            &[
                "交通运输",
                "航运",
                "集运",
                "港口",
                "民航",
                "航空",
                "快递",
                "物流",
                "高铁",
                "铁路",
                "高速公路",
            ],
        ),
        (
            "801180.SL",
            "房地产",
            &[
                "房地产",
                "楼市",
                "商品房",
                "二手房",
                "房贷",
                "保障房",
                "城中村改造",
                "地产政策",
                "土拍",
            ],
        ),
        (
            "801200.SL",
            "商贸零售",
            &[
                "商贸零售",
                "零售",
                "免税",
                "跨境电商",
                "电商",
                "百货",
                "超市",
                "首发经济",
                "谷子经济",
            ],
        ),
        (
            "801210.SL",
            "社会服务",
            &[
                "社会服务",
                "旅游",
                "酒店",
                "餐饮",
                "景区",
                "职业教育",
                "冰雪经济",
                "入境游",
                "免签",
            ],
        ),
        ("801230.SL", "综合", &["综合行业"]),
        (
            "801710.SL",
            "建筑材料",
            &["建筑材料", "水泥", "玻璃", "玻纤", "防水材料", "管材"],
        ),
        (
            "801720.SL",
            "建筑装饰",
            &[
                "建筑装饰",
                "基建",
                "工程建设",
                "水利建设",
                "装配式建筑",
                "一带一路",
                "旧改",
            ],
        ),
        (
            "801730.SL",
            "电力设备",
            &[
                "电力设备",
                "光伏",
                "储能",
                "锂电池",
                "固态电池",
                "风电",
                "特高压",
                "电网",
                "充电桩",
                "氢能",
                "可控核聚变",
                "逆变器",
                "钠电池",
            ],
        ),
        (
            "801740.SL",
            "国防军工",
            &[
                "国防军工",
                "军工",
                "商业航天",
                "大飞机",
                "航母",
                "无人机",
                "低空经济",
                "导弹",
                "卫星互联网",
                "军贸",
            ],
        ),
        (
            "801750.SL",
            "计算机",
            &[
                "计算机",
                "人工智能",
                "大模型",
                "DeepSeek",
                "AI应用",
                "AI智能体",
                "信创",
                "国产软件",
                "网络安全",
                "数据要素",
                "智驾",
                "自动驾驶",
                "量子计算",
                "算力租赁",
            ],
        ),
        (
            "801760.SL",
            "传媒",
            &[
                "传媒",
                "游戏",
                "版号",
                "短剧",
                "影视",
                "院线",
                "春节档",
                "出版",
                "AIGC",
                "广告营销",
                "AI漫剧",
            ],
        ),
        (
            "801770.SL",
            "通信",
            &[
                "通信",
                "光模块",
                "CPO",
                "算力",
                "液冷",
                "5G",
                "6G",
                "卫星通信",
                "运营商",
                "光纤光缆",
                "铜缆高速连接",
            ],
        ),
        (
            "801780.SL",
            "银行",
            &[
                "银行业",
                "国有大行",
                "城商行",
                "净息差",
                "存款利率",
                "LPR",
                "信贷投放",
            ],
        ),
        (
            "801790.SL",
            "非银金融",
            &[
                "非银金融",
                "券商",
                "证券行业",
                "并购重组",
                "保险行业",
                "险资",
                "互联网金融",
                "互金",
                "多元金融",
            ],
        ),
        (
            "801880.SL",
            "汽车",
            &[
                "汽车",
                "新能源汽车",
                "智能驾驶",
                "无人驾驶",
                "华为汽车",
                "智驾",
                "重卡",
                "汽车零部件",
                "飞行汽车",
                "eVTOL",
                "特斯拉",
            ],
        ),
        (
            "801890.SL",
            "机械设备",
            &[
                "机械设备",
                "人形机器人",
                "具身智能",
                "机器人",
                "工业母机",
                "工程机械",
                "挖掘机",
                "减速器",
                "丝杠",
                "海工装备",
                "半导体设备",
                "轨交设备",
            ],
        ),
        (
            "801950.SL",
            "煤炭",
            &["煤炭", "动力煤", "焦煤", "煤价", "煤企"],
        ),
        (
            "801960.SL",
            "石油石化",
            &[
                "石油石化",
                "原油",
                "国际油价",
                "天然气",
                "油气",
                "炼化",
                "页岩气",
            ],
        ),
        (
            "801970.SL",
            "环保",
            &[
                "环保",
                "固废处理",
                "污水处理",
                "碳中和",
                "碳交易",
                "垃圾分类",
                "节能环保",
            ],
        ),
        (
            "801980.SL",
            "美容护理",
            &["美容护理", "医美", "玻尿酸", "化妆品", "美妆", "胶原蛋白"],
        ),
    ]
}

fn extra_cls_aliases(board_name: &str) -> &'static [&'static str] {
    match board_name {
        "CPO" => &["光模块", "共封装光学", "800G", "1.6T"],
        "液冷IDC" => &["液冷", "液冷服务器", "浸没式液冷"],
        "低空经济" => &["eVTOL", "飞行汽车", "低空"],
        "AI模型" => &["大模型", "GPT", "Claude", "Gemini", "通义千问", "豆包"],
        "DeepSeek概念" => &["深度求索", "DeepSeek-R1", "DeepSeek-V3"],
        "AI智能体" => &["Agent", "智能体", "AI Agent"],
        "可控核聚变" => &["核聚变", "人造太阳", "托卡马克"],
        "商业航天" => &["商业火箭", "星链", "千帆星座", "卫星互联网"],
        "人形机器人" => &["具身智能", "宇树", "Optimus", "灵巧手", "行星滚柱丝杠"],
        "固态电池" => &["半固态电池", "全固态电池", "硫化物电解质"],
        "算力芯片" => &["AI芯片", "国产算力", "GPU", "ASIC"],
        "华为昇腾" => &["昇腾", "Ascend", "鲲鹏", "昇腾AI"],
        "华为鸿蒙" => &["鸿蒙", "HarmonyOS", "纯血鸿蒙", "开源鸿蒙"],
        "华为海思" => &["海思", "麒麟芯片"],
        "华为云" => &["盘古大模型"],
        "存储器" => &["存储芯片", "DRAM", "NAND", "闪存", "存储模组"],
        "AI眼镜" => &["智能眼镜", "AR眼镜"],
        "脑机接口" => &["脑机"],
        "量子科技" => &["量子计算", "量子通信"],
        "创新药" => &["GLP-1", "ADC药物", "双抗", "出海BD"],
        "有色·锑" => &["金属锑", "锑价", "锑矿"],
        "有色·铝" => &["电解铝", "氧化铝", "铝价"],
        "有色·锌" => &["精炼锌", "锌价", "锌矿"],
        "有色·钒" => &["钒电池", "五氧化二钒"],
        "盐" => &["盐业", "食盐", "原盐"],
        _ => &[],
    }
}

fn derive_cls_keywords(board_name: &str) -> Vec<String> {
    let trimmed = board_name.trim();
    if matches!(
        trimmed,
        "消费精选"
            | "山西国资"
            | "重庆国资"
            | "福建国资"
            | "深圳国资"
            | "广西国资"
            | "新疆国资"
            | "北京国资"
            | "山东国资"
            | "广东国资"
            | "上海国资"
            | "江苏国资"
            | "浙江国资"
            | "四川国资"
            | "湖南国资"
            | "湖北国资"
            | "河南国资"
            | "安徽国资"
            | "陕西国资"
            | "辽宁国资"
            | "吉林国资"
            | "黑龙江国资"
            | "天津国资"
            | "河北国资"
            | "江西国资"
            | "云南国资"
            | "贵州国资"
    ) {
        return Vec::new();
    }
    let mut kws = Vec::new();
    if trimmed.contains('·') {
        kws.push(trimmed.to_string());
    } else if trimmed.chars().count() >= 2 {
        kws.push(trimmed.to_string());
        for suffix in ["概念", "产业链", "产业", "行业"] {
            if let Some(base) = trimmed.strip_suffix(suffix)
                && base.chars().count() >= 2
                && !matches!(
                    base,
                    "保险" | "期货" | "其他" | "综合" | "科技" | "制造" | "服务"
                )
            {
                kws.push(base.to_string());
            }
        }
    }
    for &alias in extra_cls_aliases(trimmed) {
        kws.push(alias.to_string());
    }
    kws.sort();
    kws.dedup();
    kws
}

type ZhKeywordBuckets = HashMap<(char, char), Vec<(Vec<char>, String, usize)>>;

pub(crate) struct BoardKeywordIndex {
    pub(crate) boards: Vec<ConceptBoardDef>,
    ascii_kws: Vec<(String, usize)>,
    zh_prefix2: ZhKeywordBuckets,
}

impl BoardKeywordIndex {
    pub(crate) fn build(
        boards: Vec<ConceptBoardDef>,
        custom_kws: Option<&HashMap<String, Vec<String>>>,
    ) -> Self {
        let mut ascii_kws = Vec::new();
        let mut zh_prefix2: ZhKeywordBuckets = HashMap::new();
        for (idx, b) in boards.iter().enumerate() {
            let kws = if let Some(map) = custom_kws {
                map.get(&b.board_code).cloned().unwrap_or_default()
            } else {
                derive_cls_keywords(&b.board_name)
            };
            for kw in kws {
                if kw.is_empty() {
                    continue;
                }
                if kw.is_ascii() {
                    if kw.len() >= 2 {
                        ascii_kws.push((kw.to_ascii_uppercase(), idx));
                    }
                } else {
                    let chars: Vec<char> = kw.chars().collect();
                    if chars.len() >= 2 {
                        zh_prefix2
                            .entry((chars[0], chars[1]))
                            .or_default()
                            .push((chars, kw, idx));
                    }
                }
            }
        }
        for list in zh_prefix2.values_mut() {
            list.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.2.cmp(&b.2)));
        }
        Self {
            boards,
            ascii_kws,
            zh_prefix2,
        }
    }

    pub(crate) fn match_text(&self, text: &str) -> Vec<(usize, String)> {
        let mut found: BTreeMap<usize, String> = BTreeMap::new();
        let chars: Vec<char> = text.chars().take(600).collect();
        let n = chars.len();
        for i in 0..n {
            if i + 1 < n
                && let Some(cands) = self.zh_prefix2.get(&(chars[i], chars[i + 1]))
            {
                for (pat, kw, b_idx) in cands {
                    let plen = pat.len();
                    if i + plen <= n && chars[i..i + plen] == pat[..] {
                        found.entry(*b_idx).or_insert_with(|| kw.clone());
                    }
                }
            }
        }
        let upper = text
            .chars()
            .take(600)
            .collect::<String>()
            .to_ascii_uppercase();
        let ubytes = upper.as_bytes();
        for (kw, b_idx) in &self.ascii_kws {
            if found.contains_key(b_idx) {
                continue;
            }
            let kb = kw.as_bytes();
            let klen = kb.len();
            let mut pos = 0;
            while pos + klen <= ubytes.len() {
                if let Some(rel) = upper[pos..].find(kw.as_str()) {
                    let start = pos + rel;
                    let end = start + klen;
                    let prev_ok = start == 0 || !ubytes[start - 1].is_ascii_alphanumeric();
                    let next_ok = end == ubytes.len() || !ubytes[end].is_ascii_alphanumeric();
                    if prev_ok && next_ok {
                        found.insert(*b_idx, kw.clone());
                        break;
                    }
                    pos = start + 1;
                } else {
                    break;
                }
            }
        }
        found.into_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exchange_code_validation_rejects_invalid_suffixes() {
        assert_eq!(exchange_for_code("600000.SH").unwrap(), "SSE");
        assert_eq!(exchange_for_code("000001.SZ").unwrap(), "SZSE");
        assert_eq!(exchange_for_code("920001.BJ").unwrap(), "BSE");
        for bad in ["000001", "123456.US", "12345.SH", "000001.SZ;DROP"] {
            assert!(exchange_for_code(bad).is_err());
        }
    }

    #[test]
    fn entity_matcher_respects_ipo_list_date_and_code_boundaries() {
        let index = EntityIndex::build(vec![
            SecurityMeta {
                code: "300750.SZ".into(),
                name: "宁德时代".into(),
                exchange: "SZ".into(),
                industry: "电力设备".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2018, 6, 11).unwrap()),
                delist_date: None,
            },
            SecurityMeta {
                code: "688999.SH".into(),
                name: "未来芯片".into(),
                exchange: "SH".into(),
                industry: "半导体".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2025, 6, 1).unwrap()),
                delist_date: None,
            },
        ]);
        let d_early = NaiveDate::from_ymd_opt(2025, 2, 10).unwrap();
        let d_late = NaiveDate::from_ymd_opt(2025, 7, 10).unwrap();

        let m1 = index.match_text("宁德时代发布新品，未来芯片跟进，流水号1300750", d_early);
        assert_eq!(m1.len(), 1);
        assert_eq!(index.meta(m1[0].0).code, "300750.SZ");

        let m2 = index.match_text("未来芯片(688999)获大额订单", d_late);
        assert_eq!(m2.len(), 1);
        assert_eq!(m2[0].1, "code");
    }

    #[test]
    fn entity_matcher_blocks_generic_noun_and_broker_citation_noise() {
        let index = EntityIndex::build(vec![
            SecurityMeta {
                code: "300024.SZ".into(),
                name: "机器人".into(),
                exchange: "SZ".into(),
                industry: "机械设备".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2009, 10, 30).unwrap()),
                delist_date: None,
            },
            SecurityMeta {
                code: "600030.SH".into(),
                name: "中信证券".into(),
                exchange: "SH".into(),
                industry: "非银金融".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2003, 1, 6).unwrap()),
                delist_date: None,
            },
            SecurityMeta {
                code: "000591.SZ".into(),
                name: "太阳能".into(),
                exchange: "SZ".into(),
                industry: "公用事业".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(1996, 2, 8).unwrap()),
                delist_date: None,
            },
        ]);
        let d = NaiveDate::from_ymd_opt(2025, 3, 10).unwrap();

        let noisy = index.match_text(
            "中信证券研报指出，人形机器人与太阳能发电产业2025年将迎来高速增长",
            d,
        );
        assert!(noisy.is_empty(), "unexpected false match: {noisy:?}");

        let real1 = index.match_text("机器人：拟签订3亿元工业自动化合同", d);
        assert_eq!(real1.len(), 1);
        assert_eq!(index.meta(real1[0].0).code, "300024.SZ");

        let real2 = index.match_text("中信证券：2025年净利润同比增长22%", d);
        assert_eq!(real2.len(), 1);
        assert_eq!(index.meta(real2[0].0).code, "600030.SH");

        let real3 = index.match_text("中节能太阳能(000591)披露定增进展", d);
        assert_eq!(real3.len(), 1);
        assert_eq!(index.meta(real3[0].0).code, "000591.SZ");
    }

    #[test]
    fn board_keyword_index_matches_aliases_and_ascii_boundaries() {
        let idx = BoardKeywordIndex::build(
            vec![
                ConceptBoardDef {
                    board_code: "cls82534".into(),
                    board_name: "华为昇腾".into(),
                    track: SectorTrack::ClsConcept,
                    members: vec![],
                    official_index_code: None,
                },
                ConceptBoardDef {
                    board_code: "cls82452".into(),
                    board_name: "CPO".into(),
                    track: SectorTrack::ClsConcept,
                    members: vec![],
                    official_index_code: None,
                },
            ],
            None,
        );
        let hits = idx.match_text("昇腾AI算力需求爆发，800G光模块订单超预期");
        assert_eq!(hits.len(), 2);
        let no_sub = idx.match_text("ACPOWORD should not match XCPO1");
        assert!(no_sub.is_empty());
    }

    #[test]
    fn deepseek_concept_matches_dedicated_board_without_stealing_from_ai_model() {
        let idx = BoardKeywordIndex::build(
            vec![
                ConceptBoardDef {
                    board_code: "cls81957".into(),
                    board_name: "AI模型".into(),
                    track: SectorTrack::ClsConcept,
                    members: vec![],
                    official_index_code: None,
                },
                ConceptBoardDef {
                    board_code: "cls82571".into(),
                    board_name: "DeepSeek概念".into(),
                    track: SectorTrack::ClsConcept,
                    members: vec![],
                    official_index_code: None,
                },
            ],
            None,
        );
        let hits = idx.match_text("DeepSeek概念震荡拉升 浙大网新等多股涨停");
        assert_eq!(hits.len(), 1);
        assert_eq!(idx.boards[hits[0].0].board_code, "cls82571");

        let hits2 = idx.match_text("公司与深度求索无任何业务往来");
        assert_eq!(hits2.len(), 1);
        assert_eq!(idx.boards[hits2[0].0].board_code, "cls82571");
    }

    #[test]
    fn concept_member_bi_temporal_lifecycle_merge_and_as_of_filtering() {
        let t1 = DateTime::parse_from_rfc3339("2026-10-01T13:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let t2 = DateTime::parse_from_rfc3339("2026-11-01T13:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let t3 = DateTime::parse_from_rfc3339("2026-12-01T13:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        let batch1 = vec![
            ConceptMemberInfo {
                code: "000001.SZ".into(),
                name: "平安银行".into(),
                is_core: true,
                weight: 90,
                assoc_desc: "初始成员".into(),
            },
            ConceptMemberInfo {
                code: "000002.SZ".into(),
                name: "万科A".into(),
                is_core: false,
                weight: 50,
                assoc_desc: "将被移除".into(),
            },
        ];
        let m1 = merge_concept_members_lifecycle(&[], &batch1, t1);
        assert_eq!(m1.len(), 2);
        assert!(
            m1.iter()
                .all(|m| m.first_seen_at == Some(t1) && m.is_active())
        );

        // Batch 2: keep 000001.SZ, remove 000002.SZ, add 600519.SH (with duplicate entry to dedup).
        let batch2 = vec![
            ConceptMemberInfo {
                code: "000001.sz".into(),
                name: "平安银行".into(),
                is_core: true,
                weight: 95,
                assoc_desc: "更新权重".into(),
            },
            ConceptMemberInfo {
                code: "600519.SH".into(),
                name: "贵州茅台".into(),
                is_core: false,
                weight: 60,
                assoc_desc: "新进成员".into(),
            },
            ConceptMemberInfo {
                code: "600519.SH".into(),
                name: "贵州茅台".into(),
                is_core: true,
                weight: 88,
                assoc_desc: "重复条目去重取高权".into(),
            },
        ];
        let m2 = merge_concept_members_lifecycle(&m1, &batch2, t2);
        assert_eq!(m2.len(), 3);
        let kept = m2.iter().find(|m| m.info.code == "000001.SZ").unwrap();
        assert_eq!(kept.first_seen_at, Some(t1));
        assert_eq!(kept.last_seen_at, Some(t2));
        assert_eq!(kept.removed_at, None);

        let added = m2.iter().find(|m| m.info.code == "600519.SH").unwrap();
        assert_eq!(added.first_seen_at, Some(t2));
        assert_eq!(added.removed_at, None);
        assert!(added.info.is_core);
        assert_eq!(added.info.weight, 88);

        let removed = m2.iter().find(|m| m.info.code == "000002.SZ").unwrap();
        assert_eq!(removed.first_seen_at, Some(t1));
        assert_eq!(removed.removed_at, Some(t2));
        assert!(!removed.is_active());

        // As-of t1: 000001.SZ and 000002.SZ active; 600519.SH NOT yet present.
        let as_of_t1: Vec<String> = filter_active_members(m2.clone(), Some(t1))
            .into_iter()
            .map(|m| m.code)
            .collect();
        assert_eq!(as_of_t1, vec!["000001.SZ", "000002.SZ"]);

        // As-of t2: 000001.SZ and 600519.SH active; 000002.SZ excluded.
        let as_of_t2: Vec<String> = filter_active_members(m2.clone(), Some(t2))
            .into_iter()
            .map(|m| m.code)
            .collect();
        assert_eq!(as_of_t2, vec!["000001.SZ", "600519.SH"]);

        // Batch 3: re-add 000002.SZ -> removed_at resets to None, original first_seen_at preserved.
        let batch3 = vec![ConceptMemberInfo {
            code: "000002.SZ".into(),
            name: "万科A".into(),
            is_core: false,
            weight: 70,
            assoc_desc: "回归".into(),
        }];
        let m3 = merge_concept_members_lifecycle(&m2, &batch3, t3);
        let restored = m3.iter().find(|m| m.info.code == "000002.SZ").unwrap();
        assert_eq!(restored.first_seen_at, Some(t1));
        assert_eq!(restored.last_seen_at, Some(t3));
        assert_eq!(restored.removed_at, None);
    }

    #[test]
    fn stored_concept_member_deserializes_legacy_json_without_lifecycle_fields() {
        let legacy = serde_json::json!([
            {"code": "000158.SZ", "name": "常山北明", "is_core": true, "weight": 100, "assoc_desc": "旧版"}
        ]);
        let parsed: Vec<StoredConceptMember> = serde_json::from_value(legacy).unwrap();
        assert_eq!(parsed.len(), 1);
        assert!(parsed[0].is_active());
        assert_eq!(parsed[0].first_seen_at, None);
        assert!(parsed[0].is_active_as_of(Utc::now()));
    }
}
