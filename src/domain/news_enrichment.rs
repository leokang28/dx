//! Pure domain model & anti-corruption contracts for Asynchronous News Enrichment
//! (`news-feed-service` CDC -> `knowledge-platform` semantic gateway -> `dx_v2.news_enrichment`).
//!
//! Strictly separates deterministic rule links from semantic RAG retrieval links with explicit
//! provenance (`match_method`, `relevance_score`, `semantic_provider`, `content_hash`) and
//! point-in-time `published_at`. Zero HTTP or external wire schemas live in this module.
use super::{error::Result, policy::content_hash};
use chrono::{DateTime, Timelike, Utc};
use serde::{Deserialize, Serialize};

pub const NEWS_ENRICHMENT_VERSION: &str = "dx-news-enrichment-v1";
pub const NEWS_ENRICHMENT_SOURCE: &str = "dx.news_enrichment";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchMethod {
    ExactRule,
    RagHybridRerank,
}

impl MatchMethod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExactRule => "exact_rule",
            Self::RagHybridRerank => "rag_hybrid_rerank",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EnrichedThemeLink {
    pub board_code: String,
    pub board_name: String,
    pub match_method: MatchMethod,
    pub relevance_score: Option<f64>,
    pub matched_evidence: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EnrichedStockLink {
    pub board_code: String,
    pub security_id: String,
    pub security_name: String,
    pub match_method: MatchMethod,
    pub relevance_score: Option<f64>,
    pub matched_evidence: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewsEnrichmentRecord {
    pub version: String,
    pub public_id: String,
    pub source: String,
    pub published_at: DateTime<Utc>,
    pub level: String,
    pub primary_topic: String,
    pub title: String,
    pub rule_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_provider: Option<String>,
    pub theme_links: Vec<EnrichedThemeLink>,
    pub stock_links: Vec<EnrichedStockLink>,
    pub enriched_at: DateTime<Utc>,
    pub content_hash: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SemanticThemeHit {
    pub board_code: String,
    pub title: String,
    pub rerank_score: Option<f64>,
    pub fusion_score: Option<f64>,
    pub vector_similarity: Option<f64>,
    pub snippet: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SemanticMemberHit {
    pub board_code: String,
    pub security_id: String,
    pub title: String,
    pub rerank_score: Option<f64>,
    pub fusion_score: Option<f64>,
    pub vector_similarity: Option<f64>,
    pub snippet: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SimilarNewsHit {
    pub public_id: String,
    pub published_at: Option<DateTime<Utc>>,
    pub title: String,
    pub snippet: String,
    pub rerank_score: Option<f64>,
    pub fusion_score: Option<f64>,
    pub vector_similarity: Option<f64>,
}

/// Pure domain hash over an enrichment record (excluding `content_hash` itself).
pub fn compute_enrichment_hash(rec: &NewsEnrichmentRecord) -> Result<String> {
    let mut copy = rec.clone();
    copy.content_hash.clear();
    content_hash(&copy)
}

/// Detect generic omnibus recaps/digests that should not trigger expensive semantic linking.
pub fn is_recap_or_digest_title(title: &str) -> bool {
    const RECAP_PATTERNS: &[&str] = &[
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
    ];
    RECAP_PATTERNS.iter().any(|p| title.contains(p))
}

/// Decide whether an incoming CDC news article warrants semantic RAG enrichment via
/// `knowledge-platform`, balancing precision, recall, and host CPU budget.
pub fn should_run_semantic_enrichment(
    level: &str,
    published_at: DateTime<Utc>,
    title: &str,
    content_len: usize,
    exact_theme_count: usize,
) -> bool {
    if title.trim().chars().count() < 6 || is_recap_or_digest_title(title) {
        return false;
    }
    let is_ab = level.eq_ignore_ascii_case("A") || level.eq_ignore_ascii_case("B");
    if is_ab {
        return true;
    }
    // Evening post-close window (15:00..23:59 Shanghai) with substantive content & sparse exact hits.
    let sh = published_at.with_timezone(&chrono_tz::Asia::Shanghai);
    sh.hour() >= 15 && content_len >= 40 && exact_theme_count <= 1
}

/// Parse a `cn_theme_members` document ID (`cls82064__002747_SZ`) back into
/// `(board_code, security_id)` (`("cls82064", "002747.SZ")`).
pub fn parse_member_doc_id(doc_id: &str) -> Option<(String, String)> {
    let (board, sec_raw) = doc_id.split_once("__")?;
    if board.is_empty() || sec_raw.len() < 8 {
        return None;
    }
    let (digits, exch) = sec_raw.rsplit_once('_')?;
    if digits.len() == 6
        && digits.bytes().all(|b| b.is_ascii_digit())
        && matches!(exch, "SH" | "SZ" | "BJ")
    {
        Some((board.to_string(), format!("{digits}.{exch}")))
    } else {
        None
    }
}

/// Convert a raw BGE cross-encoder logit into a calibrated (0, 1) logistic probability for
/// intuitive UI display while keeping the threshold semantics clear.
pub fn sigmoid_score(logit: f64) -> f64 {
    if !logit.is_finite() {
        return 0.0;
    }
    let clamped = logit.clamp(-20.0, 20.0);
    1.0 / (1.0 + (-clamped).exp())
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn parse_member_doc_id_handles_valid_and_invalid_ids() {
        assert_eq!(
            parse_member_doc_id("cls82064__002747_SZ"),
            Some(("cls82064".into(), "002747.SZ".into()))
        );
        assert_eq!(
            parse_member_doc_id("cls80014__600519_SH"),
            Some(("cls80014".into(), "600519.SH".into()))
        );
        assert_eq!(parse_member_doc_id("cls80014"), None);
        assert_eq!(parse_member_doc_id("cls80014__bad_XX"), None);
    }

    #[test]
    fn semantic_policy_skips_recaps_and_prioritizes_ab_and_evening() {
        let noon_sh = chrono_tz::Asia::Shanghai
            .with_ymd_and_hms(2026, 12, 8, 11, 0, 0)
            .single()
            .unwrap()
            .with_timezone(&Utc);
        let eve_sh = chrono_tz::Asia::Shanghai
            .with_ymd_and_hms(2026, 12, 8, 19, 30, 0)
            .single()
            .unwrap()
            .with_timezone(&Utc);

        assert!(!should_run_semantic_enrichment(
            "B",
            eve_sh,
            "12月8日涨停分析：消费板块领涨",
            120,
            0
        ));
        assert!(should_run_semantic_enrichment(
            "B",
            noon_sh,
            "豪威集团拟84亿元收购激光器芯片公司",
            180,
            1
        ));
        assert!(!should_run_semantic_enrichment(
            "C",
            noon_sh,
            "常规盘中指数播报",
            80,
            0
        ));
        assert!(should_run_semantic_enrichment(
            "C",
            eve_sh,
            "某头部算力厂商宣布新一代硅光互连方案量产交付",
            120,
            0
        ));
    }

    #[test]
    fn enrichment_hash_is_deterministic() {
        let now = DateTime::from_timestamp(1_796_700_000, 0).unwrap();
        let mut rec = NewsEnrichmentRecord {
            version: NEWS_ENRICHMENT_VERSION.into(),
            public_id: "nws_test1".into(),
            source: "cls".into(),
            published_at: now,
            level: "B".into(),
            primary_topic: "行业动态".into(),
            title: "测试标题".into(),
            rule_version: NEWS_ENRICHMENT_VERSION.into(),
            semantic_provider: Some("knowledge-platform/hybrid-rerank-v2".into()),
            theme_links: vec![EnrichedThemeLink {
                board_code: "cls82064".into(),
                board_name: "人形机器人".into(),
                match_method: MatchMethod::RagHybridRerank,
                relevance_score: Some(0.82),
                matched_evidence: "rerank=1.52".into(),
            }],
            stock_links: Vec::new(),
            enriched_at: now,
            content_hash: String::new(),
        };
        let h1 = compute_enrichment_hash(&rec).unwrap();
        rec.content_hash = h1.clone();
        let h2 = compute_enrichment_hash(&rec).unwrap();
        assert_eq!(h1, h2);
        assert_eq!(h1.len(), 64);
    }
}
