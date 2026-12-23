//! Anti-corruption port contracts & canonical 11-capability registry IDs (RFC-0007 & RFC-0008).
use serde::{Deserialize, Serialize};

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
