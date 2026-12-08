//! Two-Stage Sector / Concept Catalysis & Intra-Sector Stock-Selection Event Study Engine.
//!
//! Stage 1 (News -> Concept / Industry Board):
//!   - Track 1 (`cls_concept`): 398 public Cailianpress concept boards (with `is_core`, `weight`,
//!     `assoc_desc`) mapped against equal-weighted synthetic concept K-lines (honestly labeled
//!     `current_concept_snapshot` exploratory).
//!   - Track 2 (`sw_industry`): 31 official Shenwan Level-1 industry indices (`801xxx.SL` official
//!     OHLCV K-lines from `index_daily` vs `000985.CSI`, zero concept-inclusion lookahead!).
//!   - Strict PIT timing alignment (`pre_open`, `intraday`, `after_close_next_day`, `weekend_holiday`).
//!   - Preserves all silent/failed sector catalysts without survivorship bias.
//!
//! Stage 2 (Intra-Sector Stock Screening Comparison):
//!   For every catalyzed sector/concept event at T0 post-close (`as_of = T0 16:00 Shanghai`),
//!   evaluates 6 concrete stock-selection tiers strictly out-of-sample on T+1 / T+3 / T+5 / T+10:
//!   1. `sector_equal_weight` (all traded constituents equal weight — sector beta benchmark)
//!   2. `cls_core_stocks` (`is_core = true` pure core constituents — CLS track)
//!   3. `t0_leaders_top3` (T0 volume-backed green-candle top-3 excess return leaders)
//!   4. `t0_midcap_core_top3` (top-3 highest T0 turnover-amount liquid institutional cores)
//!   5. `low_pos_catchup_top3` (non-front-run pre_3d in [-6%, +3%], mild T0 gain [0%, +5%], vol>=1.1x)
//!   6. `direct_news_stocks` (denoised directly-mentioned constituents in the same day's news)
use super::{
    error::{DomainError, Result},
    event_study::{
        CompactDailyBar, EntityIndex, EventCurvePoint, KlineWindowBar, SecurityMeta,
        StudyEventKind, TimingBucket, align_news_session, classify_article,
    },
    m4_splits::{BaselineId, ResearchSampleInput, SplitProtocol, TargetKindM4, TargetSpec},
    m4_validation::ExperimentRunRequest,
    policy::content_hash,
    time::Mode,
};
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use uuid::Uuid;

