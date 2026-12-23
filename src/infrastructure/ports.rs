//! Anti-corruption port contracts & canonical 11-capability registry IDs (RFC-0007 & RFC-0008).
use serde::{Deserialize, Serialize};

/// Canonical protocol/adapter providers for external capabilities (RFC-0006 & RFC-0008).
/// Centrally declared here so TOML parsing, `smoke_validate`, and `dx policy-check --describe`
/// share one single source of truth with zero silent typo fallbacks.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityProvider {
    /// 未绑定 / 禁用占位
    #[default]
    None,
    /// 直连本地遗留 `ifind_db` 只读行情库（`public.stock_daily` 等原表，本机默认零改动兼容）
    SqlView,
    /// 直连标准 BYO-Data 行情只读视图契约（`v_dx_trading_days` / `v_dx_stock_info` / `v_dx_stock_daily` / `v_dx_index_daily` / `v_dx_stock_minute`）
    DxContractV1,
    /// 通过外部 HTTP `MarketRead v1` 接口拉取行情（BYO-Service：`/v1/market/*`）
    MarketReadV1,
    /// 本地 PostgreSQL `cls_concept_board` 概念板块目录（支持 `dx concepts-import` 离线导入）
    LocalCatalog,
    /// DX 配套 `news-feed-service` 协议（窗口查询 + CDC Outbox）
    NewsFeedV1,
    /// DX 配套 `knowledge-platform` V2 语义检索 / L2 抽取 / 概念镜像协议
    KnowledgePlatformV2,
    /// 外部第三方标准 Wire v1 协议（BYO-Service：`/v1/news/window`、`/v1/search/*`、`/v1/extract/news`）
    WireV1,
    /// 异步多渠道消息推送调度器（具体渠道在 `[[notifications]]` 配置）
    Webhook,
}

impl CapabilityProvider {
    pub const ALL: [CapabilityProvider; 9] = [
        Self::None,
        Self::SqlView,
        Self::DxContractV1,
        Self::MarketReadV1,
        Self::LocalCatalog,
        Self::NewsFeedV1,
        Self::KnowledgePlatformV2,
        Self::WireV1,
        Self::Webhook,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::SqlView => "sql_view",
            Self::DxContractV1 => "dx_contract_v1",
            Self::MarketReadV1 => "market_read_v1",
            Self::LocalCatalog => "local_catalog",
            Self::NewsFeedV1 => "news_feed_v1",
            Self::KnowledgePlatformV2 => "knowledge_platform_v2",
            Self::WireV1 => "wire_v1",
            Self::Webhook => "webhook",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::None => "未绑定 / 禁用占位（关闭该能力时使用）",
            Self::SqlView => "直连本机遗留 ifind_db 只读库（public.stock_daily 等原表，默认兼容）",
            Self::DxContractV1 => "直连外部 BYO-Data 5 张标准行情只读视图（v_dx_*）",
            Self::MarketReadV1 => "通过外部 HTTP MarketRead v1 接口读取行情（BYO-Service）",
            Self::LocalCatalog => "本地 PostgreSQL cls_concept_board 概念目录（支持离线导入）",
            Self::NewsFeedV1 => "DX 配套 news-feed-service 协议（时间窗新闻 + CDC 增量流）",
            Self::KnowledgePlatformV2 => {
                "DX 配套 knowledge-platform V2 协议（概念镜像/RAG/L2抽取）"
            }
            Self::WireV1 => "外部第三方标准 Wire v1 契约（BYO-Service 统一新闻/RAG/L2接口）",
            Self::Webhook => "异步多渠道推送调度器（飞书/企微/通用Webhook）",
        }
    }
}

/// Canonical 11 atomic external capabilities in fixed display/registry order (RFC-0007 §4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityId {
    MarketDaily,
    PostCloseMinute,
    AuxShortTerm,
    ConceptCatalog,
    ConceptKpMirror,
    NewsFeedWindow,
    NewsCdcStream,
    RagThemeMemberSearch,
    RagSimilarNews,
    LlmL2Extract,
    NotifyDispatch,
}

