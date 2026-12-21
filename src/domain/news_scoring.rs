//! Pure deterministic L1 news authority & signal scoring engine for A-share post-close review.
//!
//! Design principles:
//!   1. **Upward authority weighting with positive baselines**: top-level national policy (`T1`),
//!      ministry/state-media/national-standard policy (`T2`), and concrete first-hand facts (`T3`)
//!      receive strong positive boosts; routine/soft/clarification flashes (`T4 = 0.5`) and
//!      omnibus digests (`Digest = 0.2`) remain strictly positive (never zeroed or negatively
//!      penalized) because A-share short-term speculation often treats clarifications as attention
//!      confirmation rather than guaranteed bearish catalysts.
//!   2. **Observational notice flags**: clarifications, regulatory inquiries, and external headwinds
//!      are surfaced as explicit factual badges (`NoticeFlag`) without subjective negative scoring.
//!   3. **Cross-day policy backing**: structural long-term planning & top-level policy items
//!      (`T1`/`T2` with `Structural`/`Mixed` horizon) decay smoothly across 10 trading sessions
//!      (`half_life = 5` trading days) instead of vanishing overnight.
use super::news_enrichment::SimilarNewsHit;
use chrono::{DateTime, Duration, Timelike, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const NEWS_SCORING_RULE_VERSION: &str = "dx-news-signal-l1-v1";
pub const L2_EXTRACT_TASK_ID: &str = "dx-news-signal-l2-v1";
pub const POLICY_BACKING_LOOKBACK_DAYS: usize = 10;
pub const POLICY_BACKING_HALF_LIFE_DAYS: f64 = 5.0;

pub const L2_EXTRACT_RUBRIC: &str = r#"你是A股盘后投研新闻权威度与催化属性标注器。只输出严格符合 output_schema 的 JSON，不要做多空涨跌预测。
1. authority_tier（权威层级，仅做正向权威分级）：
   - T1：中共中央政治局会议、中央经济工作会议、中央财经/金融委、国务院常务会议（国常会）、中共中央/国务院发文、全国人大、政府工作报告、国家五年规划纲要（如十五五）等顶层直发消息。注意：研报或媒体二手解读顶层会议绝不能标T1，只能标T4。
   - T2：核心部委（发改委/工信部/财政部/央行/证监会/国资委/商务部/能源局等）正式政策、国家标准/GB技术规范、省级多年产业行动方案、《人民日报》头版/仲音/评论员、《求是》、新华社权威发布、《新闻联播》单条专题。
   - T3：一手硬事实与实质突破——上市公司重大合同/收购控股权/停牌重组/业绩大幅预增、产品涨价或权威产销数据、外资举牌增持、头部科技/产业巨头实质进展（如IPO推进、重大项目获许可、量产下线、并网投运）。
   - T4：普通快讯、券商研报/风口研报/电报解读/机构调研、互动易问答、盘中涨跌异动播报、框架意向协议、以及个股澄清/无直接关联/减持/问询/外部限制提示公告（澄清公告固定归T4并在notice_flag标注clarification，不归零）。
   - Digest：多条拼盘综述（如《新闻联播》要闻N条、美股盘前要闻一览、隔夜全球要闻、早报晚报、收评午评、涨停分析、投资日历）。
2. horizon（时间久期）：
   - structural：国家长期规划、五年规划、顶层制度改革、多年产业行动方案；
   - mixed：兼具即时催化与中长期规范意义（如国标启动会、个人养老金制度扩容）；
   - pulse：短期事件脉冲或常规公司动态。
3. novelty（增量新颖度，结合 context 中近30天相似历史新闻判断）：
   - first_or_upgrade：首提新方向、措辞明显升级、首次量化细则/国标启动/重大首次突破；
   - concrete_progress：正常新增落地进展；
   - reiteration：与近30天 context 高度相似的常规重申、旧闻复读或无新增量化进展。
4. notice_flag（客观事实标签，不扣分）：
   - none：正常催化/事实；
   - clarification：澄清/非主营/无直接关联/订单极小/暂未形成收入/尚处初期；
   - regulatory_risk：减持/问询函/立案/警示函/停牌核查/严重异常波动；
   - external_headwind：海外禁令/双反调查/制裁/机构下调目标价/取消上市地位。
5. reason：不超过36字中文客观依据。"#;

/// Strict JSON Schema sent by `dx` to `knowledge-platform`'s domain-agnostic `POST /v2/extract`.
pub fn l2_extract_output_schema() -> Value {
    json!({
        "type": "object",
        "additionalProperties": false,
        "required": ["authority_tier", "horizon", "novelty", "notice_flag", "reason"],
        "properties": {
            "authority_tier": {
                "type": "string",
                "enum": ["T1", "T2", "T3", "T4", "Digest"]
            },
            "horizon": {
                "type": "string",
                "enum": ["pulse", "structural", "mixed"]
            },
            "novelty": {
                "type": "string",
                "enum": ["first_or_upgrade", "concrete_progress", "reiteration"]
            },
            "notice_flag": {
                "type": "string",
                "enum": ["none", "clarification", "regulatory_risk", "external_headwind"]
            },
            "reason": {
                "type": "string",
                "minLength": 2,
                "maxLength": 64
            }
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum AuthorityTier {
    /// Omnibus recaps, multi-item digests, daily calendars (lowest baseline: `0.2`).
    Digest,
    /// Routine C-level flashes, research recaps, interactive Q&A, intraday chatter, clarifications (`0.5`).
    T4,
    /// Concrete first-hand corporate/industry facts: major orders, M&A, earnings, price hikes, tech giants (`1.8`).
    T3,
    /// Core ministry policies, national standards, People's Daily / Qiushi / single-topic state media (`3.0`).
    T2,
    /// Top-level national policy: Politburo, Central Economic Work Conference, State Council Executive Meeting, Five-Year Plans (`5.0`).
    T1,
}

impl AuthorityTier {
    pub fn weight(self) -> f64 {
        match self {
            Self::T1 => 5.0,
            Self::T2 => 3.0,
            Self::T3 => 1.8,
            Self::T4 => 0.5,
            Self::Digest => 0.2,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::T1 => "T1",
            Self::T2 => "T2",
            Self::T3 => "T3",
            Self::T4 => "T4",
            Self::Digest => "Digest",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::T1 => "T1顶层",
            Self::T2 => "T2部委",
            Self::T3 => "T3硬事实",
            Self::T4 => "T4常规",
            Self::Digest => "拼盘",
        }
    }

    pub fn is_policy_backing_eligible(self) -> bool {
        matches!(self, Self::T1 | Self::T2)
    }

    fn downgrade_one(self) -> Self {
        match self {
            Self::T1 => Self::T2,
            Self::T2 => Self::T3,
            Self::T3 => Self::T4,
            Self::T4 => Self::T4,
            Self::Digest => Self::Digest,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalystHorizon {
    /// Short-term event / intraday or next-day pulse.
    Pulse,
    /// Long-term national planning, top-level reform, multi-year industrial policy.
    Structural,
    /// Both immediate catalyst and structural policy significance (e.g., national standard kickoff).
    Mixed,
}

impl CatalystHorizon {
    pub fn is_structural(self) -> bool {
        matches!(self, Self::Structural | Self::Mixed)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalystNovelty {
    /// First-time mention, policy wording upgrade, or concrete new milestone/standard (`1.25`).
    FirstOrUpgrade,
    /// Regular new concrete development (`1.00`).
    ConcreteProgress,
    /// Routine reiteration / high-similarity repeat of prior reports (`0.50`).
    Reiteration,
}

impl CatalystNovelty {
    pub fn multiplier(self) -> f64 {
        match self {
            Self::FirstOrUpgrade => 1.25,
            Self::ConcreteProgress => 1.0,
            Self::Reiteration => 0.5,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoticeFlag {
    None,
    /// Clarification / non-core / no direct link / minimal revenue notices (attention badge, zero penalty).
    Clarification,
    /// Regulatory inquiry, share reduction, investigation, delisting/abnormal-move warning.
    RegulatoryRisk,
    /// External ban, tariff/anti-dumping, downgrade, delisting abroad.
    ExternalHeadwind,
}

impl NoticeFlag {
    pub fn short_label(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Clarification => Some("澄清"),
            Self::RegulatoryRisk => Some("监管/减持"),
            Self::ExternalHeadwind => Some("外部压制"),
        }
    }

    pub fn is_any(self) -> bool {
        !matches!(self, Self::None)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalProvenance {
    RuleL1,
    LlmL2,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NewsSignalProfile {
    pub authority_tier: AuthorityTier,
    pub horizon: CatalystHorizon,
    pub novelty: CatalystNovelty,
    pub notice_flag: NoticeFlag,
    /// `tier_w * novelty_w * level_a_boost` (strictly positive finite `f64`).
    pub base_weight: f64,
    pub provenance: SignalProvenance,
    pub rule_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matched_subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn round6(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        let r = (v * 1_000_000.0).round() / 1_000_000.0;
        if r == 0.0 { 0.0 } else { r }
    }
}

/// Normalize raw news level while preserving authentic `"A"` distinct from `"B"` and `"C"`.
pub fn normalize_news_level(level: &str) -> &'static str {
    let trimmed = level.trim();
    if trimmed.eq_ignore_ascii_case("A") {
        "A"
    } else if trimmed.eq_ignore_ascii_case("B") {
        "B"
    } else {
        "C"
    }
}

/// Detect omnibus recaps, multi-item digests, daily calendars, and market-close roundups.
/// Shared by both `news_enrichment` semantic gating and L1 `AuthorityTier::Digest` classification.
pub fn is_digest_or_recap_title(title: &str) -> bool {
    const DIGEST_PATTERNS: &[&str] = &[
        "涨停分析",
        "涨停复盘",
        "连板股分析",
        "竞价看龙头",
        "收评",
        "午评",
        "龙虎榜",
        "新闻精选",
        "早报",
        "晚报",
        "盘前必读",
        "投资日历",
        "收盘播报",
        "早盘必读",
        "财联社早知道",
        "舆情热点",
        "要闻一览",
        "隔夜全球要闻",
        "你需要知道的",
        "ETF收盘",
        "ETF午评",
        "ETF开盘",
        "大宗交易",
        "融资融券",
    ];
    if DIGEST_PATTERNS.iter().any(|p| title.contains(p)) {
        return true;
    }
    // Catch omnibus broadcasts like `12月10日周四《新闻联播》要闻15条` or `新闻联播要闻汇总`.
    if title.contains("新闻联播") && (title.contains("要闻") || title.contains("汇总")) {
        return true;
    }
    // Catch numbered roundup titles like `今日要闻10条` / `盘前要闻8条`.
    if title.contains("要闻") && title.contains("条") {
        return true;
    }
    false
}

/// Extract the leading publisher/actor subject before a colon (`：` / `:`) or after a standard
/// Cailianpress dateline prefix (`财联社X月X日电，`).
fn extract_subject_slot<'a>(title: &'a str, content: &'a str) -> Option<&'a str> {
    let t = title.trim();
    // Colon-prefixed headline subject: e.g. `中央经济工作会议：...`, `工信部：...`
    let colon_pos = t.find('：').into_iter().chain(t.find(':')).min();
    if let Some(pos) = colon_pos {
        let prefix = t[..pos].trim();
        let char_len = prefix.chars().count();
        if (2..=32).contains(&char_len) && !prefix.starts_with('【') {
            return Some(prefix);
        }
    }
    // Dateline subject in title or opening sentence of content: `财联社12月10日电，...`
    for src in [t, content.trim()] {
        for sep in ["日电，", "日电,"] {
            if let Some(idx) = src.find(sep) {
                let after = src[idx + sep.len()..].trim();
                let clause: &str = after
                    .split(['，', ',', '。', '；', ';', '：', ':'])
                    .next()
                    .unwrap_or("")
                    .trim();
                if clause.chars().count() >= 2 {
                    return Some(clause);
                }
            }
        }
    }
    // Fallback to the leading phrase of a clean non-wrapped headline (e.g. `山东印发...`, `固态锂电池...国标启动会召开`)
    if !t.is_empty() && !t.starts_with('【') {
        let lead = t.split(['，', ',', ' ']).next().unwrap_or(t).trim();
        if lead.chars().count() >= 2 {
            return Some(lead);
        }
    }
    None
}

fn title_has_active_reduction(title: &str) -> bool {
    if !title.contains("减持") {
        return false;
    }
    const NEGATED_REDUCTION: &[&str] = &[
        "终止减持",
        "提前终止减持",
        "不减持",
        "承诺不减持",
        "放弃减持",
        "取消减持",
        "未减持",
        "暂停减持",
        "不实施减持",
    ];
    if NEGATED_REDUCTION.iter().any(|tok| title.contains(tok)) {
        return false;
    }
    true
}

fn detect_notice_flag(title: &str, _content: &str) -> NoticeFlag {
    const REGULATORY_TOKENS: &[&str] = &[
        "问询函",
        "立案调查",
        "警示函",
        "停牌核查",
        "严重异常波动",
        "退市风险",
        "监管函",
        "行政处罚",
    ];
    if title_has_active_reduction(title) || REGULATORY_TOKENS.iter().any(|tok| title.contains(tok))
    {
        return NoticeFlag::RegulatoryRisk;
    }

    const CLARIFICATION_TOKENS: &[&str] = &[
        "澄清",
        "无直接关联",
        "无实质影响",
        "暂未形成收入",
        "暂未形成营收",
        "非公司主营",
        "非主营业务",
        "订单金额极小",
        "收入占比不到",
        "占比极小",
        "不涉及",
        "风险提示",
        "较难收敛",
        "没有“",
        "暂无在手订单",
        "无相关业务",
        "尚处于初期阶段",
    ];
    if CLARIFICATION_TOKENS.iter().any(|tok| title.contains(tok))
        || (title.contains("没有") && title.contains("在手订单"))
    {
        return NoticeFlag::Clarification;
    }

    const EXTERNAL_HEADWIND_TOKENS: &[&str] = &[
        "双反调查",
        "反倾销调查",
        "下调目标价",
        "目标价从",
        "取消上市地位",
        "取消豁免",
        "禁止所有中国",
        "制裁",
        "明确抵制",
        "实体清单",
    ];
    if EXTERNAL_HEADWIND_TOKENS
        .iter()
        .any(|tok| title.contains(tok))
        || (title.contains("取消") && title.contains("上市地位"))
    {
        return NoticeFlag::ExternalHeadwind;
    }

    NoticeFlag::None
}

fn is_soft_wrapper_or_chatter(title: &str, content: &str, level: &str) -> bool {
    const SOFT_TOKENS: &[&str] = &[
        "【风口研报",
        "【电报解读",
        "【机构调研",
        "【公告全知道",
        "【大佬持仓",
        "研报",
        "风口研报",
        "点评",
        "互动易",
        "互动平台",
        "在互动",
        "异动拉升",
        "震荡拉升",
        "午后拉升",
        "震荡走高",
        "震荡反弹",
        "大幅拉升",
        "涨势扩大",
        "延续强势",
        "逆势走强",
        "概念股活跃",
        "板块异动",
        "板块爆发",
        "框架协议",
        "战略合作意向",
        "市场传闻",
        "网传",
        "据传",
        "小作文",
    ];
    if SOFT_TOKENS.iter().any(|tok| title.contains(tok)) {
        return true;
    }
    // Index / intraday price tick flashes like `创业板指涨逾3% 芯片股大幅拉升` or `香港恒生指数收跌0.49%`
    if (title.contains("指数") || title.contains("创业板指") || title.contains("科创50"))
        && (title.contains("涨逾")
            || title.contains("跌逾")
            || title.contains("涨超")
            || title.contains("跌超")
            || title.contains("收涨")
            || title.contains("收跌")
            || title.contains("高开")
            || title.contains("反弹"))
    {
        return true;
    }
    if level == "C" && (content.contains("在互动平台表示") || content.contains("分析师看好"))
    {
        return true;
    }
    false
}

fn match_t1_subject(subject: &str, title: &str) -> Option<&'static str> {
    const T1_SUBJECTS: &[&str] = &[
        "中共中央政治局",
        "政治局会议",
        "政治局常委会",
        "中央经济工作会议",
        "中央金融工作会议",
        "中央财经委员会",
        "中央财经委",
        "中央金融委",
        "中央深改委",
        "中央全面深化改革委员会",
        "国务院常务会议",
        "国常会",
        "中共中央、国务院",
        "中共中央办公厅",
        "国务院办公厅",
        "国务院印发",
        "国务院批复",
        "全国人大常委会",
        "全国人大",
        "政府工作报告",
        "十五五规划",
        "“十五五”规划",
        "十四五规划",
        "中央一号文件",
        "三中全会",
        "四中全会",
        "五中全会",
    ];
    for pat in T1_SUBJECTS {
        if subject.contains(pat) {
            return Some(pat);
        }
    }
    // Exact `国务院` as subject (avoid matching foreign state department `美国国务院`)
    if subject.contains("国务院")
        && !subject.contains("美国国务院")
        && !subject.contains("美国务院")
    {
        return Some("国务院");
    }
    // National Five-Year Plan纲要/建议 appearing directly in a clean primary title
    if (title.contains("“十五五”规划纲要") || title.contains("十五五规划建议"))
        && !title.starts_with('【')
    {
        return Some("十五五规划");
    }
    None
}

fn match_t2_subject(subject: &str, title: &str) -> Option<&'static str> {
    const T2_SUBJECTS: &[&str] = &[
        "国家发改委",
        "发改委",
        "工信部",
        "工业和信息化部",
        "财政部",
        "央行",
        "中国人民银行",
        "证监会",
        "中国证监会",
        "国资委",
        "国务院国资委",
        "商务部",
        "科技部",
        "国家能源局",
        "能源局",
        "国家数据局",
        "金融监管总局",
        "国家金融监督管理总局",
        "住建部",
        "农业农村部",
        "卫健委",
        "国家医保局",
        "医保局",
        "国家药监局",
        "交通运输部",
        "自然资源部",
        "生态环境部",
        "市场监管总局",
        "国家网信办",
        "网信办",
        "国家外汇局",
        "国家统计局",
        "民航局",
        "国防科工局",
        "人民日报",
        "求是",
        "新华社",
        "新闻联播",
        "央视新闻",
        "经济日报",
    ];
    for pat in T2_SUBJECTS {
        if subject.contains(pat) {
            // Avoid matching overseas/foreign central banks or generic press quotes
            const FOREIGN_CENTRAL_BANKS: &[&str] = &[
                "欧央行",
                "欧洲央行",
                "日央行",
                "日本央行",
                "英央行",
                "英国央行",
                "韩央行",
                "韩国央行",
                "瑞央行",
                "瑞士央行",
                "澳洲联储",
                "澳大利亚央行",
                "加拿大央行",
                "印尼央行",
                "土耳其央行",
                "巴西央行",
                "俄罗斯央行",
                "印度央行",
                "墨西哥央行",
                "新西兰央行",
                "南非央行",
                "泰国央行",
                "菲律宾央行",
                "新加坡金管局",
            ];
            if *pat == "央行" && FOREIGN_CENTRAL_BANKS.iter().any(|fb| subject.contains(fb)) {
                continue;
            }
            return Some(pat);
        }
    }
    // National standards / official technical specifications / national system directives / provincial multi-year plans
    if title.contains("国标")
        || title.contains("国家标准")
        || title.contains("GB ")
        || title.contains("GB/")
        || (title.contains("技术规范")
            && (title.contains("启动") || title.contains("发布") || title.contains("征求意见")))
        || (title.contains("公开征求意见") && title.contains('《'))
    {
        return Some("国家标准/规范");
    }
    if title.contains("我国将建立") || title.contains("我国将出台") || title.contains("我国将印发")
    {
        return Some("国家体系建设");
    }
    if (title.contains("印发") || title.contains("出台"))
        && (title.contains("三年行动计划")
            || title.contains("行动方案")
            || title.contains("实施方案")
            || title.contains("若干措施")
            || title.contains("发展规划"))
    {
        return Some("政策行动方案");
    }
    None
}

fn is_weak_ceremonial_action(title: &str) -> bool {
    const STRONG_ACTIONS: &[&str] = &[
        "印发",
        "出台",
        "通过",
        "部署",
        "定调",
        "启动",
        "明确",
        "强调",
        "提出",
        "要求",
        "推进",
        "优化",
        "提高",
        "促进",
        "加快",
        "降准",
        "降息",
        "专项债",
        "补贴",
        "国标",
        "立法",
        "批复",
        "征求意见",
        "发布",
        "实施",
        "扩容",
    ];
    if STRONG_ACTIONS.iter().any(|tok| title.contains(tok)) {
        return false;
    }
    const WEAK_ACTIONS: &[&str] = &[
        "出席论坛",
        "致辞",
        "调研",
        "接受采访",
        "呼吁",
        "表示期待",
        "会见",
        "座谈",
    ];
    WEAK_ACTIONS.iter().any(|tok| title.contains(tok))
}

fn match_t3_hard_fact(title: &str, content: &str) -> Option<&'static str> {
    const HARD_FACT_TOKENS: &[&str] = &[
        "签订",
        "中标",
        "采购合同",
        "销售合同",
        "服务合同",
        "筹划购买",
        "拟收购",
        "拟购买",
        "控制权",
        "股票停牌",
        "重大资产重组",
        "提交IPO",
        "递交IPO",
        "IPO文件",
        "业绩预增",
        "净利润同比",
        "同比暴涨",
        "同比大增",
        "批量下线",
        "正式投产",
        "正式投运",
        "并网发电",
        "规模化应用",
        "获许可",
        "扫清关键障碍",
        "持股比例",
        "举牌",
        "增持",
        "拟投资",
        "投建",
        "提价",
        "涨价",
        "加息",
        "降息",
        "降准",
        "达成",
        "建立合作伙伴关系",
        "分销协议",
        "单次曝光",
        "突破",
        "量产",
    ];
    for tok in HARD_FACT_TOKENS {
        if title.contains(tok) {
            return Some(tok);
        }
    }
    // Check quantified order/investment amounts in title or opening content
    if (title.contains("亿元") || title.contains("亿美元"))
        && (title.contains("合同")
            || title.contains("项目")
            || title.contains("收购")
            || title.contains("估值")
            || title.contains("投资"))
    {
        return Some("量化金额硬事实");
    }
    if content.contains("签订") && content.contains("亿元") && content.contains("合同") {
        return Some("正文大额合同");
    }
    None
}

fn classify_horizon(tier: AuthorityTier, title: &str) -> CatalystHorizon {
    const STRUCTURAL_TOKENS: &[&str] = &[
        "五年规划",
        "十五五",
        "十四五",
        "中长期",
        "三年行动计划",
        "行动方案",
        "顶层设计",
        "总体方案",
        "发展规划",
        "中央经济工作会议",
        "中共中央政治局",
        "政治局会议",
        "政府工作报告",
        "扩大内需",
        "两个比重",
        "基础设施体系",
        "深度融合",
    ];
    const MIXED_TOKENS: &[&str] = &[
        "国标",
        "国家标准",
        "安全技术规范",
        "公开征求意见",
        "个人养老金",
        "扩容",
        "首次",
    ];
    let has_structural = STRUCTURAL_TOKENS.iter().any(|tok| title.contains(tok));
    let has_mixed = MIXED_TOKENS.iter().any(|tok| title.contains(tok));
    if has_structural && has_mixed {
        CatalystHorizon::Mixed
    } else if has_structural {
        CatalystHorizon::Structural
    } else if has_mixed && tier.is_policy_backing_eligible() {
        CatalystHorizon::Mixed
    } else if tier == AuthorityTier::T1 {
        CatalystHorizon::Structural
    } else {
        CatalystHorizon::Pulse
    }
}

fn classify_novelty(tier: AuthorityTier, title: &str) -> CatalystNovelty {
    if matches!(tier, AuthorityTier::Digest | AuthorityTier::T4) {
        return CatalystNovelty::ConcreteProgress;
    }
    const FIRST_OR_UPGRADE_TOKENS: &[&str] = &[
        "首次",
        "首套",
        "首个",
        "首提",
        "启动会",
        "两个比重",
        "大幅提高",
        "超预期",
        "突破",
        "提交IPO",
        "获许可",
        "扫清关键障碍",
        "暴涨",
    ];
    if FIRST_OR_UPGRADE_TOKENS
        .iter()
        .any(|tok| title.contains(tok))
    {
        return CatalystNovelty::FirstOrUpgrade;
    }
    const REITERATION_TOKENS: &[&str] = &["重申", "再次强调", "继续落实", "再次呼吁"];
    if REITERATION_TOKENS.iter().any(|tok| title.contains(tok)) {
        return CatalystNovelty::Reiteration;
    }
    CatalystNovelty::ConcreteProgress
}

/// Pure deterministic L1 four-stage classifier producing an auditable `NewsSignalProfile`.
///
/// Guarantees:
/// - `base_weight` is always strictly positive and finite (`>= 0.2`).
/// - Clarifications/regulatory notices/headwinds are tagged in `notice_flag` and kept at `T4`
///   baseline (`0.5`) rather than zeroed or negatively penalized.
/// - Digest/recap roundups are always capped at `Digest` (`0.2`) before T1/T2 matching.
pub fn classify_news_signal(
    title: &str,
    content: &str,
    raw_level: &str,
    _source: &str,
) -> NewsSignalProfile {
    let level = normalize_news_level(raw_level);
    let title_t = title.trim();
    let content_t = content.trim();
    let notice_flag = detect_notice_flag(title_t, content_t);

    // Stage 1a: Omnibus digest / recap roundup -> Digest (0.2), blocks T1/T2 spoofing.
    if is_digest_or_recap_title(title_t) {
        return NewsSignalProfile {
            authority_tier: AuthorityTier::Digest,
            horizon: CatalystHorizon::Pulse,
            novelty: CatalystNovelty::ConcreteProgress,
            notice_flag,
            base_weight: round6(AuthorityTier::Digest.weight()),
            provenance: SignalProvenance::RuleL1,
            rule_version: NEWS_SCORING_RULE_VERSION.into(),
            model_version: None,
            matched_subject: None,
            reason: Some("拼盘/综述/收评降权基线".into()),
        };
    }

    // Stage 1b: Notice flags (clarification / regulatory / external headwind) stay at T4 (0.5)
    // with explicit observational tag — zero hard-zeroing or negative subtraction.
    if notice_flag.is_any() {
        let reason = match notice_flag {
            NoticeFlag::Clarification => "澄清/非主营提示（保留关注基线并贴标）",
            NoticeFlag::RegulatoryRisk => "监管/减持/问询提示（保留关注基线并贴标）",
            NoticeFlag::ExternalHeadwind => "外部限制/下调提示（保留关注基线并贴标）",
            NoticeFlag::None => "",
        };
        return NewsSignalProfile {
            authority_tier: AuthorityTier::T4,
            horizon: CatalystHorizon::Pulse,
            novelty: CatalystNovelty::ConcreteProgress,
            notice_flag,
            base_weight: round6(AuthorityTier::T4.weight()),
            provenance: SignalProvenance::RuleL1,
            rule_version: NEWS_SCORING_RULE_VERSION.into(),
            model_version: None,
            matched_subject: None,
            reason: Some(reason.into()),
        };
    }

    // Stage 1c: Secondary commentary / research digest / interactive Q&A / intraday tick -> cap at T4 (0.5).
    if is_soft_wrapper_or_chatter(title_t, content_t, level) {
        return NewsSignalProfile {
            authority_tier: AuthorityTier::T4,
            horizon: CatalystHorizon::Pulse,
            novelty: CatalystNovelty::ConcreteProgress,
            notice_flag: NoticeFlag::None,
            base_weight: round6(AuthorityTier::T4.weight()),
            provenance: SignalProvenance::RuleL1,
            rule_version: NEWS_SCORING_RULE_VERSION.into(),
            model_version: None,
            matched_subject: None,
            reason: Some("研报转述/盘中异动/互动易软催化".into()),
        };
    }

    // Stage 2: Subject-slot authority extraction (T1 top-level / T2 ministry & state media).
    let subject = extract_subject_slot(title_t, content_t).unwrap_or("");
    let (mut tier, matched_subject, mut reason) =
        if let Some(pat) = match_t1_subject(subject, title_t) {
            (
                AuthorityTier::T1,
                Some(pat.to_string()),
                format!("T1顶层主体直发({pat})"),
            )
        } else if let Some(pat) = match_t2_subject(subject, title_t) {
            (
                AuthorityTier::T2,
                Some(pat.to_string()),
                format!("T2部委/央媒/国标({pat})"),
            )
        } else if let Some(fact) = match_t3_hard_fact(title_t, content_t) {
            (AuthorityTier::T3, None, format!("T3一手硬事实({fact})"))
        } else if level == "A" {
            // Authentic non-digest, non-soft, non-notice A-level breaking wire floors at T3.
            (AuthorityTier::T3, None, "原始A级突发重磅电报".to_string())
        } else {
            (AuthorityTier::T4, None, "常规快讯基线".to_string())
        };

    // Stage 3: Downgrade ceremonial/forum remarks by one tier so routine speeches don't tie with policy rollouts.
    if tier.is_policy_backing_eligible() && is_weak_ceremonial_action(title_t) {
        tier = tier.downgrade_one();
        reason.push_str("·礼节性表态降一档");
    }

    // Stage 4: Horizon & novelty multipliers (upward boost only; authentic A-level gets x1.2 on T1..=T3).
    let horizon = classify_horizon(tier, title_t);
    let novelty = classify_novelty(tier, title_t);
    let level_a_boost = if level == "A" && tier >= AuthorityTier::T3 {
        1.2
    } else {
        1.0
    };
    let base_weight = round6(tier.weight() * novelty.multiplier() * level_a_boost);

    NewsSignalProfile {
        authority_tier: tier,
        horizon,
        novelty,
        notice_flag: NoticeFlag::None,
        base_weight,
        provenance: SignalProvenance::RuleL1,
        rule_version: NEWS_SCORING_RULE_VERSION.into(),
        model_version: None,
        matched_subject,
        reason: Some(reason),
    }
}

/// Compute single-board effective news weight with hit-board dilution (`1 / sqrt(hit_boards)`).
pub fn effective_board_news_weight(
    base_weight: f64,
    match_confidence: f64,
    hit_boards: usize,
) -> f64 {
    if !base_weight.is_finite() || base_weight <= 0.0 {
        return 0.0;
    }
    let conf = if match_confidence.is_finite() {
        match_confidence.clamp(0.5, 1.0)
    } else {
        1.0
    };
    let denom = (hit_boards.max(1) as f64).sqrt();
    round6((base_weight * conf) / denom)
}

/// Diminishing-return aggregation (`sum_k w_(k) / k^0.6`) over descending positive weights,
/// preventing a 10-wire burst from one single event from linearly drowning out other themes.
pub fn diminishing_weighted_sum(weights: &[f64]) -> f64 {
    let mut vals: Vec<f64> = weights
        .iter()
        .copied()
        .filter(|v| v.is_finite() && *v > 0.0)
        .collect();
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| b.total_cmp(a));
    let sum: f64 = vals
        .into_iter()
        .enumerate()
        .map(|(idx, w)| w / ((idx + 1) as f64).powf(0.6))
        .sum();
    round6(sum)
}

/// Exponential half-life decay for cross-day T1/T2 structural policy backing (`half_life = 5` trading days).
pub fn policy_backing_decayed_weight(effective_weight: f64, trading_days_ago: usize) -> f64 {
    if !effective_weight.is_finite()
        || effective_weight <= 0.0
        || trading_days_ago == 0
        || trading_days_ago > POLICY_BACKING_LOOKBACK_DAYS
    {
        return 0.0;
    }
    let decay = 0.5_f64.powf((trading_days_ago as f64) / POLICY_BACKING_HALF_LIFE_DAYS);
    round6(effective_weight * decay)
}

/// Gate L2 async LLM refinement to ~15%–20% high-value / boundary wires (A/B level, L1 T1/T2
/// policy review, or substantive evening wires), always skipping omnibus digests.
pub fn should_run_l2_signal_extraction(
    l1: &NewsSignalProfile,
    raw_level: &str,
    published_at: DateTime<Utc>,
    title: &str,
    content_len: usize,
) -> bool {
    if l1.authority_tier == AuthorityTier::Digest || title.trim().chars().count() < 6 {
        return false;
    }
    let level = normalize_news_level(raw_level);
    if matches!(level, "A" | "B") {
        return true;
    }
    if l1.authority_tier.is_policy_backing_eligible() {
        return true;
    }
    let sh = published_at.with_timezone(&chrono_tz::Asia::Shanghai);
    sh.hour() >= 15 && content_len >= 40 && l1.authority_tier >= AuthorityTier::T3
}

/// Deterministic PIT-safe 30-day similarity novelty check using `knowledge-platform`'s `news`
/// corpus (zero LLM cost). Downgrades high-similarity repeats (`<= 30d`, `rerank >= 2.5` or
/// `vector_similarity >= 0.86`) to `Reiteration (0.5x)` without zeroing.
pub fn apply_historical_novelty_check(
    profile: &mut NewsSignalProfile,
    similar_hits: &[SimilarNewsHit],
    published_at: DateTime<Utc>,
    raw_level: &str,
) {
    if profile.authority_tier < AuthorityTier::T3
        || profile.novelty == CatalystNovelty::FirstOrUpgrade
    {
        return;
    }
    let lookback_start = published_at - Duration::days(30);
    let min_gap = published_at - Duration::hours(18);
    let has_recent_repeat = similar_hits.iter().any(|h| {
        let in_window = h
            .published_at
            .is_some_and(|dt| dt >= lookback_start && dt <= min_gap);
        let high_sim = h.rerank_score.is_some_and(|s| s >= 2.5)
            || h.vector_similarity.is_some_and(|s| s >= 0.86);
        in_window && high_sim
    });
    if has_recent_repeat {
        profile.novelty = CatalystNovelty::Reiteration;
        let level = normalize_news_level(raw_level);
        let level_a_boost = if level == "A" && profile.authority_tier >= AuthorityTier::T3 {
            1.2
        } else {
            1.0
        };
        profile.base_weight =
            round6(profile.authority_tier.weight() * profile.novelty.multiplier() * level_a_boost);
        let suffix = "·近30日高相似重申";
        match profile.reason.as_mut() {
            Some(r) if !r.contains(suffix) => r.push_str(suffix),
            None => profile.reason = Some("近30日高相似重申".into()),
            _ => {}
        }
    }
}

/// Merge and validate an L2 structured extraction payload from `knowledge-platform`'s
/// `POST /v2/extract` with L1 safety invariants (never zero/negative, never promotes an
/// omnibus digest above `Digest`, preserves explicit clarification/regulatory badges).
pub fn merge_l2_signal_profile(
    l1: &NewsSignalProfile,
    l2_data: &Value,
    raw_level: &str,
    model_version: &str,
) -> Option<NewsSignalProfile> {
    let obj = l2_data.as_object()?;
    let parsed_tier = match obj.get("authority_tier")?.as_str()? {
        "T1" => AuthorityTier::T1,
        "T2" => AuthorityTier::T2,
        "T3" => AuthorityTier::T3,
        "T4" => AuthorityTier::T4,
        "Digest" => AuthorityTier::Digest,
        _ => return None,
    };
    let parsed_horizon = match obj.get("horizon")?.as_str()? {
        "pulse" => CatalystHorizon::Pulse,
        "structural" => CatalystHorizon::Structural,
        "mixed" => CatalystHorizon::Mixed,
        _ => return None,
    };
    let parsed_novelty = match obj.get("novelty")?.as_str()? {
        "first_or_upgrade" => CatalystNovelty::FirstOrUpgrade,
        "concrete_progress" => CatalystNovelty::ConcreteProgress,
        "reiteration" => CatalystNovelty::Reiteration,
        _ => return None,
    };
    let parsed_notice = match obj.get("notice_flag")?.as_str()? {
        "none" => NoticeFlag::None,
        "clarification" => NoticeFlag::Clarification,
        "regulatory_risk" => NoticeFlag::RegulatoryRisk,
        "external_headwind" => NoticeFlag::ExternalHeadwind,
        _ => return None,
    };
    let reason = obj
        .get("reason")
        .and_then(Value::as_str)
        .map(|s| s.trim().chars().take(64).collect::<String>())
        .filter(|s| !s.is_empty());

    // Guardrail 1: Omnibus digests never get promoted above Digest.
    let final_tier = if l1.authority_tier == AuthorityTier::Digest {
        AuthorityTier::Digest
    } else {
        parsed_tier
    };
    // Guardrail 2: Preserve explicit factual notice badges detected deterministically by L1.
    let final_notice = if parsed_notice.is_any() {
        parsed_notice
    } else {
        l1.notice_flag
    };
    // Guardrail 3: Clarifications / notices stay at T4 baseline (0.5), never zero or negative.
    let final_tier = if final_notice.is_any() && final_tier > AuthorityTier::T4 {
        AuthorityTier::T4
    } else {
        final_tier
    };

    let level = normalize_news_level(raw_level);
    let level_a_boost = if level == "A" && final_tier >= AuthorityTier::T3 {
        1.2
    } else {
        1.0
    };
    let base_weight = round6(final_tier.weight() * parsed_novelty.multiplier() * level_a_boost);

    Some(NewsSignalProfile {
        authority_tier: final_tier,
        horizon: parsed_horizon,
        novelty: parsed_novelty,
        notice_flag: final_notice,
        base_weight,
        provenance: SignalProvenance::LlmL2,
        rule_version: L2_EXTRACT_TASK_ID.into(),
        model_version: Some(model_version.trim().to_string()),
        matched_subject: l1.matched_subject.clone(),
        reason: reason.or_else(|| l1.reason.clone()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_20261210_headlines_classify_into_expected_authority_tiers() {
        // T1: Central Economic Work Conference
        let ce = classify_news_signal(
            "中央经济工作会议：提高劳动报酬和居民收入“两个比重”",
            "",
            "B",
            "cls",
        );
        assert_eq!(ce.authority_tier, AuthorityTier::T1);
        assert_eq!(ce.horizon, CatalystHorizon::Structural);
        assert_eq!(ce.novelty, CatalystNovelty::FirstOrUpgrade);
        assert_eq!(ce.notice_flag, NoticeFlag::None);
        assert!((ce.base_weight - 6.25).abs() < 1e-6);

        // Digest: CCTV Xinwen Lianbo 15-item omnibus MUST NOT spoof T2
        let digest = classify_news_signal("12月10日周四《新闻联播》要闻15条", "", "B", "cls");
        assert_eq!(digest.authority_tier, AuthorityTier::Digest);
        assert!((digest.base_weight - 0.2).abs() < 1e-6);

        // Digest: US pre-market roundup
        let us_digest = classify_news_signal(
            "美股盘前要闻一览：SpaceX 500亿美元数据中心项目获许可；博通称定制芯片正快速抢占GPU的市场份额",
            "",
            "B",
            "cls",
        );
        assert_eq!(us_digest.authority_tier, AuthorityTier::Digest);
        assert!((us_digest.base_weight - 0.2).abs() < 1e-6);

        // Soft wrapper citing Politburo MUST stay capped at T4 (no T1 spoofing)
        let soft_pol = classify_news_signal(
            "【风口研报·洞察】政治局会议定调努力稳住房地产市场",
            "",
            "C",
            "cls",
        );
        assert_eq!(soft_pol.authority_tier, AuthorityTier::T4);
        assert!((soft_pol.base_weight - 0.5).abs() < 1e-6);

        // T2: National standard kickoff for solid-state batteries
        let gb = classify_news_signal(
            "固态锂电池安全技术规范国标启动会召开 宁德时代、比亚迪等参会 测试标准成焦点",
            "",
            "B",
            "cls",
        );
        assert_eq!(gb.authority_tier, AuthorityTier::T2);
        assert_eq!(gb.horizon, CatalystHorizon::Mixed);
        assert_eq!(gb.novelty, CatalystNovelty::FirstOrUpgrade);
        assert!((gb.base_weight - 3.75).abs() < 1e-6);

        // T2: Ministry policy
        let miit = classify_news_signal(
            "工信部：要加快建设全球领先的信息基础设施体系 推进卫星互联网与地面网络等深度融合",
            "",
            "B",
            "cls",
        );
        assert_eq!(miit.authority_tier, AuthorityTier::T2);
        assert_eq!(miit.horizon, CatalystHorizon::Structural);

        // T3: Concrete corporate contract / M&A / DeepSeek IPO
        let order = classify_news_signal(
            "特锐德：签订5.5亿至5.8亿元算力中心电力模块采购合同",
            "",
            "B",
            "cls",
        );
        assert_eq!(order.authority_tier, AuthorityTier::T3);
        assert!((order.base_weight - 1.8).abs() < 1e-6);

        let ipo = classify_news_signal(
            "DeepSeek计划在明年2月初前提交IPO文件 估值约2500亿美元",
            "",
            "B",
            "cls",
        );
        assert_eq!(ipo.authority_tier, AuthorityTier::T3);
        assert_eq!(ipo.novelty, CatalystNovelty::FirstOrUpgrade);
        assert!((ipo.base_weight - 2.25).abs() < 1e-6);

        let ma = classify_news_signal(
            "珂玛科技：筹划购买沈阳晶润半导体控制权 股票停牌",
            "",
            "B",
            "cls",
        );
        assert_eq!(ma.authority_tier, AuthorityTier::T3);

        // Clarifications keep T4 positive baseline (0.5) + observational Clarification flag
        let clar1 = classify_news_signal(
            "3连板银宝山新：飞机制造业务非公司主营业务 相关订单金额极小",
            "",
            "B",
            "cls",
        );
        assert_eq!(clar1.authority_tier, AuthorityTier::T4);
        assert_eq!(clar1.notice_flag, NoticeFlag::Clarification);
        assert!((clar1.base_weight - 0.5).abs() < 1e-6);

        let clar2 = classify_news_signal(
            "2连板设计总院：量子科技与主营业务无直接关联",
            "",
            "C",
            "cls",
        );
        assert_eq!(clar2.authority_tier, AuthorityTier::T4);
        assert_eq!(clar2.notice_flag, NoticeFlag::Clarification);
        assert!((clar2.base_weight - 0.5).abs() < 1e-6);
    }

    #[test]
    fn authentic_level_a_gets_boost_but_digest_does_not() {
        let a_t1 = classify_news_signal(
            "国务院常务会议：部署进一步促进消费扩容提质政策举措",
            "",
            "A",
            "cls",
        );
        assert_eq!(a_t1.authority_tier, AuthorityTier::T1);
        assert!((a_t1.base_weight - 6.0).abs() < 1e-6);

        let a_digest = classify_news_signal("盘前必读：今日要闻10条", "", "A", "cls");
        assert_eq!(a_digest.authority_tier, AuthorityTier::Digest);
        assert!((a_digest.base_weight - 0.2).abs() < 1e-6);
    }

    #[test]
    fn diminishing_sum_and_policy_backing_decay_behave_monotonically() {
        // Single T1 headline (5.0) strictly outweighs three T4/digest wires (0.5 + 0.5 + 0.2).
        let t1_sum = diminishing_weighted_sum(&[5.0]);
        let noise_sum = diminishing_weighted_sum(&[0.5, 0.5, 0.2]);
        assert!(t1_sum > noise_sum * 4.0);

        // Two identical wires yield less than 2x (1 + 1/2^0.6 ≈ 1.6598).
        let pair = diminishing_weighted_sum(&[3.0, 3.0]);
        assert!(pair > 4.9 && pair < 5.05);

        // Half-life = 5 trading days: D+5 decays to exact half, D+11 expires to 0.
        let d5 = policy_backing_decayed_weight(5.0, 5);
        assert!((d5 - 2.5).abs() < 1e-5);
        assert_eq!(policy_backing_decayed_weight(5.0, 0), 0.0);
        assert_eq!(policy_backing_decayed_weight(5.0, 11), 0.0);
    }

    #[test]
    fn l2_gating_historical_novelty_and_merge_guardrails_work() {
        use chrono::TimeZone;
        let eve = chrono_tz::Asia::Shanghai
            .with_ymd_and_hms(2026, 12, 10, 19, 0, 0)
            .single()
            .unwrap()
            .with_timezone(&Utc);

        let dig = classify_news_signal("12月10日周四《新闻联播》要闻15条", "", "B", "cls");
        assert!(!should_run_l2_signal_extraction(
            &dig,
            "B",
            eve,
            "12月10日周四《新闻联播》要闻15条",
            120
        ));

        let mut pol = classify_news_signal(
            "工信部：加快建设卫星互联网基础设施体系",
            "具体推进措施发布",
            "B",
            "cls",
        );
        assert!(should_run_l2_signal_extraction(
            &pol,
            "B",
            eve,
            "工信部：加快建设卫星互联网基础设施体系",
            80
        ));
        assert_eq!(pol.novelty, CatalystNovelty::ConcreteProgress);
        assert!((pol.base_weight - 3.0).abs() < 1e-6);

        // 30-day PIT high-similarity repeat downgrades to Reiteration (0.5x = 1.5), NOT zero
        let sim = vec![SimilarNewsHit {
            public_id: "hist_1".into(),
            published_at: Some(eve - Duration::days(7)),
            title: "工信部：加快建设卫星互联网基础设施体系".into(),
            snippet: String::new(),
            rerank_score: Some(3.1),
            fusion_score: None,
            vector_similarity: Some(0.92),
        }];
        apply_historical_novelty_check(&mut pol, &sim, eve, "B");
        assert_eq!(pol.novelty, CatalystNovelty::Reiteration);
        assert!((pol.base_weight - 1.5).abs() < 1e-6);

        // L2 merge preserves positive baseline & deterministic clarification notice guardrail
        let clar_l1 = classify_news_signal(
            "2连板设计总院：量子科技与主营业务无直接关联",
            "",
            "C",
            "cls",
        );
        let merged = merge_l2_signal_profile(
            &clar_l1,
            &json!({
                "authority_tier": "T2",
                "horizon": "pulse",
                "novelty": "concrete_progress",
                "notice_flag": "none",
                "reason": "公司澄清公告"
            }),
            "C",
            "deepseek-flash",
        )
        .unwrap();
        assert_eq!(merged.notice_flag, NoticeFlag::Clarification);
        assert_eq!(merged.authority_tier, AuthorityTier::T4);
        assert!((merged.base_weight - 0.5).abs() < 1e-6);
        assert_eq!(merged.provenance, SignalProvenance::LlmL2);
        assert_eq!(merged.model_version.as_deref(), Some("deepseek-flash"));

        // Foreign central banks must NOT be elevated to China T2 ministry policy.
        let ecb = classify_news_signal("欧洲央行：维持三大关键利率不变", "", "B", "cls");
        assert_ne!(ecb.authority_tier, AuthorityTier::T2);
        let boj = classify_news_signal("日本央行宣布上调政策利率25个基点", "", "B", "cls");
        assert_ne!(boj.authority_tier, AuthorityTier::T2);

        // Negated reduction announcements must NOT trigger RegulatoryRisk.
        let cancel_red =
            classify_news_signal("某公司：控股股东决定提前终止减持计划", "", "B", "cls");
        assert_ne!(cancel_red.notice_flag, NoticeFlag::RegulatoryRisk);

        // Body-only mention of "暂未形成营收" must NOT downgrade the whole industry news to Clarification.
        let body_note = classify_news_signal(
            "工信部：加快推进新型储能产业高质量发展",
            "部分早期技术路线暂未形成营收，但规模化方向明确。",
            "B",
            "cls",
        );
        assert_eq!(body_note.authority_tier, AuthorityTier::T2);
        assert_eq!(body_note.notice_flag, NoticeFlag::None);
    }
}
