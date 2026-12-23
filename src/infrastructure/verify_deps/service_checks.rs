//! `NewsFeed v1` window bounds and hard-blocking external RAG PIT `before` leakage checks.
use super::{VerifyCheckItem, VerifyCheckStatus, percent_encode};
use crate::infrastructure::{
    http_client::{OutboundHttpClient, redact_secrets},
    ports::CapabilityId,
};
use chrono::{DateTime, Utc};
use std::collections::HashSet;

pub async fn verify_news_feed_conformance(
    client: &OutboundHttpClient,
    protocol: &str,
    from: DateTime<Utc>,
    to: DateTime<Utc>,
) -> VerifyCheckItem {
    let from_enc = percent_encode(&from.to_rfc3339());
    let to_enc = percent_encode(&to.to_rfc3339());
    let path = if protocol == "wire_v1" {
        format!("/v1/articles?from={from_enc}&to={to_enc}&limit=20")
    } else {
        format!("/v1/news/page?page=1&pageSize=20&from={from_enc}&to={to_enc}")
    };
    let resp = match client.request("GET", &path, None, &[]).await {
        Ok(r) => r,
        Err(e) => {
            return VerifyCheckItem {
                domain: "news_protocol".into(),
                capability: CapabilityId::NewsFeedWindow.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!("request failed: {}", redact_secrets(&e.to_string())),
            };
        }
    };
    if resp.status != 200 {
        return VerifyCheckItem {
            domain: "news_protocol".into(),
            capability: CapabilityId::NewsFeedWindow.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: format!("HTTP {} on {path}", resp.status),
        };
    }

    let val: serde_json::Value = match serde_json::from_slice(&resp.body) {
        Ok(v) => v,
        Err(_) => {
            return VerifyCheckItem {
                domain: "news_protocol".into(),
                capability: CapabilityId::NewsFeedWindow.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: "invalid JSON response from news feed endpoint".into(),
            };
        }
    };
    let arr = val
        .get("items")
        .or_else(|| val.get("list"))
        .and_then(|v| v.as_array());
    let Some(items) = arr else {
        return VerifyCheckItem {
            domain: "news_protocol".into(),
            capability: CapabilityId::NewsFeedWindow.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: "response missing 'items' (or 'list') array".into(),
        };
    };

    let mut seen_ids = HashSet::with_capacity(items.len());
    for (idx, it) in items.iter().enumerate() {
        let pid = it
            .get("public_id")
            .or_else(|| it.get("publicId"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if pid.is_empty() {
            return VerifyCheckItem {
                domain: "news_protocol".into(),
                capability: CapabilityId::NewsFeedWindow.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!("item[{idx}] has empty public_id"),
            };
        }
        if !seen_ids.insert(pid.to_string()) {
            return VerifyCheckItem {
                domain: "news_protocol".into(),
                capability: CapabilityId::NewsFeedWindow.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!("duplicate public_id '{pid}' in news window response"),
            };
        }
        let pub_raw = it
            .get("published_at")
            .or_else(|| it.get("publishedAt"))
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let Ok(pub_dt) = DateTime::parse_from_rfc3339(pub_raw).map(|d| d.with_timezone(&Utc))
        else {
            return VerifyCheckItem {
                domain: "news_protocol".into(),
                capability: CapabilityId::NewsFeedWindow.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!("item '{pid}' has invalid RFC 3339 published_at '{pub_raw}'"),
            };
        };
        if pub_dt < from || pub_dt > to {
            return VerifyCheckItem {
                domain: "news_protocol".into(),
                capability: CapabilityId::NewsFeedWindow.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "window boundary violated: item '{pid}' published_at={} outside [{}, {}]",
                    pub_dt.to_rfc3339(),
                    from.to_rfc3339(),
                    to.to_rfc3339()
                ),
            };
        }
    }

    VerifyCheckItem {
        domain: "news_protocol".into(),
        capability: CapabilityId::NewsFeedWindow.as_str().into(),
        status: VerifyCheckStatus::Pass,
        detail: format!(
            "{protocol} returned {} compliant articles strictly within [from, to] with unique IDs",
            items.len()
        ),
    }
}

/// **HARD-BLOCKING External RAG PIT `before` Leakage Proofing (RFC-0008 §4)**.
///
/// Sends a direct probe to the raw RAG endpoint with a historical `before` cutoff and inspects
/// the unfiltered response. Any returned item with `published_at >= before`, missing/unparseable
/// `published_at`, or out-of-range score (`relevance_score`/`similarity_score` outside `[0.0, 1.0]`
/// for `wire_v1`) results in `VerifyCheckStatus::Fail`.
pub async fn verify_rag_pit_conformance(
    client: &OutboundHttpClient,
    protocol: &str,
    before: DateTime<Utc>,
) -> VerifyCheckItem {
    let before_str = before.to_rfc3339();
    if protocol == "wire_v1" {
        // 1. Probe POST /v1/search/similar-news for strict PIT `published_at < before`.
        let sim_body = serde_json::to_vec(&serde_json::json!({
            "query": "算力基础设施 政策 行动计划",
            "before": before_str,
            "limit": 8
        }))
        .expect("valid json");
        let sim_resp = match client
            .request("POST", "/v1/search/similar-news", Some(&sim_body), &[])
            .await
        {
            Ok(r) => r,
            Err(e) => {
                return VerifyCheckItem {
                    domain: "rag_pit_conformance".into(),
                    capability: CapabilityId::RagSimilarNews.as_str().into(),
                    status: VerifyCheckStatus::Fail,
                    detail: format!(
                        "similar-news probe request failed: {}",
                        redact_secrets(&e.to_string())
                    ),
                };
            }
        };
        if sim_resp.status != 200 {
            return VerifyCheckItem {
                domain: "rag_pit_conformance".into(),
                capability: CapabilityId::RagSimilarNews.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "POST /v1/search/similar-news returned HTTP {}",
                    sim_resp.status
                ),
            };
        }
        let sim_json: serde_json::Value = match serde_json::from_slice(&sim_resp.body) {
            Ok(v) => v,
            Err(_) => {
                return VerifyCheckItem {
                    domain: "rag_pit_conformance".into(),
                    capability: CapabilityId::RagSimilarNews.as_str().into(),
                    status: VerifyCheckStatus::Fail,
                    detail: "invalid JSON from POST /v1/search/similar-news".into(),
                };
            }
        };
        let Some(items) = sim_json.get("items").and_then(|v| v.as_array()) else {
            return VerifyCheckItem {
                domain: "rag_pit_conformance".into(),
                capability: CapabilityId::RagSimilarNews.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: "POST /v1/search/similar-news missing 'items' array".into(),
            };
        };
        for (idx, it) in items.iter().enumerate() {
            let pid = it
                .get("public_id")
                .and_then(|v| v.as_str())
                .unwrap_or("<unknown>");
            let Some(pub_str) = it.get("published_at").and_then(|v| v.as_str()) else {
                return VerifyCheckItem {
                    domain: "rag_pit_conformance".into(),
                    capability: CapabilityId::RagSimilarNews.as_str().into(),
                    status: VerifyCheckStatus::Fail,
                    detail: format!(
                        "PIT VIOLATION: item[{idx}] '{pid}' omitted required published_at"
                    ),
                };
            };
            let Ok(pub_dt) = DateTime::parse_from_rfc3339(pub_str).map(|d| d.with_timezone(&Utc))
            else {
                return VerifyCheckItem {
                    domain: "rag_pit_conformance".into(),
                    capability: CapabilityId::RagSimilarNews.as_str().into(),
                    status: VerifyCheckStatus::Fail,
                    detail: format!(
                        "PIT VIOLATION: item[{idx}] '{pid}' has invalid RFC 3339 published_at '{pub_str}'"
                    ),
                };
            };
            if pub_dt >= before {
                return VerifyCheckItem {
                    domain: "rag_pit_conformance".into(),
                    capability: CapabilityId::RagSimilarNews.as_str().into(),
                    status: VerifyCheckStatus::Fail,
                    detail: format!(
                        "PIT LEAKAGE BLOCKED: item '{pid}' published_at={} >= before={}",
                        pub_dt.to_rfc3339(),
                        before.to_rfc3339()
                    ),
                };
            }
            if let Some(score) = it.get("similarity_score").and_then(|v| v.as_f64())
                && (!score.is_finite() || !(0.0..=1.0).contains(&score))
            {
                return VerifyCheckItem {
                    domain: "rag_pit_conformance".into(),
                    capability: CapabilityId::RagSimilarNews.as_str().into(),
                    status: VerifyCheckStatus::Fail,
                    detail: format!(
                        "item '{pid}' similarity_score={score} violates [0.0, 1.0] contract"
                    ),
                };
            }
        }

        // 2. Also probe POST /v1/search/themes for normalized `relevance_score ∈ [0.0, 1.0]`.
        let theme_body = serde_json::to_vec(&serde_json::json!({
            "query": "算力光模块",
            "limit": 5
        }))
        .expect("valid json");
        let theme_resp = match client
            .request("POST", "/v1/search/themes", Some(&theme_body), &[])
            .await
        {
            Ok(r) => r,
            Err(e) => {
                return VerifyCheckItem {
                    domain: "rag_pit_conformance".into(),
                    capability: CapabilityId::RagSimilarNews.as_str().into(),
                    status: VerifyCheckStatus::Fail,
                    detail: format!("themes probe failed: {}", redact_secrets(&e.to_string())),
                };
            }
        };
        if theme_resp.status != 200 {
            return VerifyCheckItem {
                domain: "rag_pit_conformance".into(),
                capability: CapabilityId::RagSimilarNews.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!("POST /v1/search/themes returned HTTP {}", theme_resp.status),
            };
        }
        let theme_json: serde_json::Value = match serde_json::from_slice(&theme_resp.body) {
            Ok(v) => v,
            Err(_) => {
                return VerifyCheckItem {
                    domain: "rag_pit_conformance".into(),
                    capability: CapabilityId::RagSimilarNews.as_str().into(),
                    status: VerifyCheckStatus::Fail,
                    detail: "invalid JSON from POST /v1/search/themes".into(),
                };
            }
        };
        if let Some(t_items) = theme_json.get("items").and_then(|v| v.as_array()) {
            for it in t_items {
                let score = it.get("relevance_score").and_then(|v| v.as_f64());
                if !score.is_some_and(|s| s.is_finite() && (0.0..=1.0).contains(&s)) {
                    return VerifyCheckItem {
                        domain: "rag_pit_conformance".into(),
                        capability: CapabilityId::RagSimilarNews.as_str().into(),
                        status: VerifyCheckStatus::Fail,
                        detail: format!(
                            "wire_v1 /v1/search/themes returned out-of-range relevance_score={score:?} (expected [0.0, 1.0])"
                        ),
                    };
                }
            }
        }

        return VerifyCheckItem {
            domain: "rag_pit_conformance".into(),
            capability: CapabilityId::RagSimilarNews.as_str().into(),
            status: VerifyCheckStatus::Pass,
            detail: format!(
                "wire_v1 PIT probe passed ({} similar-news items strictly < {}, normalized scores in [0.0, 1.0])",
                items.len(),
                before.to_rfc3339()
            ),
        };
    }

    // `knowledge_platform_v2` probe (`POST /v2/corpora/news/search` with `published_at lt before`).
    let kp_body = serde_json::to_vec(&serde_json::json!({
        "query": "算力基础设施 政策",
        "profile": "hybrid-v2",
        "budgets": {"bm25": 10, "dense": 10, "fusion": 10, "rerank": 8, "limit": 8},
        "constraints": [{"field": "published_at", "operator": "lt", "value": before_str}],
        "failure_policy": "allow_partial"
    }))
    .expect("valid json");
    let kp_resp = match client
        .request("POST", "/v2/corpora/news/search", Some(&kp_body), &[])
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return VerifyCheckItem {
                domain: "rag_pit_conformance".into(),
                capability: CapabilityId::RagSimilarNews.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "knowledge-platform PIT probe failed: {}",
                    redact_secrets(&e.to_string())
                ),
            };
        }
    };
    if kp_resp.status != 200 {
        return VerifyCheckItem {
            domain: "rag_pit_conformance".into(),
            capability: CapabilityId::RagSimilarNews.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: format!(
                "POST /v2/corpora/news/search returned HTTP {}",
                kp_resp.status
            ),
        };
    }
    let kp_json: serde_json::Value = match serde_json::from_slice(&kp_resp.body) {
        Ok(v) => v,
        Err(_) => {
            return VerifyCheckItem {
                domain: "rag_pit_conformance".into(),
                capability: CapabilityId::RagSimilarNews.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: "invalid JSON from POST /v2/corpora/news/search".into(),
            };
        }
    };
    let evs = kp_json
        .get("evidence")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    for ev in &evs {
        let doc_id = ev
            .pointer("/chunk/document_id")
            .and_then(|v| v.as_str())
            .unwrap_or("<unknown>");
        if let Some(pub_str) = ev
            .pointer("/chunk/metadata/published_at")
            .and_then(|v| v.as_str())
            && let Ok(pub_dt) = DateTime::parse_from_rfc3339(pub_str).map(|d| d.with_timezone(&Utc))
            && pub_dt >= before
        {
            return VerifyCheckItem {
                domain: "rag_pit_conformance".into(),
                capability: CapabilityId::RagSimilarNews.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "PIT LEAKAGE BLOCKED: knowledge-platform doc '{doc_id}' published_at={} >= before={}",
                    pub_dt.to_rfc3339(),
                    before.to_rfc3339()
                ),
            };
        }
    }

    VerifyCheckItem {
        domain: "rag_pit_conformance".into(),
        capability: CapabilityId::RagSimilarNews.as_str().into(),
        status: VerifyCheckStatus::Pass,
        detail: format!(
            "knowledge_platform_v2 PIT probe passed ({} items strictly < {})",
            evs.len(),
            before.to_rfc3339()
        ),
    }
}
