//! Historical News x K-Line Event Study Domain Engine.
//! Strictly point-in-time: separates pre-open, intraday, after-close and weekend news,
//! preserves all silent/failed news samples without survivorship bias, never fills missing
//! bars with zero, computes full T-5..T+10 K-line & excess-return trajectories, and
//! feeds both M4 out-of-sample validation and M5 daily snapshots.
use super::{
    error::{DomainError, Result},
    m4_splits::{BaselineId, ResearchSampleInput, SplitProtocol, TargetKindM4, TargetSpec},
    m4_validation::ExperimentRunRequest,
    m5_snapshot::{
        DailySnapshot, DataQuality, MarketSummary, SecurityAttributionEntry, SecurityPriceSnapshot,
        SecurityThemeLink, SnapshotStatus, ThemeSummaryEntry, UNVALIDATED_DISCLOSURE,
    },
    policy::content_hash,
    time::Mode,
};
use chrono::{DateTime, NaiveDate, NaiveTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use uuid::Uuid;

pub const EVENT_STUDY_VERSION: &str = "dx-event-study-v1";
pub const MAX_STOCKS_PER_ARTICLE_CATALYST: usize = 12;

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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SourceArticleRow {
    pub public_id: String,
    pub source: String,
    pub published_at: DateTime<Utc>,
    pub title: String,
    pub content: String,
    pub source_url: Option<String>,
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
pub enum TimingBucket {
    /// Trading day 00:00..09:30 Shanghai: effective T0 is same day open.
    PreOpen,
    /// Trading day 09:30..15:00 Shanghai: T0 already reacts intraday; post-close enters at T+1.
    Intraday,
    /// Trading day >=15:00 Shanghai: T-1 is publication day; T0 is NEXT trading day open.
    AfterCloseNextDay,
    /// Weekend/holiday: T-1 is last prior trading day; T0 is NEXT trading day open.
    WeekendHoliday,
}

impl TimingBucket {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PreOpen => "pre_open",
            Self::Intraday => "intraday",
            Self::AfterCloseNextDay => "after_close_next_day",
            Self::WeekendHoliday => "weekend_holiday",
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::PreOpen => "开盘前消息 (00:00-09:30)",
            Self::Intraday => "盘中实时消息 (09:30-15:00)",
            Self::AfterCloseNextDay => "收盘后消息 (15:00后→次日首反)",
            Self::WeekendHoliday => "休市/周末消息 (→节后首反)",
        }
    }

    pub fn known_before_t0_open(self) -> bool {
        !matches!(self, Self::Intraday)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudyEventKind {
    ClarificationRisk,
    MarketRecap,
    MaRestructuring,
    OrderContract,
    Earnings,
    CapacityProduct,
    PolicyRegulation,
    GeneralCatalyst,
}

impl StudyEventKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ClarificationRisk => "clarification_risk",
            Self::MarketRecap => "market_recap",
            Self::MaRestructuring => "ma_restructuring",
            Self::OrderContract => "order_contract",
            Self::Earnings => "earnings",
            Self::CapacityProduct => "capacity_product",
            Self::PolicyRegulation => "policy_regulation",
            Self::GeneralCatalyst => "general_catalyst",
        }
    }

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::ClarificationRisk => "澄清/风险/减持警示",
            Self::MarketRecap => "事后复盘/龙虎榜/异动公告",
            Self::MaRestructuring => "并购/重组/股权变动",
            Self::OrderContract => "中标/订单/合同合作",
            Self::Earnings => "业绩预告/财报营收",
            Self::CapacityProduct => "扩产/投产/新品获批",
            Self::PolicyRegulation => "政策/行业监管",
            Self::GeneralCatalyst => "常规公司/行业快讯",
        }
    }

    pub fn priority(self) -> u8 {
        match self {
            Self::ClarificationRisk => 1,
            Self::MarketRecap => 2,
            Self::MaRestructuring => 3,
            Self::OrderContract => 4,
            Self::Earnings => 5,
            Self::CapacityProduct => 6,
            Self::PolicyRegulation => 7,
            Self::GeneralCatalyst => 8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutcomeTag {
    SustainedRally,
    FadeTrap,
    SilentNoReaction,
    ClarificationDrop,
    MixedOrMild,
}

impl OutcomeTag {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SustainedRally => "sustained_rally",
            Self::FadeTrap => "fade_trap",
            Self::SilentNoReaction => "silent_no_reaction",
            Self::ClarificationDrop => "clarification_drop",
            Self::MixedOrMild => "mixed_or_mild",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KlineWindowBar {
    pub rel_day: i32,
    pub session_date: NaiveDate,
    pub open: Option<f64>,
    pub high: Option<f64>,
    pub low: Option<f64>,
    pub close: Option<f64>,
    pub volume: i64,
    pub amount: Option<f64>,
    pub daily_ret: Option<f64>,
    pub market_ret: Option<f64>,
    pub excess_ret: Option<f64>,
    pub cum_excess_from_t_minus_1: Option<f64>,
    pub amount_ratio: Option<f64>,
    pub traded: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventStudyCase {
    pub case_key: String,
    pub effective_session: NaiveDate,
    pub published_date: NaiveDate,
    pub published_at: DateTime<Utc>,
    pub published_at_shanghai: String,
    pub timing_bucket: TimingBucket,
    pub security_id: String,
    pub security_name: String,
    pub exchange: String,
    pub industry: String,
    pub event_kind: StudyEventKind,
    pub outcome_tag: OutcomeTag,
    pub article_count: usize,
    pub article_stock_count: usize,
    pub has_numeric_fact: bool,
    pub matched_by: String,
    pub anchor_public_id: String,
    pub title: String,
    pub content_excerpt: String,
    pub extra_titles: Vec<String>,
    pub pre_ret_3d: Option<f64>,
    pub pre_ret_5d: Option<f64>,
    pub pre_vol_ratio: Option<f64>,
    pub t0_gap_ret: Option<f64>,
    pub t0_intraday_body: Option<f64>,
    pub t0_ret: Option<f64>,
    pub t0_excess_ret: Option<f64>,
    pub t0_amount_ratio: Option<f64>,
    pub fwd_1d_ret: Option<f64>,
    pub fwd_1d_excess: Option<f64>,
    pub fwd_3d_ret: Option<f64>,
    pub fwd_3d_excess: Option<f64>,
    pub fwd_5d_ret: Option<f64>,
    pub fwd_5d_excess: Option<f64>,
    pub fwd_10d_ret: Option<f64>,
    pub fwd_10d_excess: Option<f64>,
    pub t0_open_to_t5_excess: Option<f64>,
    pub industry_news_breadth: usize,
    pub industry_anomaly_breadth: usize,
    pub industry_streak_days: usize,
    pub kline_window: Vec<KlineWindowBar>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventCurvePoint {
    pub rel_day: i32,
    pub count: usize,
    pub mean_cum_excess: f64,
    pub median_cum_excess: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SliceStatRow {
    pub dimension: String,
    pub bucket_key: String,
    pub label: String,
    pub count: usize,
    pub pct_of_total: f64,
    pub t0_mean_excess: Option<f64>,
    pub t0_median_excess: Option<f64>,
    pub t0_gap_mean: Option<f64>,
    pub t0_intraday_body_mean: Option<f64>,
    pub fwd_1d_mean_excess: Option<f64>,
    pub fwd_3d_mean_excess: Option<f64>,
    pub fwd_5d_mean_excess: Option<f64>,
    pub fwd_10d_mean_excess: Option<f64>,
    pub t0_open_to_t5_mean_excess: Option<f64>,
    pub fwd_5d_hit_rate: Option<f64>,
    pub sustained_rally_rate: f64,
    pub fade_trap_rate: f64,
    pub silent_rate: f64,
    pub curve: Vec<EventCurvePoint>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TopIndustryThemeStat {
    pub industry: String,
    pub case_count: usize,
    pub active_days: usize,
    pub t0_mean_excess: Option<f64>,
    pub fwd_5d_mean_excess: Option<f64>,
    pub sustained_rally_rate: f64,
    pub fade_trap_rate: f64,
    pub silent_rate: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventStudySummary {
    pub study_key: String,
    pub version: String,
    pub from_date: NaiveDate,
    pub to_date: NaiveDate,
    pub trading_days: usize,
    pub total_articles_scanned: usize,
    pub articles_matched_any_stock: usize,
    pub broad_roundup_articles_skipped: usize,
    pub total_cases: usize,
    pub outcome_counts: BTreeMap<String, usize>,
    pub overall_stats: SliceStatRow,
    pub by_timing: Vec<SliceStatRow>,
    pub by_event_kind: Vec<SliceStatRow>,
    pub by_pre_runup: Vec<SliceStatRow>,
    pub by_t0_reaction: Vec<SliceStatRow>,
    pub by_theme_breadth: Vec<SliceStatRow>,
    pub by_industry_streak: Vec<SliceStatRow>,
    pub top_industries: Vec<TopIndustryThemeStat>,
    pub experiment_id: Option<Uuid>,
    pub disclosures: Vec<String>,
    pub findings_bullets: Vec<String>,
    pub generated_at: DateTime<Utc>,
}

pub struct EventStudyBuildOutput {
    pub summary: EventStudySummary,
    pub cases: Vec<EventStudyCase>,
    pub experiment_request: ExperimentRunRequest,
    pub daily_snapshots: Vec<DailySnapshot>,
}

type PrefixPatterns = HashMap<(char, char), Vec<(Vec<char>, usize)>>;
type CaseFilterSpec<'a> = (&'a str, &'a str, fn(&EventStudyCase) -> bool);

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
            // Strip leading *ST/ST ONLY if remaining base name is >= 3 chars to avoid false positives.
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
        // Sort longest name first per 2-char bucket so longest match always wins.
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
            // Check 6-digit code run bounded by non-digits.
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

        // 1. Generic noun stock names (e.g. 机器人 / 农产品 / 太阳能 / 太平洋 / 新产业)
        // must appear as an explicit corporate subject (e.g. "机器人：..." or "机器人公告")
        // rather than inside industry phrases like "人形机器人" / "太阳能发电".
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

        // 2. Broker / bank names cited as research-report commentators ("中信证券研报指出...")
        // are NOT catalysts for the brokerage's own stock.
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

pub fn align_news_session(
    published_at: DateTime<Utc>,
    open_days: &[NaiveDate],
) -> Option<(NaiveDate, NaiveDate, TimingBucket, String)> {
    let sh = published_at.with_timezone(&chrono_tz::Asia::Shanghai);
    let pub_date = sh.date_naive();
    let pub_time = sh.time();
    let formatted = sh.format("%Y-%m-%d %H:%M:%S").to_string();
    let market_open = NaiveTime::from_hms_opt(9, 30, 0).expect("valid");
    let market_close = NaiveTime::from_hms_opt(15, 0, 0).expect("valid");

    match open_days.binary_search(&pub_date) {
        Ok(pos) => {
            if pub_time < market_open {
                Some((open_days[pos], pub_date, TimingBucket::PreOpen, formatted))
            } else if pub_time < market_close {
                Some((open_days[pos], pub_date, TimingBucket::Intraday, formatted))
            } else {
                open_days
                    .get(pos + 1)
                    .map(|&next_d| (next_d, pub_date, TimingBucket::AfterCloseNextDay, formatted))
            }
        }
        Err(insert_pos) => open_days
            .get(insert_pos)
            .map(|&next_d| (next_d, pub_date, TimingBucket::WeekendHoliday, formatted)),
    }
}

pub fn classify_article(title: &str, content: &str) -> (StudyEventKind, bool) {
    let combined = format!("{title}\n{}", content.chars().take(600).collect::<String>());
    let has_any = |terms: &[&str]| terms.iter().any(|t| combined.contains(t));

    let kind = if has_any(&[
        "澄清",
        "否认",
        "不存在",
        "不涉及",
        "风险提示",
        "异常波动风险",
        "立案调查",
        "警示函",
        "问询函",
        "退市风险",
        "拟减持",
        "减持股份",
    ]) {
        StudyEventKind::ClarificationRisk
    } else if has_any(&[
        "龙虎榜",
        "涨停复盘",
        "涨停分析",
        "涨停板",
        "交易异常波动",
        "股价异动",
        "大宗交易",
        "连板",
        "午评",
        "收评",
        "资金流向",
    ]) {
        StudyEventKind::MarketRecap
    } else if has_any(&[
        "收购",
        "并购",
        "重大资产重组",
        "资产重组",
        "股权转让",
        "控股权",
        "控制权变更",
        "拟购买",
        "借壳",
    ]) {
        StudyEventKind::MaRestructuring
    } else if has_any(&[
        "中标",
        "签订",
        "签署",
        "合同",
        "订单",
        "战略合作",
        "框架协议",
        "定点通知",
        "供货协议",
    ]) {
        StudyEventKind::OrderContract
    } else if has_any(&[
        "净利润",
        "业绩预告",
        "业绩快报",
        "同比预增",
        "同比增长",
        "同比扭亏",
        "同比下降",
        "同比预减",
        "营业收入",
        "营收",
    ]) {
        StudyEventKind::Earnings
    } else if has_any(&[
        "投产",
        "扩产",
        "产能",
        "发布新产品",
        "新品发布",
        "量产",
        "获批",
        "临床试验",
        "注册证",
        "新产品",
    ]) {
        StudyEventKind::CapacityProduct
    } else if has_any(&[
        "国务院",
        "工信部",
        "发改委",
        "财政部",
        "证监会",
        "央行",
        "印发",
        "征求意见",
        "补贴政策",
        "监管",
        "指导意见",
    ]) {
        StudyEventKind::PolicyRegulation
    } else {
        StudyEventKind::GeneralCatalyst
    };

    // Detect explicit quantitative numeric disclosure (亿元/万元/%/倍/GW/万吨).
    let has_numeric = has_numeric_disclosure(&combined);
    (kind, has_numeric)
}

fn has_numeric_disclosure(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for i in 0..chars.len() {
        if chars[i].is_ascii_digit() {
            let mut j = i;
            while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '.') {
                j += 1;
            }
            let tail: String = chars[j..chars.len().min(j + 3)].iter().collect();
            if tail.starts_with('%')
                || tail.starts_with('％')
                || tail.starts_with("亿元")
                || tail.starts_with("万元")
                || tail.starts_with("亿")
                || tail.starts_with("万")
                || tail.starts_with("倍")
                || tail.starts_with("GW")
            {
                return true;
            }
        }
    }
    false
}

fn finite_median(vals: &[f64]) -> Option<f64> {
    let mut v: Vec<f64> = vals.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let m = v.len();
    Some(if m % 2 == 1 {
        v[m / 2]
    } else {
        0.5 * (v[m / 2 - 1] + v[m / 2])
    })
}

fn finite_mean(vals: &[f64]) -> Option<f64> {
    let mut sum = 0.0;
    let mut cnt = 0usize;
    for &x in vals {
        if x.is_finite() {
            sum += x;
            cnt += 1;
        }
    }
    if cnt == 0 {
        None
    } else {
        Some(sum / (cnt as f64))
    }
}

fn post_close_as_of(day: NaiveDate) -> DateTime<Utc> {
    chrono_tz::Asia::Shanghai
        .from_local_datetime(&day.and_hms_opt(16, 0, 0).expect("valid time"))
        .single()
        .expect("modern Shanghai date")
        .with_timezone(&Utc)
}

fn round6(v: f64) -> f64 {
    if !v.is_finite() {
        0.0
    } else {
        (v * 1_000_000.0).round() / 1_000_000.0
    }
}

fn round_opt(v: Option<f64>) -> Option<f64> {
    v.filter(|x| x.is_finite()).map(round6)
}

#[derive(Clone)]
struct PendingStockDayEvent {
    earliest_pub: DateTime<Utc>,
    published_date: NaiveDate,
    published_at_shanghai: String,
    timing_bucket: TimingBucket,
    event_kind: StudyEventKind,
    article_count: usize,
    min_article_stock_count: usize,
    has_numeric_fact: bool,
    matched_by: &'static str,
    anchor_public_id: String,
    title: String,
    content_excerpt: String,
    extra_titles: Vec<String>,
}

/// Core pure builder for full-year News x K-Line Event Study.
#[allow(clippy::too_many_arguments)]
pub fn build_event_study(
    study_key: &str,
    from_date: NaiveDate,
    to_date: NaiveDate,
    open_days: &[NaiveDate],
    securities: Vec<SecurityMeta>,
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
    articles: &[SourceArticleRow],
    now: DateTime<Utc>,
) -> Result<EventStudyBuildOutput> {
    if open_days.is_empty() || from_date > to_date {
        return Err(DomainError::invalid(
            "event_study",
            "valid open_days and from_date <= to_date required",
        ));
    }

    let day_index: HashMap<NaiveDate, usize> =
        open_days.iter().enumerate().map(|(i, &d)| (d, i)).collect();
    let entity_index = EntityIndex::build(securities);

    // 1. Precompute daily market cross-sectional median return for every open day.
    let n_days = open_days.len();
    let mut day_returns_pool: Vec<Vec<f64>> = vec![Vec::new(); n_days];
    let mut day_traded_count: Vec<usize> = vec![0; n_days];
    for bars in bars_by_sec.values() {
        for (i, &d) in open_days.iter().enumerate() {
            let Some(cur) = bars.get(&d) else {
                continue;
            };
            if !cur.is_traded() {
                continue;
            }
            day_traded_count[i] += 1;
            if i == 0 {
                continue;
            }
            if let Some(prev) = bars.get(&open_days[i - 1])
                && let (Some(c1), Some(c0)) = (cur.adj_close(), prev.adj_close())
            {
                let r = (c1 / c0) - 1.0;
                if r.is_finite() && r > -0.5 && r < 2.0 {
                    day_returns_pool[i].push(r);
                }
            }
        }
    }
    let mkt_med_ret: Vec<Option<f64>> = day_returns_pool
        .iter()
        .map(|pool| finite_median(pool))
        .collect();

    // Helper closures for exact adjusted return and excess return between day indices a -> b.
    let mkt_cum_ret = |a: usize, b: usize| -> Option<f64> {
        if a >= b || b >= n_days {
            return None;
        }
        let mut prod = 1.0;
        for &r_opt in &mkt_med_ret[(a + 1)..=b] {
            let r = r_opt?;
            prod *= 1.0 + r;
        }
        Some(prod - 1.0)
    };

    let amount_ratio_at = |bars: &HashMap<NaiveDate, CompactDailyBar>, idx: usize| -> Option<f64> {
        let cur = bars.get(&open_days[idx])?;
        if !cur.amount.is_finite() || cur.amount <= 0.0 || !cur.is_traded() {
            return None;
        }
        let start = idx.saturating_sub(20);
        let mut hist = Vec::with_capacity(20);
        for &d in &open_days[start..idx] {
            if let Some(b) = bars.get(&d)
                && b.is_traded()
                && b.amount.is_finite()
                && b.amount > 0.0
            {
                hist.push(b.amount);
            }
        }
        if hist.len() < 10 {
            return None;
        }
        let med = finite_median(&hist)?;
        if med > 0.0 {
            Some(cur.amount / med)
        } else {
            None
        }
    };

    // 2. Scan all articles strictly in PIT order, match entities, consolidate per (effective_session, security).
    let mut pending: BTreeMap<(NaiveDate, usize), PendingStockDayEvent> = BTreeMap::new();
    let mut articles_matched_any_stock = 0usize;
    let mut broad_roundup_articles_skipped = 0usize;
    let mut daily_total_news: HashMap<NaiveDate, usize> = HashMap::new();

    for art in articles {
        let Some((eff_session, pub_date, timing, pub_sh)) =
            align_news_session(art.published_at, open_days)
        else {
            continue;
        };
        if eff_session < from_date || eff_session > to_date {
            continue;
        }
        *daily_total_news.entry(eff_session).or_insert(0) += 1;
        let combined = format!("{}\n{}", art.title, art.content);
        let matched = entity_index.match_text(&combined, eff_session);
        if matched.is_empty() {
            continue;
        }
        articles_matched_any_stock += 1;
        if matched.len() > MAX_STOCKS_PER_ARTICLE_CATALYST {
            broad_roundup_articles_skipped += 1;
            continue;
        }
        let (kind, has_num) = classify_article(&art.title, &art.content);
        let stock_cnt = matched.len();
        let title_trim: String = art.title.trim().chars().take(160).collect();
        let content_trim: String = art.content.trim().chars().take(420).collect();

        for (sec_idx, matched_by) in matched {
            let entry = pending.entry((eff_session, sec_idx));
            match entry {
                std::collections::btree_map::Entry::Vacant(v) => {
                    v.insert(PendingStockDayEvent {
                        earliest_pub: art.published_at,
                        published_date: pub_date,
                        published_at_shanghai: pub_sh.clone(),
                        timing_bucket: timing,
                        event_kind: kind,
                        article_count: 1,
                        min_article_stock_count: stock_cnt,
                        has_numeric_fact: has_num,
                        matched_by,
                        anchor_public_id: art.public_id.clone(),
                        title: title_trim.clone(),
                        content_excerpt: content_trim.clone(),
                        extra_titles: Vec::new(),
                    });
                }
                std::collections::btree_map::Entry::Occupied(mut o) => {
                    let cur = o.get_mut();
                    cur.article_count += 1;
                    cur.min_article_stock_count = cur.min_article_stock_count.min(stock_cnt);
                    cur.has_numeric_fact |= has_num;
                    if matched_by == "code" {
                        cur.matched_by = "code";
                    }
                    if kind.priority() < cur.event_kind.priority() {
                        cur.event_kind = kind;
                    }
                    if art.published_at < cur.earliest_pub {
                        let old_title = std::mem::replace(&mut cur.title, title_trim.clone());
                        if cur.extra_titles.len() < 4 && !cur.extra_titles.contains(&old_title) {
                            cur.extra_titles.push(old_title);
                        }
                        cur.earliest_pub = art.published_at;
                        cur.published_date = pub_date;
                        cur.published_at_shanghai = pub_sh.clone();
                        cur.timing_bucket = timing;
                        cur.anchor_public_id = art.public_id.clone();
                        cur.content_excerpt = content_trim.clone();
                    } else if cur.extra_titles.len() < 4
                        && title_trim != cur.title
                        && !cur.extra_titles.contains(&title_trim)
                    {
                        cur.extra_titles.push(title_trim.clone());
                    }
                }
            }
        }
    }

    // 3. Precompute daily market-wide industry anomaly counts & industry news breadth & consecutive streaks.
    let target_days: Vec<NaiveDate> = open_days
        .iter()
        .copied()
        .filter(|&d| d >= from_date && d <= to_date)
        .collect();

    // Map (day, industry) -> (news_breadth, anomaly_breadth, anomaly_securities, all_news_securities)
    let mut ind_news_breadth: HashMap<(NaiveDate, String), usize> = HashMap::new();
    for &(day, sec_idx) in pending.keys() {
        let ind = &entity_index.meta(sec_idx).industry;
        if !ind.is_empty() {
            *ind_news_breadth.entry((day, ind.clone())).or_insert(0) += 1;
        }
    }

    let mut ind_anomaly_breadth: HashMap<(NaiveDate, String), usize> = HashMap::new();
    let mut day_anomaly_count: HashMap<NaiveDate, usize> = HashMap::new();
    let mut day_top_anomalies: HashMap<NaiveDate, HashMap<String, Vec<String>>> = HashMap::new();
    for idx in 0..entity_index.metas.len() {
        let meta = entity_index.meta(idx);
        let Some(bars) = bars_by_sec.get(&meta.code) else {
            continue;
        };
        for &d in &target_days {
            let Some(&pos) = day_index.get(&d) else {
                continue;
            };
            if pos == 0 {
                continue;
            }
            let Some(cur) = bars.get(&d) else { continue };
            let Some(prev) = bars.get(&open_days[pos - 1]) else {
                continue;
            };
            let (Some(c1), Some(c0), Some(mkt)) =
                (cur.adj_close(), prev.adj_close(), mkt_med_ret[pos])
            else {
                continue;
            };
            if !cur.is_traded() {
                continue;
            }
            let excess = (c1 / c0 - 1.0) - mkt;
            let amt_ratio = amount_ratio_at(bars, pos).unwrap_or(0.0);
            if excess >= 0.03 && amt_ratio >= 1.5 {
                *day_anomaly_count.entry(d).or_insert(0) += 1;
                if !meta.industry.is_empty() {
                    *ind_anomaly_breadth
                        .entry((d, meta.industry.clone()))
                        .or_insert(0) += 1;
                    day_top_anomalies
                        .entry(d)
                        .or_default()
                        .entry(meta.industry.clone())
                        .or_default()
                        .push(meta.code.clone());
                }
            }
        }
    }

    // Consecutive active streak per industry (strictly up to current day).
    let mut ind_streak: HashMap<(NaiveDate, String), usize> = HashMap::new();
    let mut running_streak: HashMap<String, usize> = HashMap::new();
    let all_industries: BTreeSet<String> = entity_index
        .metas
        .iter()
        .map(|m| m.industry.clone())
        .filter(|s| !s.is_empty())
        .collect();
    for &d in &target_days {
        for ind in &all_industries {
            let nb = ind_news_breadth
                .get(&(d, ind.clone()))
                .copied()
                .unwrap_or(0);
            let ab = ind_anomaly_breadth
                .get(&(d, ind.clone()))
                .copied()
                .unwrap_or(0);
            let active = ab >= 3 || (nb >= 2 && ab >= 1);
            let next_s = if active {
                running_streak.get(ind).copied().unwrap_or(0) + 1
            } else {
                0
            };
            running_streak.insert(ind.clone(), next_s);
            if next_s > 0 {
                ind_streak.insert((d, ind.clone()), next_s);
            }
        }
    }

    // 4. Materialize every consolidated case with full T-5..T+10 K-line window and exact returns.
    let mut cases = Vec::with_capacity(pending.len());
    for ((eff_session, sec_idx), ev) in pending {
        let meta = entity_index.meta(sec_idx);
        let Some(&t0_pos) = day_index.get(&eff_session) else {
            continue;
        };
        let Some(bars) = bars_by_sec.get(&meta.code) else {
            continue;
        };
        // Need at least T-1 and T0 bars to anchor the event honestly.
        let t_minus_1_bar = if t0_pos > 0 {
            bars.get(&open_days[t0_pos - 1])
        } else {
            None
        };
        let t0_bar = bars.get(&eff_session);
        let Some(c_prev) = t_minus_1_bar.and_then(|b| b.adj_close()) else {
            continue;
        };
        let Some(t0_b) = t0_bar else { continue };
        let Some(c_t0) = t0_b.adj_close() else {
            continue;
        };
        if !t0_b.is_traded() {
            continue;
        }

        let t0_ret = (c_t0 / c_prev) - 1.0;
        let t0_excess = mkt_med_ret[t0_pos].map(|m| t0_ret - m);
        let t0_gap = t0_b.adj_open().map(|o| (o / c_prev) - 1.0);
        let t0_body = t0_b.adj_open().map(|o| (c_t0 / o) - 1.0);
        let t0_amt_ratio = amount_ratio_at(bars, t0_pos);
        let pre_vol_ratio = if t0_pos > 0 {
            amount_ratio_at(bars, t0_pos - 1)
        } else {
            None
        };

        // Pre-event cumulative return (T-3..T-1 and T-5..T-1, strictly prior to T0!).
        let pre_ret_k = |k: usize| -> Option<f64> {
            if t0_pos <= k {
                return None;
            }
            let base = bars.get(&open_days[t0_pos - 1 - k])?.adj_close()?;
            Some((c_prev / base) - 1.0)
        };
        let pre_ret_3d = pre_ret_k(3);
        let pre_ret_5d = pre_ret_k(5);

        // Forward cumulative return & excess return from T0 close to T0+h close.
        let fwd_h = |h: usize| -> (Option<f64>, Option<f64>) {
            let target_pos = t0_pos + h;
            if target_pos >= n_days {
                return (None, None);
            }
            let Some(tb) = bars.get(&open_days[target_pos]) else {
                return (None, None);
            };
            let Some(c_end) = tb.adj_close() else {
                return (None, None);
            };
            let stock_r = (c_end / c_t0) - 1.0;
            let ex = mkt_cum_ret(t0_pos, target_pos).map(|mr| stock_r - mr);
            (Some(stock_r), ex)
        };
        let (fwd_1d_ret, fwd_1d_excess) = fwd_h(1);
        let (fwd_3d_ret, fwd_3d_excess) = fwd_h(3);
        let (fwd_5d_ret, fwd_5d_excess) = fwd_h(5);
        let (fwd_10d_ret, fwd_10d_excess) = fwd_h(10);

        // For pre-open/after-close/weekend news, also measure T0 open -> T+5 close excess.
        let t0_open_to_t5_excess = if ev.timing_bucket.known_before_t0_open()
            && t0_pos + 5 < n_days
            && let (Some(o_t0), Some(c5), Some(mr)) = (
                t0_b.adj_open(),
                bars.get(&open_days[t0_pos + 5]).and_then(|b| b.adj_close()),
                mkt_cum_ret(t0_pos.saturating_sub(1), t0_pos + 5),
            ) {
            Some(((c5 / o_t0) - 1.0) - mr)
        } else {
            None
        };

        // Build T-5..T+10 K-line window anchored at T-1 (cum_excess = 0.0 on T-1).
        let mut kline_window = Vec::with_capacity(16);
        for rel in -5i32..=10i32 {
            let pos_i = (t0_pos as i32) + rel;
            if pos_i < 0 || (pos_i as usize) >= n_days {
                continue;
            }
            let pos = pos_i as usize;
            let d = open_days[pos];
            let bar_opt = bars.get(&d);
            let mkt_r = mkt_med_ret[pos];
            let (daily_r, excess_r) = if let Some(b) = bar_opt
                && b.is_traded()
                && pos > 0
                && let (Some(c1), Some(c0)) = (
                    b.adj_close(),
                    bars.get(&open_days[pos - 1]).and_then(|p| p.adj_close()),
                ) {
                let dr = (c1 / c0) - 1.0;
                (Some(dr), mkt_r.map(|m| dr - m))
            } else {
                (None, None)
            };
            let cum_ex = if rel == -1 {
                Some(0.0)
            } else if let Some(b) = bar_opt
                && let Some(c_pos) = b.adj_close()
            {
                let t_m1 = t0_pos - 1;
                if pos > t_m1 {
                    mkt_cum_ret(t_m1, pos).map(|mr| ((c_pos / c_prev) - 1.0) - mr)
                } else {
                    mkt_cum_ret(pos, t_m1).map(|mr| -(((c_prev / c_pos) - 1.0) - mr))
                }
            } else {
                None
            };
            kline_window.push(KlineWindowBar {
                rel_day: rel,
                session_date: d,
                open: bar_opt.map(|b| round6(b.open)),
                high: bar_opt.map(|b| round6(b.high)),
                low: bar_opt.map(|b| round6(b.low)),
                close: bar_opt.map(|b| round6(b.close)),
                volume: bar_opt.map(|b| b.volume).unwrap_or(0),
                amount: bar_opt.map(|b| round6(b.amount)),
                daily_ret: round_opt(daily_r),
                market_ret: round_opt(mkt_r),
                excess_ret: round_opt(excess_r),
                cum_excess_from_t_minus_1: round_opt(cum_ex),
                amount_ratio: round_opt(amount_ratio_at(bars, pos)),
                traded: bar_opt.is_some_and(|b| b.is_traded()),
            });
        }

        let outcome_tag = classify_outcome(
            ev.event_kind,
            t0_excess,
            t0_gap,
            t0_amt_ratio,
            fwd_5d_excess,
        );

        let ind_nb = ind_news_breadth
            .get(&(eff_session, meta.industry.clone()))
            .copied()
            .unwrap_or(1);
        let ind_ab = ind_anomaly_breadth
            .get(&(eff_session, meta.industry.clone()))
            .copied()
            .unwrap_or(0);
        let ind_st = ind_streak
            .get(&(eff_session, meta.industry.clone()))
            .copied()
            .unwrap_or(0);

        cases.push(EventStudyCase {
            case_key: format!("{}:{}", eff_session, meta.code),
            effective_session: eff_session,
            published_date: ev.published_date,
            published_at: ev.earliest_pub,
            published_at_shanghai: ev.published_at_shanghai,
            timing_bucket: ev.timing_bucket,
            security_id: meta.code.clone(),
            security_name: meta.name.clone(),
            exchange: meta.exchange.clone(),
            industry: meta.industry.clone(),
            event_kind: ev.event_kind,
            outcome_tag,
            article_count: ev.article_count,
            article_stock_count: ev.min_article_stock_count,
            has_numeric_fact: ev.has_numeric_fact,
            matched_by: ev.matched_by.into(),
            anchor_public_id: ev.anchor_public_id,
            title: ev.title,
            content_excerpt: ev.content_excerpt,
            extra_titles: ev.extra_titles,
            pre_ret_3d: round_opt(pre_ret_3d),
            pre_ret_5d: round_opt(pre_ret_5d),
            pre_vol_ratio: round_opt(pre_vol_ratio),
            t0_gap_ret: round_opt(t0_gap),
            t0_intraday_body: round_opt(t0_body),
            t0_ret: round_opt(Some(t0_ret)),
            t0_excess_ret: round_opt(t0_excess),
            t0_amount_ratio: round_opt(t0_amt_ratio),
            fwd_1d_ret: round_opt(fwd_1d_ret),
            fwd_1d_excess: round_opt(fwd_1d_excess),
            fwd_3d_ret: round_opt(fwd_3d_ret),
            fwd_3d_excess: round_opt(fwd_3d_excess),
            fwd_5d_ret: round_opt(fwd_5d_ret),
            fwd_5d_excess: round_opt(fwd_5d_excess),
            fwd_10d_ret: round_opt(fwd_10d_ret),
            fwd_10d_excess: round_opt(fwd_10d_excess),
            t0_open_to_t5_excess: round_opt(t0_open_to_t5_excess),
            industry_news_breadth: ind_nb,
            industry_anomaly_breadth: ind_ab,
            industry_streak_days: ind_st,
            kline_window,
        });
    }

    // 5. Compute multi-dimensional slice statistics & T-5..T+10 average curves.
    let total_cases = cases.len();
    let mut outcome_counts = BTreeMap::new();
    for c in &cases {
        *outcome_counts
            .entry(c.outcome_tag.as_str().to_string())
            .or_insert(0) += 1;
    }

    let all_refs: Vec<&EventStudyCase> = cases.iter().collect();
    let overall_stats = compute_slice(
        "overall",
        "all",
        "全部已匹配个股新闻事件",
        &all_refs,
        total_cases,
    );

    let by_timing: Vec<SliceStatRow> = [
        TimingBucket::PreOpen,
        TimingBucket::Intraday,
        TimingBucket::AfterCloseNextDay,
        TimingBucket::WeekendHoliday,
    ]
    .into_iter()
    .map(|tb| {
        let sub: Vec<&EventStudyCase> = cases.iter().filter(|c| c.timing_bucket == tb).collect();
        compute_slice("timing", tb.as_str(), tb.label_zh(), &sub, total_cases)
    })
    .filter(|r| r.count > 0)
    .collect();

    let by_event_kind: Vec<SliceStatRow> = [
        StudyEventKind::MaRestructuring,
        StudyEventKind::OrderContract,
        StudyEventKind::Earnings,
        StudyEventKind::CapacityProduct,
        StudyEventKind::PolicyRegulation,
        StudyEventKind::GeneralCatalyst,
        StudyEventKind::MarketRecap,
        StudyEventKind::ClarificationRisk,
    ]
    .into_iter()
    .map(|ek| {
        let sub: Vec<&EventStudyCase> = cases.iter().filter(|c| c.event_kind == ek).collect();
        compute_slice("event_kind", ek.as_str(), ek.label_zh(), &sub, total_cases)
    })
    .filter(|r| r.count > 0)
    .collect();

    let by_pre_runup = build_pre_runup_slices(&cases, total_cases);
    let by_t0_reaction = build_t0_reaction_slices(&cases, total_cases);
    let by_theme_breadth = build_theme_breadth_slices(&cases, total_cases);
    let by_industry_streak = build_industry_streak_slices(&cases, total_cases);
    let top_industries = build_top_industries(&cases);

    let findings_bullets = synthesize_findings(
        from_date,
        to_date,
        total_cases,
        &overall_stats,
        &by_timing,
        &by_pre_runup,
        &by_event_kind,
        &by_theme_breadth,
    );

    let summary = EventStudySummary {
        study_key: study_key.into(),
        version: EVENT_STUDY_VERSION.into(),
        from_date,
        to_date,
        trading_days: target_days.len(),
        total_articles_scanned: articles.len(),
        articles_matched_any_stock,
        broad_roundup_articles_skipped,
        total_cases,
        outcome_counts,
        overall_stats,
        by_timing,
        by_event_kind,
        by_pre_runup,
        by_t0_reaction,
        by_theme_breadth,
        by_industry_streak,
        top_industries,
        experiment_id: None,
        disclosures: vec![
            "exploratory_only: stock_info 证券简称采用当前快照匹配，不含历史更名/历史ST变更日志".into(),
            "strict_pit_timing: 15:00后及休市日新闻严格锚定至下一交易日T0，绝不回填解释当日涨跌".into(),
            "zero_survivorship_bias: 完整保留发消息无反应(哑火)及高开低走/澄清下跌的失败样本".into(),
            "return_basis: 基于上游 stock_daily raw_close * adj_factor 复权价差相对全市场中位数超额收益，非实盘可成交净值".into(),
        ],
        findings_bullets,
        generated_at: now,
    };

    // 6. Build M4 Out-of-Sample ExperimentRequest (B0 vs B1 pure K-line vs B2 pure news vs B4 combined vs B6 full theme).
    let experiment_request = build_m4_experiment_request(
        study_key,
        from_date,
        to_date,
        &target_days,
        &cases,
        open_days,
        &day_index,
    )?;

    // 7. Build M5 DailySnapshot records for every trading day in the study range.
    let daily_snapshots = build_m5_daily_snapshots(
        &target_days,
        &day_index,
        &day_traded_count,
        &day_anomaly_count,
        &daily_total_news,
        &day_top_anomalies,
        &ind_streak,
        &cases,
        bars_by_sec,
        now,
    )?;

    Ok(EventStudyBuildOutput {
        summary,
        cases,
        experiment_request,
        daily_snapshots,
    })
}

fn classify_outcome(
    kind: StudyEventKind,
    t0_excess: Option<f64>,
    t0_gap: Option<f64>,
    t0_amt_ratio: Option<f64>,
    fwd_5d_excess: Option<f64>,
) -> OutcomeTag {
    let t0e = t0_excess.unwrap_or(0.0);
    let t0g = t0_gap.unwrap_or(0.0);
    let f5 = fwd_5d_excess.unwrap_or(0.0);
    let vol = t0_amt_ratio.unwrap_or(1.0);

    if kind == StudyEventKind::ClarificationRisk && (t0e <= -0.02 || f5 <= -0.02) {
        OutcomeTag::ClarificationDrop
    } else if fwd_5d_excess.is_some_and(|v| v >= 0.03) {
        OutcomeTag::SustainedRally
    } else if (t0e >= 0.02 || t0g >= 0.02) && fwd_5d_excess.is_some_and(|v| v <= -0.02) {
        OutcomeTag::FadeTrap
    } else if t0e.abs() < 0.02 && vol < 1.5 && f5.abs() < 0.03 {
        OutcomeTag::SilentNoReaction
    } else {
        OutcomeTag::MixedOrMild
    }
}

fn compute_slice(
    dimension: &str,
    bucket_key: &str,
    label: &str,
    cases: &[&EventStudyCase],
    total_cases: usize,
) -> SliceStatRow {
    let n = cases.len();
    let pct = if total_cases == 0 {
        0.0
    } else {
        round6((n as f64) / (total_cases as f64))
    };

    let t0_ex: Vec<f64> = cases.iter().filter_map(|c| c.t0_excess_ret).collect();
    let t0_gap: Vec<f64> = cases.iter().filter_map(|c| c.t0_gap_ret).collect();
    let t0_body: Vec<f64> = cases.iter().filter_map(|c| c.t0_intraday_body).collect();
    let f1: Vec<f64> = cases.iter().filter_map(|c| c.fwd_1d_excess).collect();
    let f3: Vec<f64> = cases.iter().filter_map(|c| c.fwd_3d_excess).collect();
    let f5: Vec<f64> = cases.iter().filter_map(|c| c.fwd_5d_excess).collect();
    let f10: Vec<f64> = cases.iter().filter_map(|c| c.fwd_10d_excess).collect();
    let o2t5: Vec<f64> = cases
        .iter()
        .filter_map(|c| c.t0_open_to_t5_excess)
        .collect();

    let hit5 = if f5.is_empty() {
        None
    } else {
        let pos = f5.iter().filter(|&&v| v > 0.0).count();
        Some(round6((pos as f64) / (f5.len() as f64)))
    };

    let rate = |tag: OutcomeTag| -> f64 {
        if n == 0 {
            0.0
        } else {
            let cnt = cases.iter().filter(|c| c.outcome_tag == tag).count();
            round6((cnt as f64) / (n as f64))
        }
    };

    let mut curve = Vec::with_capacity(16);
    for rel in -5i32..=10i32 {
        let vals: Vec<f64> = cases
            .iter()
            .filter_map(|c| {
                c.kline_window
                    .iter()
                    .find(|b| b.rel_day == rel)
                    .and_then(|b| b.cum_excess_from_t_minus_1)
            })
            .collect();
        if !vals.is_empty() {
            curve.push(EventCurvePoint {
                rel_day: rel,
                count: vals.len(),
                mean_cum_excess: round6(finite_mean(&vals).unwrap_or(0.0)),
                median_cum_excess: round6(finite_median(&vals).unwrap_or(0.0)),
            });
        }
    }

    SliceStatRow {
        dimension: dimension.into(),
        bucket_key: bucket_key.into(),
        label: label.into(),
        count: n,
        pct_of_total: pct,
        t0_mean_excess: round_opt(finite_mean(&t0_ex)),
        t0_median_excess: round_opt(finite_median(&t0_ex)),
        t0_gap_mean: round_opt(finite_mean(&t0_gap)),
        t0_intraday_body_mean: round_opt(finite_mean(&t0_body)),
        fwd_1d_mean_excess: round_opt(finite_mean(&f1)),
        fwd_3d_mean_excess: round_opt(finite_mean(&f3)),
        fwd_5d_mean_excess: round_opt(finite_mean(&f5)),
        fwd_10d_mean_excess: round_opt(finite_mean(&f10)),
        t0_open_to_t5_mean_excess: round_opt(finite_mean(&o2t5)),
        fwd_5d_hit_rate: hit5,
        sustained_rally_rate: rate(OutcomeTag::SustainedRally),
        fade_trap_rate: rate(OutcomeTag::FadeTrap),
        silent_rate: rate(OutcomeTag::SilentNoReaction),
        curve,
    }
}

pub fn pre_runup_bucket_key(pre_ret_3d: Option<f64>) -> &'static str {
    match pre_ret_3d {
        None => "unknown",
        Some(v) if v < -0.03 => "pullback_lt_neg3",
        Some(v) if v < 0.03 => "flat_neg3_to_pos3",
        Some(v) if v < 0.10 => "early_move_pos3_to_10",
        Some(_) => "front_run_ge_10",
    }
}

fn build_pre_runup_slices(cases: &[EventStudyCase], total: usize) -> Vec<SliceStatRow> {
    let specs = [
        ("pullback_lt_neg3", "消息前3日回调 (< -3%)"),
        ("flat_neg3_to_pos3", "消息前3日横盘潜伏 (-3% ~ +3%)"),
        ("early_move_pos3_to_10", "消息前3日温和先动 (+3% ~ +10%)"),
        ("front_run_ge_10", "消息前3日明显抢跑 (>= +10%)"),
    ];
    specs
        .into_iter()
        .map(|(k, label)| {
            let sub: Vec<&EventStudyCase> = cases
                .iter()
                .filter(|c| pre_runup_bucket_key(c.pre_ret_3d) == k)
                .collect();
            compute_slice("pre_runup", k, label, &sub, total)
        })
        .filter(|r| r.count > 0)
        .collect()
}

fn build_t0_reaction_slices(cases: &[EventStudyCase], total: usize) -> Vec<SliceStatRow> {
    let specs: [CaseFilterSpec<'_>; 5] = [
        (
            "silent_t0",
            "首日无明显异动 (|T0超额|<2%, 量比<1.5)",
            |c| {
                c.t0_excess_ret.is_some_and(|v| v.abs() < 0.02)
                    && c.t0_amount_ratio.unwrap_or(1.0) < 1.5
            },
        ),
        (
            "strong_breakout",
            "首日放量强势突破 (T0超额>=+3%, 量比>=1.5, 阳线)",
            |c| {
                c.t0_excess_ret.is_some_and(|v| v >= 0.03)
                    && c.t0_amount_ratio.is_some_and(|v| v >= 1.5)
                    && c.t0_intraday_body.is_some_and(|v| v >= 0.0)
            },
        ),
        (
            "gap_fade",
            "首日高开低走/冲高回落 (高开>=+2% 且收阴)",
            |c| {
                c.t0_gap_ret.is_some_and(|v| v >= 0.02)
                    && c.t0_intraday_body.is_some_and(|v| v <= -0.01)
            },
        ),
        ("negative_t0", "消息日反跌 (T0超额 <= -2%)", |c| {
            c.t0_excess_ret.is_some_and(|v| v <= -0.02)
        }),
        (
            "mild_positive",
            "首日温和走强 (+2% <= T0超额 < +3%)",
            |c| c.t0_excess_ret.is_some_and(|v| (0.02..0.03).contains(&v)),
        ),
    ];
    specs
        .into_iter()
        .map(|(k, label, pred)| {
            let sub: Vec<&EventStudyCase> = cases.iter().filter(|c| pred(c)).collect();
            compute_slice("t0_reaction", k, label, &sub, total)
        })
        .filter(|r| r.count > 0)
        .collect()
}

fn build_theme_breadth_slices(cases: &[EventStudyCase], total: usize) -> Vec<SliceStatRow> {
    let specs: [CaseFilterSpec<'_>; 3] = [
        (
            "isolated_single",
            "单股孤立消息 (同行业异动<=1只)",
            |c| c.industry_anomaly_breadth <= 1,
        ),
        (
            "sector_cluster",
            "行业局部共振 (同行业异动2-4只)",
            |c| (2..=4).contains(&c.industry_anomaly_breadth),
        ),
        (
            "mainline_resonance",
            "大主线板块共振 (同行业异动>=5只)",
            |c| c.industry_anomaly_breadth >= 5,
        ),
    ];
    specs
        .into_iter()
        .map(|(k, label, pred)| {
            let sub: Vec<&EventStudyCase> = cases.iter().filter(|c| pred(c)).collect();
            compute_slice("theme_breadth", k, label, &sub, total)
        })
        .filter(|r| r.count > 0)
        .collect()
}

fn build_industry_streak_slices(cases: &[EventStudyCase], total: usize) -> Vec<SliceStatRow> {
    let specs: [CaseFilterSpec<'_>; 4] = [
        ("no_streak", "非连续活跃题材 (连续天数=0)", |c| {
            c.industry_streak_days == 0
        }),
        ("day1_emerging", "题材首日萌芽 (连续第1天)", |c| {
            c.industry_streak_days == 1
        }),
        (
            "day2_3_expanding",
            "题材扩散期 (连续第2-3天)",
            |c| (2..=3).contains(&c.industry_streak_days),
        ),
        (
            "day4_plus_crowded",
            "题材拥挤高位 (连续>=4天)",
            |c| c.industry_streak_days >= 4,
        ),
    ];
    specs
        .into_iter()
        .map(|(k, label, pred)| {
            let sub: Vec<&EventStudyCase> = cases.iter().filter(|c| pred(c)).collect();
            compute_slice("industry_streak", k, label, &sub, total)
        })
        .filter(|r| r.count > 0)
        .collect()
}

fn build_top_industries(cases: &[EventStudyCase]) -> Vec<TopIndustryThemeStat> {
    let mut by_ind: BTreeMap<&str, Vec<&EventStudyCase>> = BTreeMap::new();
    for c in cases {
        if !c.industry.is_empty() {
            by_ind.entry(c.industry.as_str()).or_default().push(c);
        }
    }
    let mut rows: Vec<TopIndustryThemeStat> = by_ind
        .into_iter()
        .map(|(ind, sub)| {
            let days: BTreeSet<NaiveDate> = sub.iter().map(|c| c.effective_session).collect();
            let t0s: Vec<f64> = sub.iter().filter_map(|c| c.t0_excess_ret).collect();
            let f5s: Vec<f64> = sub.iter().filter_map(|c| c.fwd_5d_excess).collect();
            let n = sub.len() as f64;
            let rate = |t: OutcomeTag| {
                round6((sub.iter().filter(|c| c.outcome_tag == t).count() as f64) / n)
            };
            TopIndustryThemeStat {
                industry: ind.into(),
                case_count: sub.len(),
                active_days: days.len(),
                t0_mean_excess: round_opt(finite_mean(&t0s)),
                fwd_5d_mean_excess: round_opt(finite_mean(&f5s)),
                sustained_rally_rate: rate(OutcomeTag::SustainedRally),
                fade_trap_rate: rate(OutcomeTag::FadeTrap),
                silent_rate: rate(OutcomeTag::SilentNoReaction),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        b.case_count
            .cmp(&a.case_count)
            .then_with(|| a.industry.cmp(&b.industry))
    });
    rows.truncate(20);
    rows
}

#[allow(clippy::too_many_arguments)]
fn synthesize_findings(
    from_date: NaiveDate,
    to_date: NaiveDate,
    total_cases: usize,
    overall: &SliceStatRow,
    by_timing: &[SliceStatRow],
    by_pre_runup: &[SliceStatRow],
    by_event_kind: &[SliceStatRow],
    by_theme_breadth: &[SliceStatRow],
) -> Vec<String> {
    let pct = |v: Option<f64>| match v {
        Some(x) => format!("{:+.2}%", x * 100.0),
        None => "N/A".into(),
    };
    let mut out = vec![format!(
        "样本全貌（{} ~ {}）：共匹配 {} 条个股-交易日新闻事件；T0 当日平均超额 {}（中位数 {}），T0 收盘后 5 日平均超额 {}，真正延续发酵率 {:.1}%，冲高回落套人率 {:.1}%，无反应哑火率 {:.1}%。",
        from_date,
        to_date,
        total_cases,
        pct(overall.t0_mean_excess),
        pct(overall.t0_median_excess),
        pct(overall.fwd_5d_mean_excess),
        overall.sustained_rally_rate * 100.0,
        overall.fade_trap_rate * 100.0,
        overall.silent_rate * 100.0,
    )];

    if let (Some(flat), Some(front)) = (
        by_pre_runup
            .iter()
            .find(|r| r.bucket_key == "flat_neg3_to_pos3"),
        by_pre_runup
            .iter()
            .find(|r| r.bucket_key == "front_run_ge_10"),
    ) {
        out.push(format!(
            "抢跑效应对照：消息前3日横盘潜伏（n={}）T0后5日平均超额 {}、套人率 {:.1}%；消息前3日已大涨>=10%明显抢跑（n={}）T0后5日平均超额 {}、套人率 {:.1}%。",
            flat.count,
            pct(flat.fwd_5d_mean_excess),
            flat.fade_trap_rate * 100.0,
            front.count,
            pct(front.fwd_5d_mean_excess),
            front.fade_trap_rate * 100.0,
        ));
    }

    if let (Some(intra), Some(after)) = (
        by_timing.iter().find(|r| r.bucket_key == "intraday"),
        by_timing
            .iter()
            .find(|r| r.bucket_key == "after_close_next_day"),
    ) {
        out.push(format!(
            "发布时点对照：盘中消息（n={}）T0超额 {} → 盘后5日超额 {}；收盘后消息（n={}）次日T0跳空 {}、盘中实体 {}、次日收盘后5日超额 {}。",
            intra.count,
            pct(intra.t0_mean_excess),
            pct(intra.fwd_5d_mean_excess),
            after.count,
            pct(after.t0_gap_mean),
            pct(after.t0_intraday_body_mean),
            pct(after.fwd_5d_mean_excess),
        ));
    }

    if let (Some(single), Some(mainline)) = (
        by_theme_breadth
            .iter()
            .find(|r| r.bucket_key == "isolated_single"),
        by_theme_breadth
            .iter()
            .find(|r| r.bucket_key == "mainline_resonance"),
    ) {
        out.push(format!(
            "单股 vs 板块共振：单股孤立消息（n={}）5日超额 {}、延续率 {:.1}%；同行业>=5股共振主线（n={}）5日超额 {}、延续率 {:.1}%。",
            single.count,
            pct(single.fwd_5d_mean_excess),
            single.sustained_rally_rate * 100.0,
            mainline.count,
            pct(mainline.fwd_5d_mean_excess),
            mainline.sustained_rally_rate * 100.0,
        ));
    }

    if let Some(recap) = by_event_kind
        .iter()
        .find(|r| r.bucket_key == "market_recap")
    {
        out.push(format!(
            "事后龙虎榜/复盘检验（n={}）：T0当日平均超额 {}，但T0收盘后5日平均超额 {}、追高套人率 {:.1}%。",
            recap.count,
            pct(recap.t0_mean_excess),
            pct(recap.fwd_5d_mean_excess),
            recap.fade_trap_rate * 100.0,
        ));
    }

    out
}

fn build_m4_experiment_request(
    study_key: &str,
    from_date: NaiveDate,
    to_date: NaiveDate,
    target_days: &[NaiveDate],
    cases: &[EventStudyCase],
    open_days: &[NaiveDate],
    day_index: &HashMap<NaiveDate, usize>,
) -> Result<ExperimentRunRequest> {
    if target_days.len() < 12 {
        return Err(DomainError::invalid(
            "event_study",
            "at least 12 trading days required for chronological M4 splits",
        ));
    }
    let n = target_days.len();
    let train_end_day = target_days[(n * 50) / 100];
    let tune_end_day = target_days[(n * 66) / 100];
    let cal_end_day = target_days[(n * 78) / 100];

    let mut baseline_features: BTreeMap<BaselineId, Vec<String>> = BTreeMap::new();
    let kline_cols = vec![
        "pre_ret_3d".into(),
        "pre_ret_5d".into(),
        "pre_vol_ratio".into(),
        "t0_excess_ret".into(),
        "t0_amount_ratio".into(),
        "t0_gap_ret".into(),
        "t0_intraday_body".into(),
    ];
    let news_cols = vec![
        "known_before_t0_open".into(),
        "is_clarification_risk".into(),
        "is_market_recap".into(),
        "is_ma_restructuring".into(),
        "is_order_contract".into(),
        "is_earnings".into(),
        "is_capacity_product".into(),
        "is_policy_regulation".into(),
        "has_numeric_fact".into(),
        "article_count".into(),
        "article_stock_count".into(),
    ];
    let theme_cols = vec![
        "industry_news_breadth".into(),
        "industry_anomaly_breadth".into(),
        "industry_streak_days".into(),
    ];
    let mut b4_cols = kline_cols.clone();
    b4_cols.extend(news_cols.clone());
    let mut b6_cols = b4_cols.clone();
    b6_cols.extend(theme_cols);

    // B1 = Pure K-line, B2 = Pure News, B4 = News + K-line, B6 = Full News + K-line + Industry Theme State.
    baseline_features.insert(BaselineId::B1, kline_cols);
    baseline_features.insert(BaselineId::B2, news_cols);
    baseline_features.insert(BaselineId::B4, b4_cols);
    baseline_features.insert(BaselineId::B6, b6_cols);

    let protocol = SplitProtocol {
        train_end: post_close_as_of(train_end_day),
        tune_end: post_close_as_of(tune_end_day),
        cal_end: post_close_as_of(cal_end_day),
        embargo_days: 7,
        block_days: 5,
        bootstrap_replicates: 400,
        seed: 20250101,
        min_split_samples: 20,
        min_clusters: 5,
        lambda_grid: vec![0.1, 1.0, 10.0, 100.0],
        targets: vec![
            TargetSpec {
                key: "fwd_3d_excess_gt2pct".into(),
                kind: TargetKindM4::Binary,
            },
            TargetSpec {
                key: "fwd_5d_excess_gt3pct".into(),
                kind: TargetKindM4::Binary,
            },
            TargetSpec {
                key: "fwd_5d_excess_ret".into(),
                kind: TargetKindM4::Continuous,
            },
        ],
        baseline_features,
    };

    let mut samples = Vec::with_capacity(cases.len());
    for c in cases {
        let Some(&t0_pos) = day_index.get(&c.effective_session) else {
            continue;
        };
        let as_of = post_close_as_of(c.effective_session);
        let outcome_available_at = open_days.get(t0_pos + 5).map(|&d| post_close_as_of(d));

        let mut features: BTreeMap<String, Option<f64>> = BTreeMap::new();
        features.insert("pre_ret_3d".into(), c.pre_ret_3d);
        features.insert("pre_ret_5d".into(), c.pre_ret_5d);
        features.insert("pre_vol_ratio".into(), c.pre_vol_ratio);
        features.insert("t0_excess_ret".into(), c.t0_excess_ret);
        features.insert("t0_amount_ratio".into(), c.t0_amount_ratio);
        features.insert("t0_gap_ret".into(), c.t0_gap_ret);
        features.insert("t0_intraday_body".into(), c.t0_intraday_body);
        features.insert(
            "known_before_t0_open".into(),
            Some(if c.timing_bucket.known_before_t0_open() {
                1.0
            } else {
                0.0
            }),
        );
        features.insert(
            "is_clarification_risk".into(),
            Some(if c.event_kind == StudyEventKind::ClarificationRisk {
                1.0
            } else {
                0.0
            }),
        );
        features.insert(
            "is_market_recap".into(),
            Some(if c.event_kind == StudyEventKind::MarketRecap {
                1.0
            } else {
                0.0
            }),
        );
        features.insert(
            "is_ma_restructuring".into(),
            Some(if c.event_kind == StudyEventKind::MaRestructuring {
                1.0
            } else {
                0.0
            }),
        );
        features.insert(
            "is_order_contract".into(),
            Some(if c.event_kind == StudyEventKind::OrderContract {
                1.0
            } else {
                0.0
            }),
        );
        features.insert(
            "is_earnings".into(),
            Some(if c.event_kind == StudyEventKind::Earnings {
                1.0
            } else {
                0.0
            }),
        );
        features.insert(
            "is_capacity_product".into(),
            Some(if c.event_kind == StudyEventKind::CapacityProduct {
                1.0
            } else {
                0.0
            }),
        );
        features.insert(
            "is_policy_regulation".into(),
            Some(if c.event_kind == StudyEventKind::PolicyRegulation {
                1.0
            } else {
                0.0
            }),
        );
        features.insert(
            "has_numeric_fact".into(),
            Some(if c.has_numeric_fact { 1.0 } else { 0.0 }),
        );
        features.insert("article_count".into(), Some(c.article_count as f64));
        features.insert(
            "article_stock_count".into(),
            Some(c.article_stock_count as f64),
        );
        features.insert(
            "industry_news_breadth".into(),
            Some(c.industry_news_breadth as f64),
        );
        features.insert(
            "industry_anomaly_breadth".into(),
            Some(c.industry_anomaly_breadth as f64),
        );
        features.insert(
            "industry_streak_days".into(),
            Some(c.industry_streak_days as f64),
        );

        let mut targets: BTreeMap<String, Option<f64>> = BTreeMap::new();
        targets.insert(
            "fwd_3d_excess_gt2pct".into(),
            c.fwd_3d_excess.map(|v| if v >= 0.02 { 1.0 } else { 0.0 }),
        );
        targets.insert(
            "fwd_5d_excess_gt3pct".into(),
            c.fwd_5d_excess.map(|v| if v >= 0.03 { 1.0 } else { 0.0 }),
        );
        targets.insert("fwd_5d_excess_ret".into(), c.fwd_5d_excess);

        samples.push(ResearchSampleInput {
            observation_key: c.case_key.clone(),
            as_of,
            outcome_available_at,
            episode_id: if c.industry.is_empty() {
                format!("sec:{}", c.security_id)
            } else {
                format!("ind:{}", c.industry)
            },
            research_eligible: true,
            features,
            targets,
            regime_tag: Some(c.timing_bucket.as_str().into()),
        });
    }

    Ok(ExperimentRunRequest {
        intent_key: format!("event-study-{study_key}"),
        name: format!("新闻×K线热点炒作逻辑检验 ({from_date} ~ {to_date})"),
        mode: Mode::Exploratory,
        protocol,
        samples,
    })
}

#[allow(clippy::too_many_arguments)]
fn build_m5_daily_snapshots(
    target_days: &[NaiveDate],
    day_index: &HashMap<NaiveDate, usize>,
    day_traded_count: &[usize],
    day_anomaly_count: &HashMap<NaiveDate, usize>,
    daily_total_news: &HashMap<NaiveDate, usize>,
    day_top_anomalies: &HashMap<NaiveDate, HashMap<String, Vec<String>>>,
    ind_streak: &HashMap<(NaiveDate, String), usize>,
    cases: &[EventStudyCase],
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
    now: DateTime<Utc>,
) -> Result<Vec<DailySnapshot>> {
    let mut cases_by_day: HashMap<NaiveDate, Vec<&EventStudyCase>> = HashMap::new();
    for c in cases {
        cases_by_day.entry(c.effective_session).or_default().push(c);
    }

    let mut snapshots = Vec::with_capacity(target_days.len());
    for &day in target_days {
        let as_of = post_close_as_of(day);
        let pos = day_index[&day];
        let day_cases = cases_by_day.get(&day).map(Vec::as_slice).unwrap_or(&[]);

        // Group day's catalyzed cases by industry into M5 ThemeSummaryEntry.
        let mut by_ind: BTreeMap<String, Vec<&EventStudyCase>> = BTreeMap::new();
        for &c in day_cases {
            if !c.industry.is_empty() {
                by_ind.entry(c.industry.clone()).or_default().push(c);
            }
        }
        // Also include industries with >= 3 market anomalies even if few news mentions.
        if let Some(anom_map) = day_top_anomalies.get(&day) {
            for (ind, list) in anom_map {
                if list.len() >= 3 {
                    by_ind.entry(ind.clone()).or_default();
                }
            }
        }

        let mut themes_summary = Vec::new();
        let mut state_distribution: BTreeMap<String, usize> = BTreeMap::new();
        let mut explanations_cache: BTreeMap<String, SecurityAttributionEntry> = BTreeMap::new();
        let mut roles_cache: BTreeMap<String, serde_json::Value> = BTreeMap::new();

        for (ind, ind_cases) in &by_ind {
            let anom_members: Vec<String> = day_top_anomalies
                .get(&day)
                .and_then(|m| m.get(ind))
                .cloned()
                .unwrap_or_default();
            let news_members: BTreeSet<String> =
                ind_cases.iter().map(|c| c.security_id.clone()).collect();
            let mut discovered: BTreeSet<String> = news_members.clone();
            for code in &anom_members {
                discovered.insert(code.clone());
            }
            if discovered.len() < 2 && ind_cases.is_empty() {
                continue;
            }
            let streak = ind_streak.get(&(day, ind.clone())).copied().unwrap_or(0);
            let state = if streak >= 4 {
                "Crowded"
            } else if streak >= 2 {
                "Expanding"
            } else if anom_members.len() >= 2 || !ind_cases.is_empty() {
                "Emerging"
            } else {
                "Fading"
            };
            *state_distribution.entry(state.to_string()).or_insert(0) += 1;

            // Rank core members by highest T0 excess return.
            let mut ranked_cases: Vec<&EventStudyCase> = ind_cases.clone();
            ranked_cases.sort_by(|a, b| {
                b.t0_excess_ret
                    .unwrap_or(-99.0)
                    .total_cmp(&a.t0_excess_ret.unwrap_or(-99.0))
            });
            let core_members: Vec<String> = ranked_cases
                .iter()
                .filter(|c| c.t0_excess_ret.is_some_and(|v| v >= 0.03))
                .take(5)
                .map(|c| c.security_id.clone())
                .collect();
            let responsive_members: Vec<String> = anom_members.iter().take(10).cloned().collect();
            let mean_t0_ex = finite_mean(
                &ind_cases
                    .iter()
                    .filter_map(|c| c.t0_excess_ret)
                    .collect::<Vec<_>>(),
            );
            let theme_id = format!("ind:{ind}");
            let origin_kind = if !ind_cases.is_empty() && !anom_members.is_empty() {
                "news_and_market"
            } else if !ind_cases.is_empty() {
                "news_catalyst"
            } else {
                "market_co_move"
            };

            let entry = ThemeSummaryEntry {
                theme_id: theme_id.clone(),
                episode_id: Some(format!("ep:ind:{ind}")),
                label: format!(
                    "{ind} (新闻{}股/异动{}股)",
                    news_members.len(),
                    anom_members.len()
                ),
                origin_kind: origin_kind.into(),
                transition: Some(if streak <= 1 {
                    "New".into()
                } else {
                    "Continued".into()
                }),
                state: Some(state.into()),
                state_status: Some("exploratory_computed".into()),
                member_count: discovered.len(),
                discovered_members: discovered.iter().take(20).cloned().collect(),
                core_members: core_members.clone(),
                responsive_members: responsive_members.clone(),
                breadth: Some(format!("{}", discovered.len())),
                activity: Some(format!("streak_{streak}d")),
                abnormal_return: mean_t0_ex.map(|v| format!("{:+.4}", v)),
                concentration: None,
                evidence_run_id: None,
                state_run_id: None,
                member_run_id: None,
            };
            roles_cache.insert(
                theme_id.clone(),
                serde_json::json!({
                    "industry": ind,
                    "core_members": core_members,
                    "responsive_members": responsive_members,
                    "silent_news_members": ind_cases
                        .iter()
                        .filter(|c| c.outcome_tag == OutcomeTag::SilentNoReaction)
                        .take(10)
                        .map(|c| &c.security_id)
                        .collect::<Vec<_>>(),
                }),
            );
            themes_summary.push(entry);

            // Populate security attribution cache for all news-matched cases on this day.
            for &c in ind_cases {
                let raw_close = bars_by_sec
                    .get(&c.security_id)
                    .and_then(|m| m.get(&day))
                    .map(|b| format!("{:.4}", b.close));
                let amount_cny = bars_by_sec
                    .get(&c.security_id)
                    .and_then(|m| m.get(&day))
                    .map(|b| format!("{:.0}", b.amount));
                let attr = explanations_cache
                    .entry(c.security_id.clone())
                    .or_insert_with(|| SecurityAttributionEntry {
                        security_id: c.security_id.clone(),
                        price: Some(SecurityPriceSnapshot {
                            security_id: c.security_id.clone(),
                            raw_close,
                            adjusted_change: c.t0_ret.map(|v| format!("{:+.4}", v)),
                            amount_cny,
                            activity_status: if c.t0_amount_ratio.is_some_and(|v| v >= 1.5) {
                                "anomaly".into()
                            } else {
                                "normal".into()
                            },
                            residual_status: if c.t0_excess_ret.is_some_and(|v| v.abs() >= 0.03) {
                                "anomaly".into()
                            } else {
                                "normal".into()
                            },
                        }),
                        themes: Vec::new(),
                    });
                attr.themes.push(SecurityThemeLink {
                    theme_id: theme_id.clone(),
                    episode_id: Some(format!("ep:ind:{ind}")),
                    label: format!("{} · {}", c.event_kind.label_zh(), c.title),
                    origin_kind: c.timing_bucket.as_str().into(),
                    membership: c.outcome_tag.as_str().into(),
                    state: Some(state.into()),
                });
            }
        }

        // Keep top 40 most active themes sorted by member_count descending so snapshots stay compact.
        themes_summary.sort_by(|a, b| {
            b.member_count
                .cmp(&a.member_count)
                .then_with(|| a.theme_id.cmp(&b.theme_id))
        });
        themes_summary.truncate(40);

        let market_summary = MarketSummary {
            trade_date: day,
            as_of,
            mode: Mode::Exploratory,
            security_count: day_traded_count[pos],
            anomaly_security_count: day_anomaly_count.get(&day).copied().unwrap_or(0),
            candidate_group_count: themes_summary.len(),
            news_event_count: daily_total_news.get(&day).copied().unwrap_or(0),
            active_theme_count: themes_summary.len(),
            state_distribution,
            unvalidated_disclosure: UNVALIDATED_DISCLOSURE.into(),
        };

        let mut snap = DailySnapshot {
            id: Uuid::new_v4(),
            trade_date: day,
            as_of,
            mode: Mode::Exploratory,
            snapshot_version: 1,
            status: SnapshotStatus::Published,
            data_quality: DataQuality::Complete,
            pipeline_job_id: None,
            input_manifest_id: None,
            report_id: None,
            evidence_run_id: None,
            episode_run_id: None,
            state_run_ids: Vec::new(),
            outcome_run_ids: Vec::new(),
            market_summary,
            themes_summary,
            explanations_cache,
            roles_cache,
            quality_notes: vec![
                "source:event_study_2025_news_kline".into(),
                "current_names_are_hints_exploratory_only".into(),
            ],
            content_hash: String::new(),
            sealed: true,
            published_at: now,
        };
        snap.content_hash = snap.compute_hash()?;
        snapshots.push(snap);
    }
    Ok(snapshots)
}

pub fn event_study_hash<T: Serialize>(value: &T) -> Result<String> {
    content_hash(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_days() -> Vec<NaiveDate> {
        // 25 consecutive weekdays starting 2025-01-02 (skipping Sat/Sun).
        let mut out = Vec::new();
        let mut d = NaiveDate::from_ymd_opt(2025, 1, 2).unwrap();
        while out.len() < 40 {
            let wd = d.weekday();
            if wd != chrono::Weekday::Sat && wd != chrono::Weekday::Sun {
                out.push(d);
            }
            d = d.succ_opt().unwrap();
        }
        out
    }

    use chrono::Datelike;

    #[test]
    fn pit_timing_maps_after_close_and_weekend_to_next_trading_day() {
        let days = sample_days();
        let thu = days[0]; // 2025-01-02 (Thu)
        let fri = days[1]; // 2025-01-03 (Fri)
        let mon = days[2]; // 2025-01-06 (Mon)

        let mk_sh = |d: NaiveDate, h: u32, m: u32| {
            chrono_tz::Asia::Shanghai
                .from_local_datetime(&d.and_hms_opt(h, m, 0).unwrap())
                .single()
                .unwrap()
                .with_timezone(&Utc)
        };

        let (eff, _, b, _) = align_news_session(mk_sh(thu, 8, 30), &days).unwrap();
        assert_eq!((eff, b), (thu, TimingBucket::PreOpen));

        let (eff, _, b, _) = align_news_session(mk_sh(thu, 10, 15), &days).unwrap();
        assert_eq!((eff, b), (thu, TimingBucket::Intraday));

        // 15:00+ on Thursday MUST anchor to Friday, NOT Thursday!
        let (eff, pub_d, b, _) = align_news_session(mk_sh(thu, 15, 5), &days).unwrap();
        assert_eq!((eff, pub_d, b), (fri, thu, TimingBucket::AfterCloseNextDay));

        // Saturday MUST anchor to Monday!
        let sat = NaiveDate::from_ymd_opt(2025, 1, 4).unwrap();
        let (eff, _, b, _) = align_news_session(mk_sh(sat, 12, 0), &days).unwrap();
        assert_eq!((eff, b), (mon, TimingBucket::WeekendHoliday));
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

        // Should match 300750 by name, ignore 688999 before IPO, ignore 7-digit number 1300750.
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

        // Industry / macro phrases & broker research citations MUST NOT false-match!
        let noisy = index.match_text(
            "中信证券研报指出，人形机器人与太阳能发电产业2025年将迎来高速增长",
            d,
        );
        assert!(noisy.is_empty(), "unexpected false match: {noisy:?}");

        // Genuine company announcement subjects or explicit codes MUST still match!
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
    fn build_event_study_preserves_silent_failures_and_builds_m4_and_m5() {
        let days = sample_days();
        let metas = vec![
            SecurityMeta {
                code: "000001.SZ".into(),
                name: "平安银行".into(),
                exchange: "SZ".into(),
                industry: "银行".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2000, 1, 1).unwrap()),
                delist_date: None,
            },
            SecurityMeta {
                code: "300750.SZ".into(),
                name: "宁德时代".into(),
                exchange: "SZ".into(),
                industry: "电池".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2018, 6, 11).unwrap()),
                delist_date: None,
            },
            SecurityMeta {
                code: "600000.SH".into(),
                name: "浦发银行".into(),
                exchange: "SH".into(),
                industry: "银行".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2000, 1, 1).unwrap()),
                delist_date: None,
            },
        ];

        let mut bars_by_sec: HashMap<String, HashMap<NaiveDate, CompactDailyBar>> = HashMap::new();
        for (s_i, m) in metas.iter().enumerate() {
            let mut map = HashMap::new();
            let mut px = 10.0;
            for (d_i, &d) in days.iter().enumerate() {
                // Make 300750 rally after day 15; keep 000001 flat (silent failure sample).
                if s_i == 1 && (15..=22).contains(&d_i) {
                    px *= 1.03;
                } else {
                    px *= 1.001;
                }
                map.insert(
                    d,
                    CompactDailyBar {
                        open: px * 0.995,
                        high: px * 1.01,
                        low: px * 0.99,
                        close: px,
                        adj_factor: 1.0,
                        volume: 100_000,
                        amount: if s_i == 1 && d_i == 15 {
                            50_000_000.0
                        } else {
                            10_000_000.0
                        },
                        turnover: Some(1.5),
                    },
                );
            }
            bars_by_sec.insert(m.code.clone(), map);
        }

        let mk_sh = |d: NaiveDate, h: u32| {
            chrono_tz::Asia::Shanghai
                .from_local_datetime(&d.and_hms_opt(h, 0, 0).unwrap())
                .single()
                .unwrap()
                .with_timezone(&Utc)
        };
        let articles = vec![
            SourceArticleRow {
                public_id: "art-1".into(),
                source: "cls".into(),
                published_at: mk_sh(days[14], 18), // after-close on day 14 -> T0 = day 15
                title: "宁德时代签订50亿元动力电池订单".into(),
                content: "宁德时代宣布签订重大供货合同".into(),
                source_url: None,
            },
            SourceArticleRow {
                public_id: "art-2".into(),
                source: "cls".into(),
                published_at: mk_sh(days[15], 10), // intraday on day 15 -> flat silent sample
                title: "平安银行发布常规业务快讯".into(),
                content: "平安银行披露日常运营进展".into(),
                source_url: None,
            },
        ];

        let out = build_event_study(
            "unit-test",
            days[12],
            days[25],
            &days,
            metas,
            &bars_by_sec,
            &articles,
            Utc::now(),
        )
        .unwrap();

        assert_eq!(out.cases.len(), 2);
        let catl = out
            .cases
            .iter()
            .find(|c| c.security_id == "300750.SZ")
            .unwrap();
        let pab = out
            .cases
            .iter()
            .find(|c| c.security_id == "000001.SZ")
            .unwrap();
        assert_eq!(catl.effective_session, days[15]);
        assert_eq!(catl.timing_bucket, TimingBucket::AfterCloseNextDay);
        assert_eq!(catl.event_kind, StudyEventKind::OrderContract);
        assert!(catl.has_numeric_fact);
        assert_eq!(catl.outcome_tag, OutcomeTag::SustainedRally);
        assert!(catl.kline_window.len() >= 10);

        // Silent/no-reaction failure sample MUST be preserved!
        assert_eq!(pab.outcome_tag, OutcomeTag::SilentNoReaction);
        assert_eq!(out.daily_snapshots.len(), 14);
        assert!(out.daily_snapshots.iter().all(|s| s.verify_hash().is_ok()));
    }
}