impl CapabilityId {
    pub const ALL: [CapabilityId; 11] = [
        Self::MarketDaily,
        Self::PostCloseMinute,
        Self::AuxShortTerm,
        Self::ConceptCatalog,
        Self::ConceptKpMirror,
        Self::NewsFeedWindow,
        Self::NewsCdcStream,
        Self::RagThemeMemberSearch,
        Self::RagSimilarNews,
        Self::LlmL2Extract,
        Self::NotifyDispatch,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::MarketDaily => "market_daily",
            Self::PostCloseMinute => "post_close_minute",
            Self::AuxShortTerm => "aux_short_term",
            Self::ConceptCatalog => "concept_catalog",
            Self::ConceptKpMirror => "concept_kp_mirror",
            Self::NewsFeedWindow => "news_feed_window",
            Self::NewsCdcStream => "news_cdc_stream",
            Self::RagThemeMemberSearch => "rag_theme_member_search",
            Self::RagSimilarNews => "rag_similar_news",
            Self::LlmL2Extract => "llm_l2_extract",
            Self::NotifyDispatch => "notify_dispatch",
        }
    }

    pub fn from_str_id(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.as_str() == raw)
    }

    pub fn layer(self) -> &'static str {
        match self {
            Self::MarketDaily | Self::PostCloseMinute | Self::AuxShortTerm => "market",
            Self::ConceptCatalog | Self::ConceptKpMirror => "concept",
            Self::NewsFeedWindow | Self::NewsCdcStream => "news",
            Self::RagThemeMemberSearch | Self::RagSimilarNews | Self::LlmL2Extract => "rag",
            Self::NotifyDispatch => "notify",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::MarketDaily => "盘后日线与交易日历",
            Self::PostCloseMinute => "盘后分钟微结构",
            Self::AuxShortTerm => "短线扩展维度(龙虎榜/封单)",
            Self::ConceptCatalog => "概念板块目录",
            Self::ConceptKpMirror => "概念语义索引镜像",
            Self::NewsFeedWindow => "复盘窗口新闻源",
            Self::NewsCdcStream => "增量新闻CDC流",
            Self::RagThemeMemberSearch => "题材/成分语义检索",
            Self::RagSimilarNews => "历史相似新闻PIT检索",
            Self::LlmL2Extract => "L2结构化事件抽取",
            Self::NotifyDispatch => "多渠道异步推送",
        }
    }

    pub fn required(self) -> bool {
        matches!(self, Self::MarketDaily | Self::ConceptCatalog)
    }

    /// Strict per-capability allowlist of valid `provider` enum values (fail-closed validation).
    pub fn allowed_providers(self) -> &'static [CapabilityProvider] {
        use CapabilityProvider as P;
        match self {
            Self::MarketDaily | Self::PostCloseMinute => {
                &[P::None, P::SqlView, P::DxContractV1, P::MarketReadV1]
            }
            Self::AuxShortTerm => &[P::None, P::DxContractV1, P::MarketReadV1],
            Self::ConceptCatalog => &[P::None, P::LocalCatalog],
            Self::ConceptKpMirror
            | Self::RagThemeMemberSearch
            | Self::RagSimilarNews
            | Self::LlmL2Extract => &[P::None, P::KnowledgePlatformV2, P::WireV1],
            Self::NewsFeedWindow | Self::NewsCdcStream => &[P::None, P::NewsFeedV1, P::WireV1],
            Self::NotifyDispatch => &[P::None, P::Webhook],
        }
    }
}

/// Normalize raw reranker logit to `[0.0, 1.0]` inside vendor adapters so domain logic never
/// depends on vendor-specific logit scales (RFC-0007 §3 & RFC-0008 §3.3).
pub fn normalize_logit_to_unit_score(logit: f64) -> f64 {
    if !logit.is_finite() {
        return 0.0;
    }
    let s = 1.0 / (1.0 + (-logit).exp());
    ((s.clamp(0.0, 1.0)) * 10_000.0).round() / 10_000.0
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NormalizedThemeHit {
    pub board_code: String,
    pub board_name: String,
    /// Strictly normalized relevance score in `[0.0, 1.0]`.
    pub relevance_score: f64,
    pub evidence: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NormalizedMemberHit {
    pub board_code: String,
    pub security_id: String,
    /// Strictly normalized relevance score in `[0.0, 1.0]`.
    pub relevance_score: f64,
    pub evidence: String,
}