pub const SECTOR_STUDY_VERSION: &str = "dx-sector-study-v1";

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

    pub fn label_zh(self) -> &'static str {
        match self {
            Self::ClsConcept => "财联社细粒度概念板块 (当前概念快照·探索)",
            Self::SwIndustry => "申万31个官方一级行业指数 (零概念未来函数对照)",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScreenedStockPick {
    pub tier: String,
    pub security_id: String,
    pub security_name: String,
    pub is_core: bool,
    pub pre_ret_3d: Option<f64>,
    pub t0_excess_ret: Option<f64>,
    pub t0_amount_ratio: Option<f64>,
    pub t0_amount_cny: Option<f64>,
    pub fwd_1d_excess: Option<f64>,
    pub fwd_3d_excess: Option<f64>,
    pub fwd_5d_excess: Option<f64>,
    pub fwd_10d_excess: Option<f64>,
    pub assoc_desc: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TierOutcomeMetrics {
    pub picked_count: usize,
    pub fwd_1d_excess: Option<f64>,
    pub fwd_3d_excess: Option<f64>,
    pub fwd_5d_excess: Option<f64>,
    pub fwd_10d_excess: Option<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectorOutcomeTag {
    SustainedTheme,
    OneDayFadeTrap,
    SilentBoard,
    NegativeDrop,
    MildOrMixed,
}

impl SectorOutcomeTag {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SustainedTheme => "sustained_theme",
            Self::OneDayFadeTrap => "one_day_fade_trap",
            Self::SilentBoard => "silent_board",
            Self::NegativeDrop => "negative_drop",
            Self::MildOrMixed => "mild_or_mixed",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SectorCatalystEvent {
    pub event_key: String,
    pub track: SectorTrack,
    pub board_code: String,
    pub board_name: String,
    pub effective_session: NaiveDate,
    pub published_date: NaiveDate,
    pub published_at: DateTime<Utc>,
    pub published_at_shanghai: String,
    pub timing_bucket: TimingBucket,
    pub news_level: String,
    pub primary_topic: String,
    pub event_kind: StudyEventKind,
    pub outcome_tag: SectorOutcomeTag,
    pub article_count: usize,
    pub b_level_count: usize,
    pub matched_keyword: String,
    pub title: String,
    pub content_excerpt: String,
    pub extra_titles: Vec<String>,
    pub member_count_traded: usize,
    pub core_member_count: usize,
    pub t0_up_ratio: Option<f64>,
    pub t0_strong_breadth: usize,
    pub board_streak_days: usize,
    pub pre_ret_3d: Option<f64>,
    pub pre_ret_5d: Option<f64>,
    pub t0_gap_ret: Option<f64>,
    pub t0_intraday_body: Option<f64>,
    pub t0_ret: Option<f64>,
    pub t0_excess_ret: Option<f64>,
    pub t0_amount_ratio: Option<f64>,
    pub fwd_1d_excess: Option<f64>,
    pub fwd_3d_excess: Option<f64>,
    pub fwd_5d_excess: Option<f64>,
    pub fwd_10d_excess: Option<f64>,
    pub kline_window: Vec<KlineWindowBar>,
    pub tier_outcomes: BTreeMap<String, TierOutcomeMetrics>,
    pub screened_picks: Vec<ScreenedStockPick>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TierComparisonRow {
    pub track: String,
    pub tier_key: String,
    pub tier_label: String,
    pub event_count: usize,
    pub fwd_1d_mean_excess: Option<f64>,
    pub fwd_3d_mean_excess: Option<f64>,
    pub fwd_5d_mean_excess: Option<f64>,
    pub fwd_5d_median_excess: Option<f64>,
    pub fwd_10d_mean_excess: Option<f64>,
    pub fwd_5d_hit_rate: Option<f64>,
    pub rally_3pct_rate: f64,
    pub loss_3pct_rate: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SectorSliceRow {
    pub track: String,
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
    pub fwd_5d_hit_rate: Option<f64>,
    pub sustained_rate: f64,
    pub fade_trap_rate: f64,
    pub silent_rate: f64,
    pub curve: Vec<EventCurvePoint>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TopBoardStat {
    pub track: String,
    pub board_code: String,
    pub board_name: String,
    pub event_count: usize,
    pub b_level_events: usize,
    pub t0_mean_excess: Option<f64>,
    pub fwd_5d_mean_excess: Option<f64>,
    pub leaders_5d_mean_excess: Option<f64>,
    pub low_pos_5d_mean_excess: Option<f64>,
    pub sustained_rate: f64,
    pub fade_trap_rate: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TrackSummaryBlock {
    pub track: SectorTrack,
    pub track_label: String,
    pub board_count: usize,
    pub total_events: usize,
    pub outcome_counts: BTreeMap<String, usize>,
    pub overall: SectorSliceRow,
    pub tier_comparison: Vec<TierComparisonRow>,
    pub by_level_and_topic: Vec<SectorSliceRow>,
    pub by_timing: Vec<SectorSliceRow>,
    pub by_pre_runup: Vec<SectorSliceRow>,
    pub by_t0_reaction: Vec<SectorSliceRow>,
    pub by_news_heat: Vec<SectorSliceRow>,
    pub top_boards: Vec<TopBoardStat>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SectorStudySummary {
    pub study_key: String,
    pub version: String,
    pub from_date: NaiveDate,
    pub to_date: NaiveDate,
    pub trading_days: usize,
    pub total_articles_scanned: usize,
    pub cls_concept_track: TrackSummaryBlock,
    pub sw_industry_track: TrackSummaryBlock,
    pub experiment_id: Option<Uuid>,
    pub findings_bullets: Vec<String>,
    pub disclosures: Vec<String>,
    pub generated_at: DateTime<Utc>,
}

pub struct SectorStudyBuildOutput {
    pub summary: SectorStudySummary,
    pub events: Vec<SectorCatalystEvent>,
    pub experiment_request: ExperimentRunRequest,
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
        "AI模型" => &[
            "大模型",
            "DeepSeek",
            "GPT",
            "Claude",
            "Gemini",
            "通义千问",
            "豆包",
        ],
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
        // e.g., 有色·锑 -> only use explicit aliases or full name, never single metal char!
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
    /// ASCII / uppercase keywords (case-insensitive boundary check, e.g. CPO, AI, 6G, HBM, eVTOL).
    ascii_kws: Vec<(String, usize)>,
    /// Chinese / mixed keywords indexed by first 2 chars.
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

    /// Match text against board keywords. Returns `(board_idx, matched_keyword)` capped to avoid noise.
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
        // Check ASCII uppercase tokens with non-ASCII-alphanumeric boundaries.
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

#[derive(Clone, Copy, Default)]
struct StockDayCalc {
    traded: bool,
    amount: f64,
    pre_ret_3d: Option<f64>,
    t0_gap_ret: Option<f64>,
    t0_intraday_body: Option<f64>,
    t0_ret: Option<f64>,
    t0_excess_ret: Option<f64>,
    t0_amount_ratio: Option<f64>,
    fwd_1d_excess: Option<f64>,
    fwd_3d_excess: Option<f64>,
    fwd_5d_excess: Option<f64>,
    fwd_10d_excess: Option<f64>,
}

fn finite_mean(vals: &[f64]) -> Option<f64> {
    let mut s = 0.0;
    let mut n = 0usize;
    for &x in vals {
        if x.is_finite() {
            s += x;
            n += 1;
        }
    }
    if n == 0 { None } else { Some(s / (n as f64)) }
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

fn post_close_as_of(day: NaiveDate) -> DateTime<Utc> {
    chrono_tz::Asia::Shanghai
        .from_local_datetime(&day.and_hms_opt(16, 0, 0).expect("valid"))
        .single()
        .expect("shanghai")
        .with_timezone(&Utc)
}

#[derive(Clone, Copy, Default)]
struct BoardDayPoint {
    open: f64,
    high: f64,
    low: f64,
    close: f64,
    amount: f64,
    daily_ret: Option<f64>,
    excess_ret: Option<f64>,
    gap_ret: Option<f64>,
    intraday_body: Option<f64>,
    amount_ratio: Option<f64>,
    traded_members: usize,
    up_ratio: Option<f64>,
    strong_breadth: usize,
    valid: bool,
}

#[derive(Clone)]
struct PendingBoardEvent {
    earliest_pub: DateTime<Utc>,
    published_date: NaiveDate,
    published_at_shanghai: String,
    timing_bucket: TimingBucket,
    best_level: String,
    primary_topic: String,
    event_kind: StudyEventKind,
    article_count: usize,
    b_level_count: usize,
    matched_keyword: String,
    title: String,
    content_excerpt: String,
    extra_titles: Vec<String>,
    direct_mentioned_secs: BTreeSet<String>,
}

/// Core pure builder for Two-Stage Sector/Concept + 6-Tier Stock-Selection Study.
#[allow(clippy::too_many_arguments)]
pub fn build_sector_study(
    study_key: &str,
    from_date: NaiveDate,
    to_date: NaiveDate,
    open_days: &[NaiveDate],
    securities: Vec<SecurityMeta>,
    bars_by_sec: &HashMap<String, HashMap<NaiveDate, CompactDailyBar>>,
    index_bars: &HashMap<String, HashMap<NaiveDate, IndexDailyBar>>,
    cls_boards: Vec<ConceptBoardDef>,
    articles: &[EnrichedNewsArticle],
    now: DateTime<Utc>,
) -> Result<SectorStudyBuildOutput> {
    if open_days.is_empty() || from_date > to_date {
        return Err(DomainError::invalid(
            "sector_study",
            "valid open_days and from_date <= to_date required",
        ));
    }

    let n_days = open_days.len();
    let day_index: HashMap<NaiveDate, usize> =
        open_days.iter().enumerate().map(|(i, &d)| (d, i)).collect();
    let sec_code_to_idx: HashMap<String, usize> = securities
        .iter()
        .enumerate()
        .map(|(i, m)| (m.code.clone(), i))
        .collect();
    let entity_index = EntityIndex::build(securities.clone());

    // 1. Compute All-A-Share Equal-Weighted Mean return per day (`mkt_eq_mean_ret`).
    // Using the equal-weighted MEAN (never median!) eliminates the ~+1.1%/5d right-skew
    // bias when evaluating equal-weighted sector & stock-selection portfolios, so a
    // random basket of A-shares has strictly 0.00% expected excess return.
    let mut day_rets: Vec<Vec<f64>> = vec![Vec::new(); n_days];
    for bars in bars_by_sec.values() {
        for i in 1..n_days {
            if let (Some(cur), Some(prev)) = (bars.get(&open_days[i]), bars.get(&open_days[i - 1]))
                && cur.is_traded()
                && let (Some(c1), Some(c0)) = (cur.adj_close(), prev.adj_close())
            {
                let r = (c1 / c0) - 1.0;
                if r.is_finite() && r > -0.5 && r < 2.0 {
                    day_rets[i].push(r);
                }
            }
        }
    }
    let mkt_eq_mean_ret: Vec<Option<f64>> = day_rets.iter().map(|v| finite_mean(v)).collect();

    // Official cap-weighted broad-market benchmark (000985.CSI 中证全指) for SW official indices.
    let csi_all_ret: Vec<Option<f64>> = (0..n_days)
        .map(|i| {
            if i == 0 {
                return None;
            }
            if let Some(bm) = index_bars.get("000985.CSI")
                && let (Some(c1), Some(c0)) = (
                    bm.get(&open_days[i]).and_then(|b| b.valid_close()),
                    bm.get(&open_days[i - 1]).and_then(|b| b.valid_close()),
                )
            {
                return Some((c1 / c0) - 1.0);
            }
            mkt_eq_mean_ret[i]
        })
        .collect();

    let cum_bench = |bench: &[Option<f64>], a: usize, b: usize| -> Option<f64> {
        if a >= b || b >= n_days {
            return None;
        }
        let mut prod = 1.0;
        for &r_opt in &bench[(a + 1)..=b] {
            prod *= 1.0 + r_opt?;
        }
        Some(prod - 1.0)
    };

    // 2. Precompute flat StockDayCalc table (`n_secs * n_days`) ONCE for blazing fast Stage 2 screening!
    let n_secs = securities.len();
    let mut calc_grid = vec![StockDayCalc::default(); n_secs * n_days];
    for (s_idx, meta) in securities.iter().enumerate() {
        let Some(bars) = bars_by_sec.get(&meta.code) else {
            continue;
        };
        let row_off = s_idx * n_days;
        let mut adj_closes: Vec<Option<f64>> = vec![None; n_days];
        let mut amounts: Vec<f64> = vec![0.0; n_days];
        let mut traded_flags: Vec<bool> = vec![false; n_days];
        for (i, &d) in open_days.iter().enumerate() {
            if let Some(b) = bars.get(&d)
                && b.is_traded()
                && let Some(ac) = b.adj_close()
            {
                adj_closes[i] = Some(ac);
                amounts[i] = if b.amount.is_finite() { b.amount } else { 0.0 };
                traded_flags[i] = true;
            }
        }
        for i in 0..n_days {
            if !traded_flags[i] {
                continue;
            }
            let b = &bars[&open_days[i]];
            let ac = adj_closes[i].expect("traded");
            let mut st = StockDayCalc {
                traded: true,
                amount: amounts[i],
                ..Default::default()
            };
            if i > 0
                && let Some(c_prev) = adj_closes[i - 1]
            {
                let r = (ac / c_prev) - 1.0;
                st.t0_ret = Some(r);
                st.t0_excess_ret = mkt_eq_mean_ret[i].map(|m| r - m);
                st.t0_gap_ret = b.adj_open().map(|o| (o / c_prev) - 1.0);
                st.t0_intraday_body = b.adj_open().map(|o| (ac / o) - 1.0);
                if i > 3
                    && let Some(c_m4) = adj_closes[i - 4]
                {
                    st.pre_ret_3d = Some((c_prev / c_m4) - 1.0);
                }
            }
            // 20-day amount ratio
            let start = i.saturating_sub(20);
            let mut hist_amt = Vec::with_capacity(20);
            for j in start..i {
                if traded_flags[j] && amounts[j] > 0.0 {
                    hist_amt.push(amounts[j]);
                }
            }
            if hist_amt.len() >= 10
                && let Some(med) = finite_median(&hist_amt)
                && med > 0.0
                && amounts[i] > 0.0
            {
                st.t0_amount_ratio = Some(amounts[i] / med);
            }
            // Forward excess returns vs All-A-Share equal-weighted mean (0% random-basket baseline)
            let fwd = |h: usize| -> Option<f64> {
                let target = i + h;
                if target >= n_days {
                    return None;
                }
                let c_end = adj_closes[target]?;
                let sr = (c_end / ac) - 1.0;
                let mr = cum_bench(&mkt_eq_mean_ret, i, target)?;
                Some(sr - mr)
            };
            st.fwd_1d_excess = fwd(1);
            st.fwd_3d_excess = fwd(3);
            st.fwd_5d_excess = fwd(5);
            st.fwd_10d_excess = fwd(10);
            calc_grid[row_off + i] = st;
        }
    }

    // 3. Build Track 2 (31 official Shenwan Level-1 industries) board definitions from `stock_info`.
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
        if members.is_empty() {
            continue;
        }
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

    let cls_index = BoardKeywordIndex::build(cls_boards, None);
    let sw_index = BoardKeywordIndex::build(sw_boards, Some(&sw_kw_map));

    let target_days: Vec<NaiveDate> = open_days
        .iter()
        .copied()
        .filter(|&d| d >= from_date && d <= to_date)
        .collect();

    // Helper: run one complete track (synthetic or official index K-lines + news matching + Stage-2 screening).
    let run_track = |track: SectorTrack,
                     b_index: &BoardKeywordIndex,
                     bench_ret: &[Option<f64>]|
     -> (TrackSummaryBlock, Vec<SectorCatalystEvent>) {
        // 3a. Compute daily board K-line series for every board in this track.
        let mut board_series: Vec<Vec<BoardDayPoint>> = Vec::with_capacity(b_index.boards.len());
        let mut board_member_indices: Vec<Vec<(usize, &ConceptMemberInfo)>> =
            Vec::with_capacity(b_index.boards.len());

        for b in &b_index.boards {
            let mems: Vec<(usize, &ConceptMemberInfo)> = b
                .members
                .iter()
                .filter_map(|m| sec_code_to_idx.get(&m.code).map(|&si| (si, m)))
                .collect();
            let mut series = vec![BoardDayPoint::default(); n_days];
            let official_bars = b
                .official_index_code
                .as_deref()
                .and_then(|code| index_bars.get(code));

            let mut synth_close = 100.0;
            for i in 0..n_days {
                let d = open_days[i];
                let mut sum_ret = 0.0;
                let mut cnt_ret = 0usize;
                let mut sum_gap = 0.0;
                let mut cnt_gap = 0usize;
                let mut sum_body = 0.0;
                let mut cnt_body = 0usize;
                let mut total_amt = 0.0;
                let mut traded_n = 0usize;
                let mut up_n = 0usize;
                let mut strong_n = 0usize;

                for &(si, _) in &mems {
                    let meta = &securities[si];
                    if meta.list_date.is_some_and(|ld| ld > d)
                        || meta.delist_date.is_some_and(|dd| dd < d)
                    {
                        continue;
                    }
                    let st = &calc_grid[si * n_days + i];
                    if !st.traded {
                        continue;
                    }
                    traded_n += 1;
                    total_amt += st.amount;
                    if let Some(r) = st.t0_ret {
                        sum_ret += r;
                        cnt_ret += 1;
                        if r > 0.0 {
                            up_n += 1;
                        }
                    }
                    if let Some(g) = st.t0_gap_ret {
                        sum_gap += g;
                        cnt_gap += 1;
                    }
                    if let Some(bd) = st.t0_intraday_body {
                        sum_body += bd;
                        cnt_body += 1;
                    }
                    if st.t0_excess_ret.is_some_and(|e| e >= 0.03)
                        && st.t0_amount_ratio.unwrap_or(0.0) >= 1.5
                    {
                        strong_n += 1;
                    }
                }

                let up_ratio = if cnt_ret > 0 {
                    Some((up_n as f64) / (cnt_ret as f64))
                } else {
                    None
                };

                if let Some(ob_map) = official_bars
                    && let Some(ob) = ob_map.get(&d)
                    && let Some(c_now) = ob.valid_close()
                {
                    let prev_c = if i > 0 {
                        ob_map.get(&open_days[i - 1]).and_then(|p| p.valid_close())
                    } else {
                        None
                    };
                    let d_ret = prev_c.map(|p| (c_now / p) - 1.0);
                    let ex_ret = d_ret.zip(bench_ret[i]).map(|(r, bm)| r - bm);
                    let gap = prev_c
                        .filter(|_| ob.open.is_finite() && ob.open > 0.0)
                        .map(|p| (ob.open / p) - 1.0);
                    let body = if ob.open.is_finite() && ob.open > 0.0 {
                        Some((c_now / ob.open) - 1.0)
                    } else {
                        None
                    };
                    series[i] = BoardDayPoint {
                        open: ob.open,
                        high: ob.high,
                        low: ob.low,
                        close: c_now,
                        amount: if ob.amount.is_finite() && ob.amount > 0.0 {
                            ob.amount
                        } else {
                            total_amt
                        },
                        daily_ret: d_ret,
                        excess_ret: ex_ret,
                        gap_ret: gap,
                        intraday_body: body,
                        amount_ratio: None,
                        traded_members: traded_n,
                        up_ratio,
                        strong_breadth: strong_n,
                        valid: true,
                    };
                } else if cnt_ret >= 2 {
                    let d_ret = sum_ret / (cnt_ret as f64);
                    let gap = if cnt_gap > 0 {
                        sum_gap / (cnt_gap as f64)
                    } else {
                        0.0
                    };
                    let body = if cnt_body > 0 {
                        sum_body / (cnt_body as f64)
                    } else {
                        d_ret
                    };
                    let prev_close = synth_close;
                    let open = prev_close * (1.0 + gap);
                    let close = prev_close * (1.0 + d_ret);
                    let high = open.max(close) * 1.005;
                    let low = open.min(close) * 0.995;
                    synth_close = close.max(1.0);
                    series[i] = BoardDayPoint {
                        open,
                        high,
                        low,
                        close,
                        amount: total_amt,
                        daily_ret: Some(d_ret),
                        excess_ret: bench_ret[i].map(|bm| d_ret - bm),
                        gap_ret: Some(gap),
                        intraday_body: Some(body),
                        amount_ratio: None,
                        traded_members: traded_n,
                        up_ratio,
                        strong_breadth: strong_n,
                        valid: true,
                    };
                }
            }
            // Compute 20-day board amount ratio
            for i in 0..n_days {
                if !series[i].valid || series[i].amount <= 0.0 {
                    continue;
                }
                let start = i.saturating_sub(20);
                let hist: Vec<f64> = series[start..i]
                    .iter()
                    .filter(|p| p.valid && p.amount > 0.0)
                    .map(|p| p.amount)
                    .collect();
                if hist.len() >= 10
                    && let Some(med) = finite_median(&hist)
                    && med > 0.0
                {
                    series[i].amount_ratio = Some(series[i].amount / med);
                }
            }
            board_series.push(series);
            board_member_indices.push(mems);
        }

        // 3b. Scan articles -> match boards (title ALWAYS scanned; content scanned for B-level news
        //     to keep signal-to-noise high while retaining all silent headline/B-level catalysts).
        let mut pending: BTreeMap<(NaiveDate, usize), PendingBoardEvent> = BTreeMap::new();
        for art in articles {
            let Some((eff_session, pub_date, timing, pub_sh)) =
                align_news_session(art.published_at, open_days)
            else {
                continue;
            };
            if eff_session < from_date || eff_session > to_date {
                continue;
            }
            let is_b = art.level.eq_ignore_ascii_case("B") || art.level.eq_ignore_ascii_case("A");
            let scan_text = if is_b {
                format!(
                    "{}\n{}",
                    art.title,
                    art.content.chars().take(280).collect::<String>()
                )
            } else {
                art.title.clone()
            };
            let matched = b_index.match_text(&scan_text);
            if matched.is_empty() || matched.len() > 6 {
                // Skip giant macro roundups hitting >6 unrelated boards at once.
                continue;
            }
            let (kind, _) = classify_article(&art.title, &art.content);
            // Also run denoised entity matcher to record any directly-mentioned constituent stocks.
            let combined_for_sec = format!(
                "{}\n{}",
                art.title,
                art.content.chars().take(600).collect::<String>()
            );
            let direct_secs: Vec<String> = entity_index
                .match_text(&combined_for_sec, eff_session)
                .into_iter()
                .map(|(si, _)| entity_index.meta(si).code.clone())
                .collect();

            let title_trim: String = art.title.trim().chars().take(160).collect();
            let content_trim: String = art.content.trim().chars().take(420).collect();

            for (b_idx, kw) in matched {
                let entry = pending.entry((eff_session, b_idx));
                match entry {
                    std::collections::btree_map::Entry::Vacant(v) => {
                        let mut dset = BTreeSet::new();
                        for code in &direct_secs {
                            dset.insert(code.clone());
                        }
                        v.insert(PendingBoardEvent {
                            earliest_pub: art.published_at,
                            published_date: pub_date,
                            published_at_shanghai: pub_sh.clone(),
                            timing_bucket: timing,
                            best_level: if is_b { "B".into() } else { "C".into() },
                            primary_topic: art.primary_topic.clone(),
                            event_kind: kind,
                            article_count: 1,
                            b_level_count: usize::from(is_b),
                            matched_keyword: kw,
                            title: title_trim.clone(),
                            content_excerpt: content_trim.clone(),
                            extra_titles: Vec::new(),
                            direct_mentioned_secs: dset,
                        });
                    }
                    std::collections::btree_map::Entry::Occupied(mut o) => {
                        let cur = o.get_mut();
                        cur.article_count += 1;
                        if is_b {
                            cur.b_level_count += 1;
                        }
                        for code in &direct_secs {
                            cur.direct_mentioned_secs.insert(code.clone());
                        }
                        if kind.priority() < cur.event_kind.priority() {
                            cur.event_kind = kind;
                        }
                        let prefer_new = (is_b && cur.best_level != "B")
                            || (is_b == (cur.best_level == "B")
                                && art.published_at < cur.earliest_pub);
                        if prefer_new {
                            let old_title = std::mem::replace(&mut cur.title, title_trim.clone());
                            if cur.extra_titles.len() < 4 && !cur.extra_titles.contains(&old_title)
                            {
                                cur.extra_titles.push(old_title);
                            }
                            cur.earliest_pub = art.published_at;
                            cur.published_date = pub_date;
                            cur.published_at_shanghai = pub_sh.clone();
                            cur.timing_bucket = timing;
                            cur.best_level = if is_b { "B".into() } else { "C".into() };
                            cur.primary_topic = art.primary_topic.clone();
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

        // 3c. Compute consecutive news/active streak per board strictly up to each day.
        let mut board_streak: HashMap<(NaiveDate, usize), usize> = HashMap::new();
        let mut running_streak = vec![0usize; b_index.boards.len()];
        for &d in &target_days {
            let pos = day_index[&d];
            for b_idx in 0..b_index.boards.len() {
                let has_news = pending.contains_key(&(d, b_idx));
                let strong_day = board_series[b_idx][pos]
                    .excess_ret
                    .is_some_and(|e| e >= 0.012);
                if has_news || strong_day {
                    running_streak[b_idx] += 1;
                    board_streak.insert((d, b_idx), running_streak[b_idx]);
                } else {
                    running_streak[b_idx] = 0;
                }
            }
        }

        // 3d. Materialize every SectorCatalystEvent + Stage-2 6-tier stock screening!
        let mut events = Vec::with_capacity(pending.len());
        for ((eff_session, b_idx), ev) in pending {
            let Some(&t0_pos) = day_index.get(&eff_session) else {
                continue;
            };
            if t0_pos == 0 {
                continue;
            }
            let board = &b_index.boards[b_idx];
            let series = &board_series[b_idx];
            let t0_pt = &series[t0_pos];
            let prev_pt = &series[t0_pos - 1];
            if !t0_pt.valid || !prev_pt.valid {
                continue;
            }

            let c_prev = prev_pt.close;
            let c_t0 = t0_pt.close;
            let pre_k = |k: usize| -> Option<f64> {
                if t0_pos <= k || !series[t0_pos - 1 - k].valid {
                    return None;
                }
                Some((c_prev / series[t0_pos - 1 - k].close) - 1.0)
            };
            let fwd_h = |h: usize| -> Option<f64> {
                let tp = t0_pos + h;
                if tp >= n_days || !series[tp].valid {
                    return None;
                }
                let r = (series[tp].close / c_t0) - 1.0;
                let bm = cum_bench(bench_ret, t0_pos, tp)?;
                Some(r - bm)
            };

            let pre_ret_3d = pre_k(3);
            let pre_ret_5d = pre_k(5);
            let fwd_1d = fwd_h(1);
            let fwd_3d = fwd_h(3);
            let fwd_5d = fwd_h(5);
            let fwd_10d = fwd_h(10);

            // Build T-5..T+10 board K-line window anchored at T-1 = 0.0%.
            let mut kline_window = Vec::with_capacity(16);
            for rel in -5i32..=10i32 {
                let pos_i = (t0_pos as i32) + rel;
                if pos_i < 0 || (pos_i as usize) >= n_days {
                    continue;
                }
                let pos = pos_i as usize;
                let pt = &series[pos];
                let cum_ex = if !pt.valid {
                    None
                } else if rel == -1 {
                    Some(0.0)
                } else {
                    let t_m1 = t0_pos - 1;
                    if pos > t_m1 {
                        cum_bench(bench_ret, t_m1, pos).map(|bm| ((pt.close / c_prev) - 1.0) - bm)
                    } else {
                        cum_bench(bench_ret, pos, t_m1)
                            .map(|bm| -(((c_prev / pt.close) - 1.0) - bm))
                    }
                };
                kline_window.push(KlineWindowBar {
                    rel_day: rel,
                    session_date: open_days[pos],
                    open: if pt.valid {
                        Some(round6(pt.open))
                    } else {
                        None
                    },
                    high: if pt.valid {
                        Some(round6(pt.high))
                    } else {
                        None
                    },
                    low: if pt.valid { Some(round6(pt.low)) } else { None },
                    close: if pt.valid {
                        Some(round6(pt.close))
                    } else {
                        None
                    },
                    volume: pt.traded_members as i64,
                    amount: if pt.valid {
                        Some(round6(pt.amount))
                    } else {
                        None
                    },
                    daily_ret: round_opt(pt.daily_ret),
                    market_ret: round_opt(bench_ret[pos]),
                    excess_ret: round_opt(pt.excess_ret),
                    cum_excess_from_t_minus_1: round_opt(cum_ex),
                    amount_ratio: round_opt(pt.amount_ratio),
                    traded: pt.valid,
                });
            }

            // Stage 2: Screen constituents at T0 post-close across 6 concrete selection tiers!
            let mems = &board_member_indices[b_idx];
            let mut active_mems: Vec<(usize, &ConceptMemberInfo, StockDayCalc)> = Vec::new();
            let mut core_count = 0usize;
            for &(si, mi) in mems {
                let meta = &securities[si];
                if meta.list_date.is_some_and(|ld| ld > eff_session)
                    || meta.delist_date.is_some_and(|dd| dd < eff_session)
                {
                    continue;
                }
                let st = calc_grid[si * n_days + t0_pos];
                if !st.traded {
                    continue;
                }
                if mi.is_core {
                    core_count += 1;
                }
                active_mems.push((si, mi, st));
            }

            let eval_tier =
                |picks: &[(usize, &ConceptMemberInfo, StockDayCalc)]| -> TierOutcomeMetrics {
                    let f1: Vec<f64> = picks.iter().filter_map(|p| p.2.fwd_1d_excess).collect();
                    let f3: Vec<f64> = picks.iter().filter_map(|p| p.2.fwd_3d_excess).collect();
                    let f5: Vec<f64> = picks.iter().filter_map(|p| p.2.fwd_5d_excess).collect();
                    let f10: Vec<f64> = picks.iter().filter_map(|p| p.2.fwd_10d_excess).collect();
                    TierOutcomeMetrics {
                        picked_count: picks.len(),
                        fwd_1d_excess: round_opt(finite_mean(&f1)),
                        fwd_3d_excess: round_opt(finite_mean(&f3)),
                        fwd_5d_excess: round_opt(finite_mean(&f5)),
                        fwd_10d_excess: round_opt(finite_mean(&f10)),
                    }
                };

            let mut tier_outcomes = BTreeMap::new();
            let mut screened_picks = Vec::new();

            // Tier 1: Sector Equal Weight (all traded constituents)
            tier_outcomes.insert("sector_equal_weight".into(), eval_tier(&active_mems));

            // Tier 2: CLS Official Core Stocks (`is_core == true`)
            let core_picks: Vec<_> = active_mems
                .iter()
                .filter(|p| p.1.is_core)
                .copied()
                .collect();
            if !core_picks.is_empty() {
                tier_outcomes.insert("cls_core_stocks".into(), eval_tier(&core_picks));
            }

            // Tier 3: T0 Leaders Top 3 (volume-backed green candle highest T0 excess return)
            let mut leaders: Vec<_> = active_mems
                .iter()
                .filter(|p| {
                    p.2.t0_excess_ret.is_some_and(|e| e >= 0.015)
                        && p.2.t0_intraday_body.is_some_and(|bd| bd >= 0.0)
                        && p.2.t0_amount_ratio.unwrap_or(0.0) >= 1.2
                })
                .copied()
                .collect();
            leaders.sort_by(|a, b| {
                b.2.t0_excess_ret
                    .unwrap_or(-99.0)
                    .total_cmp(&a.2.t0_excess_ret.unwrap_or(-99.0))
            });
            leaders.truncate(3);
            if !leaders.is_empty() {
                tier_outcomes.insert("t0_leaders_top3".into(), eval_tier(&leaders));
            }

            // Tier 4: T0 Liquid Institutional Core Top 3 (highest turnover amount & not crashing)
            let mut midcaps: Vec<_> = active_mems
                .iter()
                .filter(|p| p.2.amount > 0.0 && p.2.t0_excess_ret.is_some_and(|e| e >= -0.02))
                .copied()
                .collect();
            midcaps.sort_by(|a, b| b.2.amount.total_cmp(&a.2.amount));
            midcaps.truncate(3);
            if !midcaps.is_empty() {
                tier_outcomes.insert("t0_midcap_core_top3".into(), eval_tier(&midcaps));
            }

            // Tier 5: Non-Front-Run Low-Position Catch-Up Top 3
            // (pre_ret_3d in [-6%, +3%], mild T0 excess [0%, +5%], mild volume >= 1.1x)
            let mut low_pos: Vec<_> = active_mems
                .iter()
                .filter(|p| {
                    p.2.pre_ret_3d
                        .is_some_and(|pr| (-0.06..=0.03).contains(&pr))
                        && p.2.t0_excess_ret.is_some_and(|e| (0.0..=0.05).contains(&e))
                        && p.2.t0_amount_ratio.unwrap_or(0.0) >= 1.1
                })
                .copied()
                .collect();
            low_pos.sort_by(|a, b| {
                b.2.t0_amount_ratio
                    .unwrap_or(0.0)
                    .total_cmp(&a.2.t0_amount_ratio.unwrap_or(0.0))
            });
            low_pos.truncate(3);
            if !low_pos.is_empty() {
                tier_outcomes.insert("low_pos_catchup_top3".into(), eval_tier(&low_pos));
            }

            // Tier 6: Directly mentioned stocks inside this board (denoised entity matcher)
            let direct_picks: Vec<_> = active_mems
                .iter()
                .filter(|p| ev.direct_mentioned_secs.contains(&securities[p.0].code))
                .copied()
                .collect();
            if !direct_picks.is_empty() {
                tier_outcomes.insert("direct_news_stocks".into(), eval_tier(&direct_picks));
            }

            // Also capture 2 worst/silent laggards so UI shows real contrasting failures inside the board!
            let mut laggards: Vec<_> = active_mems
                .iter()
                .filter(|p| p.2.t0_excess_ret.is_some_and(|e| e <= 0.005))
                .copied()
                .collect();
            laggards.sort_by(|a, b| {
                a.2.fwd_5d_excess
                    .unwrap_or(0.0)
                    .total_cmp(&b.2.fwd_5d_excess.unwrap_or(0.0))
            });
            laggards.truncate(2);

            let push_picks =
                |out: &mut Vec<ScreenedStockPick>,
                 tier: &str,
                 slice: &[(usize, &ConceptMemberInfo, StockDayCalc)]| {
                    for &(si, mi, st) in slice {
                        let meta = &securities[si];
                        out.push(ScreenedStockPick {
                            tier: tier.into(),
                            security_id: meta.code.clone(),
                            security_name: meta.name.clone(),
                            is_core: mi.is_core,
                            pre_ret_3d: round_opt(st.pre_ret_3d),
                            t0_excess_ret: round_opt(st.t0_excess_ret),
                            t0_amount_ratio: round_opt(st.t0_amount_ratio),
                            t0_amount_cny: Some(round6(st.amount)),
                            fwd_1d_excess: round_opt(st.fwd_1d_excess),
                            fwd_3d_excess: round_opt(st.fwd_3d_excess),
                            fwd_5d_excess: round_opt(st.fwd_5d_excess),
                            fwd_10d_excess: round_opt(st.fwd_10d_excess),
                            assoc_desc: mi.assoc_desc.clone(),
                        });
                    }
                };
            push_picks(&mut screened_picks, "t0_leaders_top3", &leaders);
            push_picks(&mut screened_picks, "low_pos_catchup_top3", &low_pos);
            push_picks(&mut screened_picks, "t0_midcap_core_top3", &midcaps);
            push_picks(
                &mut screened_picks,
                "direct_news_stocks",
                &direct_picks.iter().take(3).copied().collect::<Vec<_>>(),
            );
            if !core_picks.is_empty() {
                let mut top_core = core_picks.clone();
                top_core.sort_by(|a, b| {
                    b.2.t0_excess_ret
                        .unwrap_or(-99.0)
                        .total_cmp(&a.2.t0_excess_ret.unwrap_or(-99.0))
                });
                top_core.truncate(3);
                push_picks(&mut screened_picks, "cls_core_stocks", &top_core);
            }
            push_picks(&mut screened_picks, "laggard_contrast", &laggards);

            let outcome_tag = classify_sector_outcome(
                t0_pt.excess_ret,
                t0_pt.gap_ret,
                t0_pt.amount_ratio,
                fwd_5d,
            );

            events.push(SectorCatalystEvent {
                event_key: format!("{}:{}:{}", track.as_str(), eff_session, board.board_code),
                track,
                board_code: board.board_code.clone(),
                board_name: board.board_name.clone(),
                effective_session: eff_session,
                published_date: ev.published_date,
                published_at: ev.earliest_pub,
                published_at_shanghai: ev.published_at_shanghai,
                timing_bucket: ev.timing_bucket,
                news_level: ev.best_level,
                primary_topic: ev.primary_topic,
                event_kind: ev.event_kind,
                outcome_tag,
                article_count: ev.article_count,
                b_level_count: ev.b_level_count,
                matched_keyword: ev.matched_keyword,
                title: ev.title,
                content_excerpt: ev.content_excerpt,
                extra_titles: ev.extra_titles,
                member_count_traded: active_mems.len(),
                core_member_count: core_count,
                t0_up_ratio: round_opt(t0_pt.up_ratio),
                t0_strong_breadth: t0_pt.strong_breadth,
                board_streak_days: board_streak
                    .get(&(eff_session, b_idx))
                    .copied()
                    .unwrap_or(1),
                pre_ret_3d: round_opt(pre_ret_3d),
                pre_ret_5d: round_opt(pre_ret_5d),
                t0_gap_ret: round_opt(t0_pt.gap_ret),
                t0_intraday_body: round_opt(t0_pt.intraday_body),
                t0_ret: round_opt(t0_pt.daily_ret),
                t0_excess_ret: round_opt(t0_pt.excess_ret),
                t0_amount_ratio: round_opt(t0_pt.amount_ratio),
                fwd_1d_excess: round_opt(fwd_1d),
                fwd_3d_excess: round_opt(fwd_3d),
                fwd_5d_excess: round_opt(fwd_5d),
                fwd_10d_excess: round_opt(fwd_10d),
                kline_window,
                tier_outcomes,
                screened_picks,
            });
        }

        let block = summarize_track(track, b_index.boards.len(), &events);
        (block, events)
    };

    let (cls_block, mut cls_events) =
        run_track(SectorTrack::ClsConcept, &cls_index, &mkt_eq_mean_ret);
    let (sw_block, sw_events) = run_track(SectorTrack::SwIndustry, &sw_index, &csi_all_ret);

    // Build M4 Out-of-Sample Experiment on CLS concept track (falling back to SW if CLS empty).
    let m4_events = if cls_events.len() >= 100 {
        &cls_events
    } else {
        &sw_events
    };
    let experiment_request = build_sector_m4_request(
        study_key,
        from_date,
        to_date,
        &target_days,
        m4_events,
        open_days,
        &day_index,
    )?;

    let findings_bullets = synthesize_sector_findings(&cls_block, &sw_block);
    cls_events.extend(sw_events);

    let summary = SectorStudySummary {
        study_key: study_key.into(),
        version: SECTOR_STUDY_VERSION.into(),
        from_date,
        to_date,
        trading_days: target_days.len(),
        total_articles_scanned: articles.len(),
        cls_concept_track: cls_block,
        sw_industry_track: sw_block,
        experiment_id: None,
        findings_bullets,
        disclosures: vec![
            "dual_track_honesty: 轨道1(财联社398概念板块)基于2026-12公开静态快照，存在概念事后纳入偏误，属exploratory_only；轨道2(申万31官方一级行业指数801xxx.SL)完全无概念纳入未来函数，用于交叉验证。".into(),
            "strict_pit_timing: 15:00后及休市日新闻严格锚定至下一交易日T0，所有6档选股均仅使用T0收盘时点已知特征，评估T+1/3/5/10样本外表现。".into(),
            "benchmark_fairness: 概念等权指数与所有6档等权选股组合均严格对标全A股等权均值(mkt_eq_mean_ret，消除均值vs中位数右偏虚增，随机选股期望超额严格为0.00%)；申万官方市值加权行业指数严格对标官方中证全指(000985.CSI)。".into(),
            "zero_survivorship_bias: 完整保留板块无反应(哑火)及高开低走一日游失败样本，并对比每个事件下的后排反例。".into(),
        ],
        generated_at: now,
    };

    Ok(SectorStudyBuildOutput {
        summary,
        events: cls_events,
        experiment_request,
    })
}

fn classify_sector_outcome(
    t0_excess: Option<f64>,
    t0_gap: Option<f64>,
    t0_amt_ratio: Option<f64>,
    fwd_5d: Option<f64>,
) -> SectorOutcomeTag {
    let t0e = t0_excess.unwrap_or(0.0);
    let t0g = t0_gap.unwrap_or(0.0);
    let f5 = fwd_5d.unwrap_or(0.0);
    let vol = t0_amt_ratio.unwrap_or(1.0);
    if fwd_5d.is_some_and(|v| v >= 0.02) {
        SectorOutcomeTag::SustainedTheme
    } else if (t0e >= 0.012 || t0g >= 0.01) && fwd_5d.is_some_and(|v| v <= -0.015) {
        SectorOutcomeTag::OneDayFadeTrap
    } else if t0e.abs() < 0.01 && vol < 1.25 && f5.abs() < 0.02 {
        SectorOutcomeTag::SilentBoard
    } else if fwd_5d.is_some_and(|v| v <= -0.02) {
        SectorOutcomeTag::NegativeDrop
    } else {
        SectorOutcomeTag::MildOrMixed
    }
}

fn compute_sector_slice(
    track: SectorTrack,
    dimension: &str,
    bucket_key: &str,
    label: &str,
    evs: &[&SectorCatalystEvent],
    total: usize,
) -> SectorSliceRow {
    let n = evs.len();
    let t0s: Vec<f64> = evs.iter().filter_map(|e| e.t0_excess_ret).collect();
    let gaps: Vec<f64> = evs.iter().filter_map(|e| e.t0_gap_ret).collect();
    let bodies: Vec<f64> = evs.iter().filter_map(|e| e.t0_intraday_body).collect();
    let f1: Vec<f64> = evs.iter().filter_map(|e| e.fwd_1d_excess).collect();
    let f3: Vec<f64> = evs.iter().filter_map(|e| e.fwd_3d_excess).collect();
    let f5: Vec<f64> = evs.iter().filter_map(|e| e.fwd_5d_excess).collect();
    let f10: Vec<f64> = evs.iter().filter_map(|e| e.fwd_10d_excess).collect();

    let hit5 = if f5.is_empty() {
        None
    } else {
        Some(round6(
            (f5.iter().filter(|&&v| v > 0.0).count() as f64) / (f5.len() as f64),
        ))
    };
    let rate = |tag: SectorOutcomeTag| -> f64 {
        if n == 0 {
            0.0
        } else {
            round6((evs.iter().filter(|e| e.outcome_tag == tag).count() as f64) / (n as f64))
        }
    };

    let mut curve = Vec::with_capacity(16);
    for rel in -5i32..=10i32 {
        let vals: Vec<f64> = evs
            .iter()
            .filter_map(|e| {
                e.kline_window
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

    SectorSliceRow {
        track: track.as_str().into(),
        dimension: dimension.into(),
        bucket_key: bucket_key.into(),
        label: label.into(),
        count: n,
        pct_of_total: if total == 0 {
            0.0
        } else {
            round6((n as f64) / (total as f64))
        },
        t0_mean_excess: round_opt(finite_mean(&t0s)),
        t0_median_excess: round_opt(finite_median(&t0s)),
        t0_gap_mean: round_opt(finite_mean(&gaps)),
        t0_intraday_body_mean: round_opt(finite_mean(&bodies)),
        fwd_1d_mean_excess: round_opt(finite_mean(&f1)),
        fwd_3d_mean_excess: round_opt(finite_mean(&f3)),
        fwd_5d_mean_excess: round_opt(finite_mean(&f5)),
        fwd_10d_mean_excess: round_opt(finite_mean(&f10)),
        fwd_5d_hit_rate: hit5,
        sustained_rate: rate(SectorOutcomeTag::SustainedTheme),
        fade_trap_rate: rate(SectorOutcomeTag::OneDayFadeTrap),
        silent_rate: rate(SectorOutcomeTag::SilentBoard),
        curve,
    }
}

type SectorPred<'a> = (&'a str, &'a str, fn(&SectorCatalystEvent) -> bool);

fn summarize_track(
    track: SectorTrack,
    board_count: usize,
    events: &[SectorCatalystEvent],
) -> TrackSummaryBlock {
    let total = events.len();
    let mut outcome_counts = BTreeMap::new();
    for e in events {
        *outcome_counts
            .entry(e.outcome_tag.as_str().to_string())
            .or_insert(0) += 1;
    }
    let all_refs: Vec<&SectorCatalystEvent> = events.iter().collect();
    let overall = compute_sector_slice(
        track,
        "overall",
        "all",
        "全部板块催化事件",
        &all_refs,
        total,
    );

    // Stage 2: 6-Tier Stock Selection Comparison across all events in this track!
    let tier_defs = [
        ("sector_equal_weight", "① 板块全池等权 (Beta基准)"),
        ("cls_core_stocks", "② 官方核心成分股 (is_core=true)"),
        ("t0_leaders_top3", "③ 首日领涨龙头 Top3 (放量收阳最强)"),
        ("t0_midcap_core_top3", "④ 大容量中军 Top3 (成交额最大)"),
        (
            "low_pos_catchup_top3",
            "⑤ 未抢跑低位补涨 Top3 (前3日横盘+温和放量)",
        ),
        ("direct_news_stocks", "⑥ 新闻直点标的 (去噪精确命中)"),
    ];
    let mut tier_comparison = Vec::new();
    for (t_key, t_label) in tier_defs {
        let matched: Vec<&TierOutcomeMetrics> = events
            .iter()
            .filter_map(|e| e.tier_outcomes.get(t_key))
            .filter(|m| m.picked_count > 0)
            .collect();
        if matched.is_empty() {
            continue;
        }
        let f1: Vec<f64> = matched.iter().filter_map(|m| m.fwd_1d_excess).collect();
        let f3: Vec<f64> = matched.iter().filter_map(|m| m.fwd_3d_excess).collect();
        let f5: Vec<f64> = matched.iter().filter_map(|m| m.fwd_5d_excess).collect();
        let f10: Vec<f64> = matched.iter().filter_map(|m| m.fwd_10d_excess).collect();
        let n5 = f5.len();
        tier_comparison.push(TierComparisonRow {
            track: track.as_str().into(),
            tier_key: t_key.into(),
            tier_label: t_label.into(),
            event_count: matched.len(),
            fwd_1d_mean_excess: round_opt(finite_mean(&f1)),
            fwd_3d_mean_excess: round_opt(finite_mean(&f3)),
            fwd_5d_mean_excess: round_opt(finite_mean(&f5)),
            fwd_5d_median_excess: round_opt(finite_median(&f5)),
            fwd_10d_mean_excess: round_opt(finite_mean(&f10)),
            fwd_5d_hit_rate: if n5 == 0 {
                None
            } else {
                Some(round6(
                    (f5.iter().filter(|&&v| v > 0.0).count() as f64) / (n5 as f64),
                ))
            },
            rally_3pct_rate: if n5 == 0 {
                0.0
            } else {
                round6((f5.iter().filter(|&&v| v >= 0.03).count() as f64) / (n5 as f64))
            },
            loss_3pct_rate: if n5 == 0 {
                0.0
            } else {
                round6((f5.iter().filter(|&&v| v <= -0.03).count() as f64) / (n5 as f64))
            },
        });
    }

    let build_dim = |dim: &str, specs: &[SectorPred<'_>]| -> Vec<SectorSliceRow> {
        specs
            .iter()
            .map(|&(k, lbl, pred)| {
                let sub: Vec<&SectorCatalystEvent> = events.iter().filter(|e| pred(e)).collect();
                compute_sector_slice(track, dim, k, lbl, &sub, total)
            })
            .filter(|r| r.count > 0)
            .collect()
    };

    let by_level_and_topic = build_dim(
        "level_topic",
        &[
            ("b_level_all", "B级重要电报 (高权重催化)", |e| {
                e.b_level_count > 0
            }),
            ("c_level_only", "纯C级普通电报", |e| {
                e.b_level_count == 0
            }),
            ("topic_industry", "频道: 行业动态", |e| {
                e.primary_topic == "行业动态"
            }),
            ("topic_policy", "频道: 股市政策/宏观经济", |e| {
                matches!(e.primary_topic.as_str(), "股市政策" | "宏观经济")
            }),
            (
                "topic_intl_comm",
                "频道: 国际市场/商品期货",
                |e| matches!(e.primary_topic.as_str(), "国际市场" | "商品期货"),
            ),
            ("topic_company", "频道: 公司公告", |e| {
                e.primary_topic == "公司公告"
            }),
            ("kind_recap", "事后盘点/复盘类消息", |e| {
                e.event_kind == StudyEventKind::MarketRecap
            }),
        ],
    );

    let by_timing: Vec<SectorSliceRow> = [
        TimingBucket::PreOpen,
        TimingBucket::Intraday,
        TimingBucket::AfterCloseNextDay,
        TimingBucket::WeekendHoliday,
    ]
    .into_iter()
    .map(|tb| {
        let sub: Vec<&SectorCatalystEvent> =
            events.iter().filter(|e| e.timing_bucket == tb).collect();
        compute_sector_slice(track, "timing", tb.as_str(), tb.label_zh(), &sub, total)
    })
    .filter(|r| r.count > 0)
    .collect();

    let by_pre_runup = build_dim(
        "pre_runup",
        &[
            ("pullback", "板块消息前3日回调 (< -2%)", |e| {
                e.pre_ret_3d.is_some_and(|v| v < -0.02)
            }),
            ("flat", "板块消息前3日横盘 (-2% ~ +2%)", |e| {
                e.pre_ret_3d.is_some_and(|v| (-0.02..0.02).contains(&v))
            }),
            ("early_up", "板块消息前3日先动 (+2% ~ +6%)", |e| {
                e.pre_ret_3d.is_some_and(|v| (0.02..0.06).contains(&v))
            }),
            (
                "front_run",
                "板块消息前3日已大涨抢跑 (>= +6%)",
                |e| e.pre_ret_3d.is_some_and(|v| v >= 0.06),
            ),
        ],
    );

    let by_t0_reaction = build_dim(
        "t0_reaction",
        &[
            (
                "silent_t0",
                "板块首日无明显异动 (|T0超额|<1%)",
                |e| e.t0_excess_ret.is_some_and(|v| v.abs() < 0.01),
            ),
            (
                "strong_t0",
                "板块首日放量走强 (T0超额>=+1.5% 且收阳)",
                |e| {
                    e.t0_excess_ret.is_some_and(|v| v >= 0.015)
                        && e.t0_intraday_body.is_some_and(|b| b >= 0.0)
                },
            ),
            (
                "gap_fade_t0",
                "板块首日高开低走 (高开>=+1% 且收阴)",
                |e| {
                    e.t0_gap_ret.is_some_and(|g| g >= 0.01)
                        && e.t0_intraday_body.is_some_and(|b| b <= -0.005)
                },
            ),
            ("neg_t0", "板块消息日反跌 (T0超额 <= -1%)", |e| {
                e.t0_excess_ret.is_some_and(|v| v <= -0.01)
            }),
        ],
    );

    let by_news_heat = build_dim(
        "news_heat",
        &[
            ("single_news", "单条消息催化 (当日1条)", |e| {
                e.article_count == 1
            }),
            ("multi_2_4", "密集催化 (当日2-4条)", |e| {
                (2..=4).contains(&e.article_count)
            }),
            ("burst_5_plus", "高频刷屏催化 (当日>=5条)", |e| {
                e.article_count >= 5
            }),
        ],
    );

    // Top 25 most catalyzed boards in 2025
    let mut by_board: BTreeMap<(&str, &str), Vec<&SectorCatalystEvent>> = BTreeMap::new();
    for e in events {
        by_board
            .entry((e.board_code.as_str(), e.board_name.as_str()))
            .or_default()
            .push(e);
    }
    let mut top_boards: Vec<TopBoardStat> = by_board
        .into_iter()
        .map(|((code, name), sub)| {
            let n = sub.len() as f64;
            let t0s: Vec<f64> = sub.iter().filter_map(|e| e.t0_excess_ret).collect();
            let f5s: Vec<f64> = sub.iter().filter_map(|e| e.fwd_5d_excess).collect();
            let l5s: Vec<f64> = sub
                .iter()
                .filter_map(|e| e.tier_outcomes.get("t0_leaders_top3")?.fwd_5d_excess)
                .collect();
            let lp5s: Vec<f64> = sub
                .iter()
                .filter_map(|e| e.tier_outcomes.get("low_pos_catchup_top3")?.fwd_5d_excess)
                .collect();
            TopBoardStat {
                track: track.as_str().into(),
                board_code: code.into(),
                board_name: name.into(),
                event_count: sub.len(),
                b_level_events: sub.iter().filter(|e| e.b_level_count > 0).count(),
                t0_mean_excess: round_opt(finite_mean(&t0s)),
                fwd_5d_mean_excess: round_opt(finite_mean(&f5s)),
                leaders_5d_mean_excess: round_opt(finite_mean(&l5s)),
                low_pos_5d_mean_excess: round_opt(finite_mean(&lp5s)),
                sustained_rate: round6(
                    (sub.iter()
                        .filter(|e| e.outcome_tag == SectorOutcomeTag::SustainedTheme)
                        .count() as f64)
                        / n,
                ),
                fade_trap_rate: round6(
                    (sub.iter()
                        .filter(|e| e.outcome_tag == SectorOutcomeTag::OneDayFadeTrap)
                        .count() as f64)
                        / n,
                ),
            }
        })
        .collect();
    top_boards.sort_by(|a, b| {
        b.event_count
            .cmp(&a.event_count)
            .then_with(|| a.board_code.cmp(&b.board_code))
    });
    top_boards.truncate(30);

    TrackSummaryBlock {
        track,
        track_label: track.label_zh().into(),
        board_count,
        total_events: total,
        outcome_counts,
        overall,
        tier_comparison,
        by_level_and_topic,
        by_timing,
        by_pre_runup,
        by_t0_reaction,
        by_news_heat,
        top_boards,
    }
}

fn synthesize_sector_findings(cls: &TrackSummaryBlock, sw: &TrackSummaryBlock) -> Vec<String> {
    let pct = |v: Option<f64>| match v {
        Some(x) => format!("{:+.2}%", x * 100.0),
        None => "N/A".into(),
    };
    let mut out = vec![format!(
        "双轨板块总貌：轨道1（财联社 {} 个概念板块）命中 {} 次板块催化，T0平均超额 {}、5日超额 {}、延续率 {:.1}%、一日游套人率 {:.1}%；轨道2（申万 {} 个官方行业指数，零概念未来函数）命中 {} 次，T0平均超额 {}、5日超额 {}。",
        cls.board_count,
        cls.total_events,
        pct(cls.overall.t0_mean_excess),
        pct(cls.overall.fwd_5d_mean_excess),
        cls.overall.sustained_rate * 100.0,
        cls.overall.fade_trap_rate * 100.0,
        sw.board_count,
        sw.total_events,
        pct(sw.overall.t0_mean_excess),
        pct(sw.overall.fwd_5d_mean_excess),
    )];

    fn find_tier<'a>(blk: &'a TrackSummaryBlock, k: &str) -> Option<&'a TierComparisonRow> {
        blk.tier_comparison.iter().find(|r| r.tier_key == k)
    }
    if let (Some(eq), Some(ld), Some(lp), Some(mc)) = (
        find_tier(cls, "sector_equal_weight"),
        find_tier(cls, "t0_leaders_top3"),
        find_tier(cls, "low_pos_catchup_top3"),
        find_tier(cls, "t0_midcap_core_top3"),
    ) {
        out.push(format!(
            "概念池内选股梯队对照（T0收盘后5日超额 / 胜率 / 亏>=3%比例）：全池等权 {} ({:.1}% / {:.1}%) ｜ 首日龙头Top3 {} ({:.1}% / {:.1}%) ｜ 大容量中军Top3 {} ({:.1}% / {:.1}%) ｜ 未抢跑低位补涨Top3 {} ({:.1}% / {:.1}%)。",
            pct(eq.fwd_5d_mean_excess), eq.fwd_5d_hit_rate.unwrap_or(0.0)*100.0, eq.loss_3pct_rate*100.0,
            pct(ld.fwd_5d_mean_excess), ld.fwd_5d_hit_rate.unwrap_or(0.0)*100.0, ld.loss_3pct_rate*100.0,
            pct(mc.fwd_5d_mean_excess), mc.fwd_5d_hit_rate.unwrap_or(0.0)*100.0, mc.loss_3pct_rate*100.0,
            pct(lp.fwd_5d_mean_excess), lp.fwd_5d_hit_rate.unwrap_or(0.0)*100.0, lp.loss_3pct_rate*100.0,
        ));
    }

    if let (Some(eq), Some(ld), Some(lp)) = (
        find_tier(sw, "sector_equal_weight"),
        find_tier(sw, "t0_leaders_top3"),
        find_tier(sw, "low_pos_catchup_top3"),
    ) {
        out.push(format!(
            "申万官方行业无未来函数复核（T0收盘后5日超额 / 胜率）：行业全池等权 {} ({:.1}%) ｜ 首日龙头Top3 {} ({:.1}%) ｜ 未抢跑低位补涨Top3 {} ({:.1}%)。",
            pct(eq.fwd_5d_mean_excess), eq.fwd_5d_hit_rate.unwrap_or(0.0)*100.0,
            pct(ld.fwd_5d_mean_excess), ld.fwd_5d_hit_rate.unwrap_or(0.0)*100.0,
            pct(lp.fwd_5d_mean_excess), lp.fwd_5d_hit_rate.unwrap_or(0.0)*100.0,
        ));
    }

    if let (Some(flat), Some(front)) = (
        cls.by_pre_runup.iter().find(|r| r.bucket_key == "flat"),
        cls.by_pre_runup
            .iter()
            .find(|r| r.bucket_key == "front_run"),
    ) {
        out.push(format!(
            "板块级抢跑对照：板块消息前3日横盘（n={}）5日超额 {}、一日游套人率 {:.1}%；板块前3日已大涨>=6%抢跑（n={}）5日超额 {}、一日游套人率 {:.1}%。",
            flat.count, pct(flat.fwd_5d_mean_excess), flat.fade_trap_rate * 100.0,
            front.count, pct(front.fwd_5d_mean_excess), front.fade_trap_rate * 100.0,
        ));
    }

    out
}

fn build_sector_m4_request(
    study_key: &str,
    from_date: NaiveDate,
    to_date: NaiveDate,
    target_days: &[NaiveDate],
    events: &[SectorCatalystEvent],
    open_days: &[NaiveDate],
    day_index: &HashMap<NaiveDate, usize>,
) -> Result<ExperimentRunRequest> {
    if target_days.len() < 12 {
        return Err(DomainError::invalid(
            "sector_study",
            "at least 12 trading days required for chronological M4 splits",
        ));
    }
    let n = target_days.len();
    let train_end_day = target_days[(n * 50) / 100];
    let tune_end_day = target_days[(n * 66) / 100];
    let cal_end_day = target_days[(n * 78) / 100];

    let kline_cols = vec![
        "pre_ret_3d".into(),
        "pre_ret_5d".into(),
        "t0_excess_ret".into(),
        "t0_gap_ret".into(),
        "t0_intraday_body".into(),
        "t0_amount_ratio".into(),
    ];
    let news_cols = vec![
        "is_b_level".into(),
        "article_count".into(),
        "known_before_t0_open".into(),
        "is_market_recap".into(),
        "is_policy_or_macro".into(),
        "is_industry_topic".into(),
    ];
    let diffusion_cols = vec![
        "t0_up_ratio".into(),
        "t0_strong_breadth".into(),
        "board_streak_days".into(),
        "member_count_traded".into(),
    ];
    let mut b4_cols = kline_cols.clone();
    b4_cols.extend(news_cols.clone());
    let mut b6_cols = b4_cols.clone();
    b6_cols.extend(diffusion_cols);

    let mut baseline_features = BTreeMap::new();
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
        seed: 20250901,
        min_split_samples: 20,
        min_clusters: 5,
        lambda_grid: vec![0.1, 1.0, 10.0, 100.0],
        targets: vec![
            TargetSpec {
                key: "sector_fwd_5d_gt2pct".into(),
                kind: TargetKindM4::Binary,
            },
            TargetSpec {
                key: "leaders_fwd_5d_gt3pct".into(),
                kind: TargetKindM4::Binary,
            },
            TargetSpec {
                key: "low_pos_fwd_5d_gt3pct".into(),
                kind: TargetKindM4::Binary,
            },
            TargetSpec {
                key: "sector_fwd_5d_excess".into(),
                kind: TargetKindM4::Continuous,
            },
        ],
        baseline_features,
    };

    let mut samples = Vec::with_capacity(events.len());
    for e in events {
        let Some(&t0_pos) = day_index.get(&e.effective_session) else {
            continue;
        };
        let as_of = post_close_as_of(e.effective_session);
        let outcome_available_at = open_days.get(t0_pos + 5).map(|&d| post_close_as_of(d));

        let mut features = BTreeMap::new();
        features.insert("pre_ret_3d".into(), e.pre_ret_3d);
        features.insert("pre_ret_5d".into(), e.pre_ret_5d);
        features.insert("t0_excess_ret".into(), e.t0_excess_ret);
        features.insert("t0_gap_ret".into(), e.t0_gap_ret);
        features.insert("t0_intraday_body".into(), e.t0_intraday_body);
        features.insert("t0_amount_ratio".into(), e.t0_amount_ratio);
        features.insert(
            "is_b_level".into(),
            Some(if e.b_level_count > 0 { 1.0 } else { 0.0 }),
        );
        features.insert("article_count".into(), Some(e.article_count as f64));
        features.insert(
            "known_before_t0_open".into(),
            Some(if e.timing_bucket.known_before_t0_open() {
                1.0
            } else {
                0.0
            }),
        );
        features.insert(
            "is_market_recap".into(),
            Some(if e.event_kind == StudyEventKind::MarketRecap {
                1.0
            } else {
                0.0
            }),
        );
        features.insert(
            "is_policy_or_macro".into(),
            Some(
                if matches!(e.primary_topic.as_str(), "股市政策" | "宏观经济") {
                    1.0
                } else {
                    0.0
                },
            ),
        );
        features.insert(
            "is_industry_topic".into(),
            Some(if e.primary_topic == "行业动态" {
                1.0
            } else {
                0.0
            }),
        );
        features.insert("t0_up_ratio".into(), e.t0_up_ratio);
        features.insert("t0_strong_breadth".into(), Some(e.t0_strong_breadth as f64));
        features.insert("board_streak_days".into(), Some(e.board_streak_days as f64));
        features.insert(
            "member_count_traded".into(),
            Some(e.member_count_traded as f64),
        );

        let mut targets = BTreeMap::new();
        targets.insert(
            "sector_fwd_5d_gt2pct".into(),
            e.fwd_5d_excess.map(|v| if v >= 0.02 { 1.0 } else { 0.0 }),
        );
        targets.insert(
            "leaders_fwd_5d_gt3pct".into(),
            e.tier_outcomes
                .get("t0_leaders_top3")
                .and_then(|m| m.fwd_5d_excess)
                .map(|v| if v >= 0.03 { 1.0 } else { 0.0 }),
        );
        targets.insert(
            "low_pos_fwd_5d_gt3pct".into(),
            e.tier_outcomes
                .get("low_pos_catchup_top3")
                .and_then(|m| m.fwd_5d_excess)
                .map(|v| if v >= 0.03 { 1.0 } else { 0.0 }),
        );
        targets.insert("sector_fwd_5d_excess".into(), e.fwd_5d_excess);

        samples.push(ResearchSampleInput {
            observation_key: e.event_key.clone(),
            as_of,
            outcome_available_at,
            episode_id: format!("board:{}", e.board_code),
            research_eligible: true,
            features,
            targets,
            regime_tag: Some(e.timing_bucket.as_str().into()),
        });
    }

    Ok(ExperimentRunRequest {
        intent_key: format!("sector-study-{study_key}"),
        name: format!("两段式板块/概念催化与选股梯队样本外检验 ({from_date} ~ {to_date})"),
        mode: Mode::Exploratory,
        protocol,
        samples,
    })
}

pub fn sector_study_hash<T: Serialize>(value: &T) -> Result<String> {
    content_hash(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Datelike;

    fn sample_days() -> Vec<NaiveDate> {
        let mut out = Vec::new();
        let mut d = NaiveDate::from_ymd_opt(2025, 1, 2).unwrap();
        while out.len() < 35 {
            if d.weekday() != chrono::Weekday::Sat && d.weekday() != chrono::Weekday::Sun {
                out.push(d);
            }
            d = d.succ_opt().unwrap();
        }
        out
    }

    #[test]
    fn two_stage_sector_study_screens_leaders_vs_low_pos_and_runs_dual_tracks() {
        let days = sample_days();
        let securities = vec![
            SecurityMeta {
                code: "300001.SZ".into(),
                name: "算力龙头".into(),
                exchange: "SZ".into(),
                industry: "通信".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2015, 1, 1).unwrap()),
                delist_date: None,
            },
            SecurityMeta {
                code: "300002.SZ".into(),
                name: "光模块核心".into(),
                exchange: "SZ".into(),
                industry: "通信".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2016, 1, 1).unwrap()),
                delist_date: None,
            },
            SecurityMeta {
                code: "300003.SZ".into(),
                name: "低位补涨股".into(),
                exchange: "SZ".into(),
                industry: "通信".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2017, 1, 1).unwrap()),
                delist_date: None,
            },
            SecurityMeta {
                code: "600000.SH".into(),
                name: "基准银行".into(),
                exchange: "SH".into(),
                industry: "银行".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2005, 1, 1).unwrap()),
                delist_date: None,
            },
            SecurityMeta {
                code: "600001.SH".into(),
                name: "基准电力".into(),
                exchange: "SH".into(),
                industry: "公用事业".into(),
                status: "在市".into(),
                list_date: Some(NaiveDate::from_ymd_opt(2005, 1, 1).unwrap()),
                delist_date: None,
            },
        ];

        let mut bars_by_sec = HashMap::new();
        for (si, m) in securities.iter().enumerate() {
            let mut map = HashMap::new();
            let mut px = 10.0;
            for (di, &d) in days.iter().enumerate() {
                let r = match (si, di) {
                    (0, 15) => 0.08,        // leader surges on T0
                    (0, 16..=20) => -0.015, // leader fades after T0!
                    (1, 15) => 0.04,        // core rises moderately
                    (1, 16..=20) => 0.015,  // core sustains
                    (2, 15) => 0.02,        // low-pos mild move on T0
                    (2, 16..=20) => 0.025,  // low-pos catches up strongly!
                    _ => 0.001,
                };
                let open = px * 1.0;
                px *= 1.0 + r;
                map.insert(
                    d,
                    CompactDailyBar {
                        open,
                        high: open.max(px) * 1.01,
                        low: open.min(px) * 0.99,
                        close: px,
                        adj_factor: 1.0,
                        volume: 100_000,
                        amount: if di == 15 && si < 3 {
                            40_000_000.0
                        } else {
                            10_000_000.0
                        },
                        turnover: Some(2.0),
                    },
                );
            }
            bars_by_sec.insert(m.code.clone(), map);
        }

        let cls_boards = vec![ConceptBoardDef {
            board_code: "cls_cpo".into(),
            board_name: "CPO".into(),
            track: SectorTrack::ClsConcept,
            official_index_code: None,
            members: vec![
                ConceptMemberInfo {
                    code: "300001.SZ".into(),
                    name: "算力龙头".into(),
                    is_core: true,
                    weight: 3,
                    assoc_desc: "高速光模块龙头".into(),
                },
                ConceptMemberInfo {
                    code: "300002.SZ".into(),
                    name: "光模块核心".into(),
                    is_core: true,
                    weight: 3,
                    assoc_desc: "800G光模块核心".into(),
                },
                ConceptMemberInfo {
                    code: "300003.SZ".into(),
                    name: "低位补涨股".into(),
                    is_core: false,
                    weight: 1,
                    assoc_desc: "光器件配套".into(),
                },
            ],
        }];

        let pub_at = chrono_tz::Asia::Shanghai
            .from_local_datetime(&days[14].and_hms_opt(18, 30, 0).unwrap())
            .single()
            .unwrap()
            .with_timezone(&Utc);
        let articles = vec![EnrichedNewsArticle {
            public_id: "cls-1".into(),
            source: "cls".into(),
            published_at: pub_at,
            title: "海外大厂上调800G光模块采购预期，CPO产业链迎高景气".into(),
            content: "多家光模块厂商订单饱满，光模块核心业务放量".into(),
            level: "B".into(),
            primary_topic: "行业动态".into(),
        }];

        let out = build_sector_study(
            "unit-sector",
            days[12],
            days[25],
            &days,
            securities,
            &bars_by_sec,
            &HashMap::new(),
            cls_boards,
            &articles,
            Utc::now(),
        )
        .unwrap();

        assert_eq!(out.summary.cls_concept_track.total_events, 1);
        assert_eq!(out.summary.sw_industry_track.total_events, 1);
        let cls_ev = out
            .events
            .iter()
            .find(|e| e.track == SectorTrack::ClsConcept)
            .unwrap();
        assert_eq!(cls_ev.effective_session, days[15]);
        assert_eq!(cls_ev.timing_bucket, TimingBucket::AfterCloseNextDay);
        assert!(cls_ev.tier_outcomes.contains_key("t0_leaders_top3"));
        assert!(cls_ev.tier_outcomes.contains_key("low_pos_catchup_top3"));
        assert!(cls_ev.tier_outcomes.contains_key("cls_core_stocks"));
        // Low-position catch-up beat faded leader over T+5!
        let lp5 = cls_ev.tier_outcomes["low_pos_catchup_top3"]
            .fwd_5d_excess
            .unwrap();
        let ld5 = cls_ev.tier_outcomes["t0_leaders_top3"]
            .fwd_5d_excess
            .unwrap();
        assert!(lp5 > ld5, "expected low_pos ({lp5}) > leaders ({ld5})");
    }
}
