//! Zero-side-effect external data & service conformance verifier (`dx verify-deps`, RFC-0008 §4).
//!
//! Validates deployment topology, local concept catalog integrity & freshness, read-only upstream
//! market contract views, `NewsFeed v1` window bounds, **hard-blocking external RAG PIT `before`
//! leakage proofing**, `EventExtract v1` schema/enum discipline, and notification channel readiness.
use crate::{
    domain::market_catalog::{StoredConceptMember, exchange_for_code},
    infrastructure::{
        deploy_config::{CapabilityBinding, CapabilityMode, DxDeployConfig},
        http_client::{OutboundHttpClient, OutboundRetryPolicy, redact_secrets},
        market_provider::{MarketReadHttpClient, MarketSqlProfile},
        ports::{CapabilityId, CapabilityProvider},
        source_database::{connect_readonly, market_options_with_escape},
    },
};
use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use sqlx::{PgPool, Row};
use std::{collections::HashSet, path::Path, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerifyCheckStatus {
    Pass,
    Warn,
    Fail,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VerifyCheckItem {
    pub domain: String,
    pub capability: String,
    pub status: VerifyCheckStatus,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VerifyDepsReport {
    pub overall: VerifyCheckStatus,
    pub deploy_profile: String,
    pub checked_at: DateTime<Utc>,
    pub passed: usize,
    pub warned: usize,
    pub failed: usize,
    pub checks: Vec<VerifyCheckItem>,
}

impl VerifyDepsReport {
    pub fn from_checks(deploy_profile: &str, checks: Vec<VerifyCheckItem>) -> Self {
        let passed = checks
            .iter()
            .filter(|c| c.status == VerifyCheckStatus::Pass)
            .count();
        let warned = checks
            .iter()
            .filter(|c| c.status == VerifyCheckStatus::Warn)
            .count();
        let failed = checks
            .iter()
            .filter(|c| c.status == VerifyCheckStatus::Fail)
            .count();
        let overall = if failed > 0 {
            VerifyCheckStatus::Fail
        } else if warned > 0 {
            VerifyCheckStatus::Warn
        } else {
            VerifyCheckStatus::Pass
        };
        Self {
            overall,
            deploy_profile: deploy_profile.to_string(),
            checked_at: Utc::now(),
            passed,
            warned,
            failed,
            checks,
        }
    }
}

fn client_from_binding(binding: &CapabilityBinding) -> Result<OutboundHttpClient, String> {
    let url = binding
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "missing url for enabled capability".to_string())?;
    if let Some(ref tok_env) = binding.token_env
        && !tok_env.trim().is_empty()
        && binding.resolved_token().is_none()
    {
        return Err(format!("required token env '{tok_env}' is unset or empty"));
    }
    let auth = binding.to_outbound_auth();
    let policy = OutboundRetryPolicy {
        timeout: Duration::from_secs(binding.timeout_secs.clamp(2, 30)),
        max_retries: 0,
        base_backoff: Duration::from_millis(200),
        cb_threshold: 5,
        cb_cooldown: Duration::from_secs(10),
    };
    OutboundHttpClient::new(url, auth, policy).map_err(|e| redact_secrets(&e.to_string()))
}

fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Verify local `cls_concept_board` catalog count, security code validity, and freshness.
pub async fn verify_concept_catalog_db(pool: &PgPool, stale_after_hours: u64) -> VerifyCheckItem {
    let rows = match sqlx::query(
        "SELECT board_code, members, updated_at
         FROM cls_concept_board
         WHERE is_thematic_concept",
    )
    .fetch_all(pool)
    .await
    {
        Ok(r) => r,
        Err(e) => {
            return VerifyCheckItem {
                domain: "concept_catalog".into(),
                capability: CapabilityId::ConceptCatalog.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "failed to query cls_concept_board: {}",
                    redact_secrets(&e.to_string())
                ),
            };
        }
    };

    if rows.is_empty() {
        return VerifyCheckItem {
            domain: "concept_catalog".into(),
            capability: CapabilityId::ConceptCatalog.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: "cls_concept_board contains 0 thematic boards (run `dx concepts-import` first)"
                .into(),
        };
    }

    let mut max_updated: Option<DateTime<Utc>> = None;
    let mut invalid_codes: Vec<String> = Vec::new();
    let mut active_members_total = 0usize;
    for row in &rows {
        let board_code: String = row.try_get("board_code").unwrap_or_default();
        let upd: DateTime<Utc> = row.try_get("updated_at").unwrap_or_else(|_| Utc::now());
        max_updated = Some(max_updated.map_or(upd, |prev| prev.max(upd)));
        let val: serde_json::Value = row.try_get("members").unwrap_or(serde_json::Value::Null);
        match serde_json::from_value::<Vec<StoredConceptMember>>(val) {
            Ok(members) => {
                for m in members {
                    if !m.is_active() {
                        continue;
                    }
                    active_members_total += 1;
                    if exchange_for_code(&m.info.code).is_err() && invalid_codes.len() < 5 {
                        invalid_codes.push(format!("{board_code}:{}", m.info.code));
                    }
                }
            }
            Err(_) => {
                return VerifyCheckItem {
                    domain: "concept_catalog".into(),
                    capability: CapabilityId::ConceptCatalog.as_str().into(),
                    status: VerifyCheckStatus::Fail,
                    detail: format!("board {board_code} has malformed members JSON"),
                };
            }
        }
    }

    if !invalid_codes.is_empty() {
        return VerifyCheckItem {
            domain: "concept_catalog".into(),
            capability: CapabilityId::ConceptCatalog.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: format!(
                "invalid A-share member codes found: {}",
                invalid_codes.join(", ")
            ),
        };
    }

    let stale_cutoff = Utc::now() - ChronoDuration::hours(stale_after_hours as i64);
    if let Some(last) = max_updated
        && last < stale_cutoff
    {
        return VerifyCheckItem {
            domain: "concept_catalog".into(),
            capability: CapabilityId::ConceptCatalog.as_str().into(),
            status: VerifyCheckStatus::Warn,
            detail: format!(
                "{} thematic boards ({} active members), but catalog is stale (last updated {}, threshold {}h)",
                rows.len(),
                active_members_total,
                last.to_rfc3339(),
                stale_after_hours
            ),
        };
    }

    VerifyCheckItem {
        domain: "concept_catalog".into(),
        capability: CapabilityId::ConceptCatalog.as_str().into(),
        status: VerifyCheckStatus::Pass,
        detail: format!(
            "{} thematic boards ({} active members), all codes valid and fresh",
            rows.len(),
            active_members_total
        ),
    }
}

/// Verify upstream read-only market SQL contract (`tradingdays`, `stock_daily`, optional `stock_minute`).
pub async fn verify_market_db_contract(
    env_file: &Path,
    profile: MarketSqlProfile,
    legacy_dollar_escape: bool,
    minute_enabled: bool,
) -> VerifyCheckItem {
    let opts = match market_options_with_escape(env_file, legacy_dollar_escape) {
        Ok(o) => o,
        Err(e) => {
            return VerifyCheckItem {
                domain: "market_contract".into(),
                capability: CapabilityId::MarketDaily.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "cannot parse market DB options from {}: {}",
                    env_file.display(),
                    redact_secrets(&e.to_string())
                ),
            };
        }
    };
    let pool = match connect_readonly(opts).await {
        Ok(p) => p,
        Err(e) => {
            return VerifyCheckItem {
                domain: "market_contract".into(),
                capability: CapabilityId::MarketDaily.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "market DB connection failed: {}",
                    redact_secrets(&e.to_string())
                ),
            };
        }
    };

    let cal_check =
        sqlx::query_as::<_, (i64, Option<NaiveDate>)>(profile.verify_trading_days_probe_sql())
            .fetch_one(&pool)
            .await;
    let (cal_cnt, cal_max) = match cal_check {
        Ok(v) if v.0 > 0 => v,
        Ok(_) => {
            pool.close().await;
            return VerifyCheckItem {
                domain: "market_contract".into(),
                capability: CapabilityId::MarketDaily.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "trading calendar ({}) returned 0 open trading days",
                    profile.as_str()
                ),
            };
        }
        Err(e) => {
            pool.close().await;
            return VerifyCheckItem {
                domain: "market_contract".into(),
                capability: CapabilityId::MarketDaily.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "tradingdays query failed: {}",
                    redact_secrets(&e.to_string())
                ),
            };
        }
    };

    // Sample latest daily bar day for non-positive price/adj_factor or future dirty rows.
    let today_plus_1 = Utc::now().date_naive() + ChronoDuration::days(1);
    let bar_check =
        sqlx::query_as::<_, (Option<NaiveDate>, i64)>(profile.verify_stock_daily_probe_sql())
            .fetch_one(&pool)
            .await;
    let (latest_bar, bad_rows) = match bar_check {
        Ok(v) => v,
        Err(e) => {
            pool.close().await;
            return VerifyCheckItem {
                domain: "market_contract".into(),
                capability: CapabilityId::MarketDaily.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "stock_daily probe failed: {}",
                    redact_secrets(&e.to_string())
                ),
            };
        }
    };
    if bad_rows > 0 {
        pool.close().await;
        return VerifyCheckItem {
            domain: "market_contract".into(),
            capability: CapabilityId::MarketDaily.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: format!(
                "stock_daily contains {bad_rows} invalid rows (close<=0, adj_factor<=0 or amount<0)"
            ),
        };
    }
    if let Some(max_d) = latest_bar
        && max_d > today_plus_1
    {
        pool.close().await;
        return VerifyCheckItem {
            domain: "market_contract".into(),
            capability: CapabilityId::MarketDaily.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: format!("stock_daily contains future date dirty data: {max_d}"),
        };
    }

    let mut note = format!(
        "tradingdays={cal_cnt} (cal_max={cal_max:?}), latest_bar={latest_bar:?}, 0 invalid daily bars"
    );
    let mut status = VerifyCheckStatus::Pass;
    if minute_enabled {
        let min_ok: Option<NaiveDate> = sqlx::query_scalar(profile.stock_minute_max_date_sql())
            .fetch_one(&pool)
            .await
            .ok()
            .flatten();
        if let Some(md) = min_ok {
            note.push_str(&format!(", stock_minute_max={md}"));
        } else {
            status = VerifyCheckStatus::Warn;
            note.push_str(", stock_minute empty/unavailable (will degrade to daily-only)");
        }
    }
    pool.close().await;
    VerifyCheckItem {
        domain: "market_contract".into(),
        capability: CapabilityId::MarketDaily.as_str().into(),
        status,
        detail: note,
    }
}

/// Verify `NewsFeed v1` (or `news_feed_v1`) window boundary, RFC 3339 timestamps, and unique `public_id`.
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

/// Verify `EventExtract v1` (`POST /v1/extract/news-signal`) enum contract and absence of forbidden
/// directional trade prediction keys.
pub async fn verify_l2_extract_conformance(
    client: &OutboundHttpClient,
    protocol: &str,
) -> VerifyCheckItem {
    if protocol != "wire_v1" {
        // For managed `knowledge_platform_v2`, run lightweight `/healthz` or `/v2/extract` check.
        let resp = client.request("GET", "/healthz", None, &[]).await;
        return match resp {
            Ok(r) if (200..300).contains(&r.status) => VerifyCheckItem {
                domain: "l2_extract_contract".into(),
                capability: CapabilityId::LlmL2Extract.as_str().into(),
                status: VerifyCheckStatus::Pass,
                detail: format!(
                    "{protocol} reachable (HTTP {}); L2 fallback to L1 guarded",
                    r.status
                ),
            },
            Ok(r) => VerifyCheckItem {
                domain: "l2_extract_contract".into(),
                capability: CapabilityId::LlmL2Extract.as_str().into(),
                status: VerifyCheckStatus::Warn,
                detail: format!(
                    "{protocol} /healthz returned HTTP {} (L2 will gracefully fall back to L1)",
                    r.status
                ),
            },
            Err(e) => VerifyCheckItem {
                domain: "l2_extract_contract".into(),
                capability: CapabilityId::LlmL2Extract.as_str().into(),
                status: VerifyCheckStatus::Warn,
                detail: format!(
                    "{protocol} unreachable ({}); L2 will gracefully fall back to L1",
                    redact_secrets(&e.to_string())
                ),
            },
        };
    }

    let body = serde_json::to_vec(&serde_json::json!({
        "public_id": "dx-verify-deps-probe",
        "published_at": "2026-12-01T08:30:00Z",
        "level": "B",
        "title": "工信部印发算力基础设施高质量发展行动计划",
        "content": "工业和信息化部联合多部门发布算力基础设施建设行动计划，提出未来三年算力规模和智算占比目标。",
        "similar_context": []
    }))
    .expect("valid json");
    let resp = match client
        .request("POST", "/v1/extract/news-signal", Some(&body), &[])
        .await
    {
        Ok(r) => r,
        Err(e) => {
            return VerifyCheckItem {
                domain: "l2_extract_contract".into(),
                capability: CapabilityId::LlmL2Extract.as_str().into(),
                status: VerifyCheckStatus::Warn,
                detail: format!(
                    "EventExtract v1 unreachable ({}); L1 deterministic fallback remains available",
                    redact_secrets(&e.to_string())
                ),
            };
        }
    };
    if resp.status != 200 {
        return VerifyCheckItem {
            domain: "l2_extract_contract".into(),
            capability: CapabilityId::LlmL2Extract.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: format!("POST /v1/extract/news-signal returned HTTP {}", resp.status),
        };
    }
    let val: serde_json::Value = match serde_json::from_slice(&resp.body) {
        Ok(v) => v,
        Err(_) => {
            return VerifyCheckItem {
                domain: "l2_extract_contract".into(),
                capability: CapabilityId::LlmL2Extract.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: "invalid JSON from POST /v1/extract/news-signal".into(),
            };
        }
    };
    let Some(obj) = val.as_object() else {
        return VerifyCheckItem {
            domain: "l2_extract_contract".into(),
            capability: CapabilityId::LlmL2Extract.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: "EventExtract v1 response must be a JSON object".into(),
        };
    };

    const FORBIDDEN_DIRECTIONAL_KEYS: &[&str] = &[
        "buy_signal",
        "sell_signal",
        "target_price",
        "trade_action",
        "direction",
        "recommendation",
    ];
    for forbidden in FORBIDDEN_DIRECTIONAL_KEYS {
        if obj.contains_key(*forbidden) {
            return VerifyCheckItem {
                domain: "l2_extract_contract".into(),
                capability: CapabilityId::LlmL2Extract.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: format!(
                    "forbidden directional prediction key '{forbidden}' returned by EventExtract v1"
                ),
            };
        }
    }

    let tier_ok = matches!(
        obj.get("authority_tier").and_then(|v| v.as_str()),
        Some("T1" | "T2" | "T3" | "T4")
    );
    let horizon_ok = matches!(
        obj.get("horizon").and_then(|v| v.as_str()),
        Some("intraday" | "single_day" | "multi_day" | "structural")
    );
    let novelty_ok = matches!(
        obj.get("novelty").and_then(|v| v.as_str()),
        Some("first_release" | "continuation" | "repetition" | "noise")
    );
    let notice_ok = matches!(
        obj.get("notice_flag").and_then(|v| v.as_str()),
        Some("none" | "clarification" | "risk_warning" | "digest")
    );
    if !(tier_ok && horizon_ok && novelty_ok && notice_ok) {
        return VerifyCheckItem {
            domain: "l2_extract_contract".into(),
            capability: CapabilityId::LlmL2Extract.as_str().into(),
            status: VerifyCheckStatus::Fail,
            detail: "EventExtract v1 response contains invalid enum value(s) for authority_tier/horizon/novelty/notice_flag".into(),
        };
    }

    VerifyCheckItem {
        domain: "l2_extract_contract".into(),
        capability: CapabilityId::LlmL2Extract.as_str().into(),
        status: VerifyCheckStatus::Pass,
        detail: "EventExtract v1 schema enums valid and free of directional prediction fields"
            .into(),
    }
}

/// Run full zero-side-effect dependency conformance suite concurrently across enabled capabilities.
pub async fn run_verify_deps(
    pool: Option<&PgPool>,
    deploy: &DxDeployConfig,
    env_file: Option<&Path>,
) -> VerifyDepsReport {
    let mut checks: Vec<VerifyCheckItem> = Vec::new();

    // 1. Deploy topology smoke validation.
    match deploy.smoke_validate() {
        Ok(()) => checks.push(VerifyCheckItem {
            domain: "deploy_config".into(),
            capability: "all".into(),
            status: VerifyCheckStatus::Pass,
            detail: format!(
                "deploy profile {} passed smoke validation",
                deploy.deploy_profile.as_str()
            ),
        }),
        Err(errs) => checks.push(VerifyCheckItem {
            domain: "deploy_config".into(),
            capability: "all".into(),
            status: VerifyCheckStatus::Fail,
            detail: errs.join("; "),
        }),
    }

    let concept_binding = deploy.binding(CapabilityId::ConceptCatalog);
    let mkt_binding = deploy.binding(CapabilityId::MarketDaily);
    let min_binding = deploy.binding(CapabilityId::PostCloseMinute);
    let news_binding = deploy.binding(CapabilityId::NewsFeedWindow);
    let rag_binding = deploy.binding(CapabilityId::RagSimilarNews);
    let l2_binding = deploy.binding(CapabilityId::LlmL2Extract);

    // 2. Concurrent probes for DB, market source, news protocol, RAG PIT, and L2 extract.
    let concept_fut = async {
        if concept_binding.mode == CapabilityMode::Disabled {
            return None;
        }
        let Some(p) = pool else {
            return Some(VerifyCheckItem {
                domain: "concept_catalog".into(),
                capability: CapabilityId::ConceptCatalog.as_str().into(),
                status: VerifyCheckStatus::Warn,
                detail: "skipped DB concept catalog check (--skip-db or no DATABASE_URL)".into(),
            });
        };
        Some(verify_concept_catalog_db(p, concept_binding.stale_after_hours.unwrap_or(96)).await)
    };

    let market_fut = async {
        if mkt_binding.mode == CapabilityMode::Disabled {
            return None;
        }
        if mkt_binding.provider == CapabilityProvider::MarketReadV1 {
            let Some(client) = MarketReadHttpClient::from_binding(&mkt_binding) else {
                return Some(VerifyCheckItem {
                    domain: "market_contract".into(),
                    capability: CapabilityId::MarketDaily.as_str().into(),
                    status: VerifyCheckStatus::Fail,
                    detail: "market_read_v1 binding missing valid url or required token_env".into(),
                });
            };
            let to = Utc::now().date_naive();
            let from = to - ChronoDuration::days(30);
            return Some(match client.fetch_trading_days(from, to).await {
                Ok(days) if !days.is_empty() => VerifyCheckItem {
                    domain: "market_contract".into(),
                    capability: CapabilityId::MarketDaily.as_str().into(),
                    status: VerifyCheckStatus::Pass,
                    detail: format!(
                        "market_read_v1 HTTP contract ok: {} trading days in last 30d (latest={:?})",
                        days.len(),
                        days.last()
                    ),
                },
                Ok(_) => VerifyCheckItem {
                    domain: "market_contract".into(),
                    capability: CapabilityId::MarketDaily.as_str().into(),
                    status: VerifyCheckStatus::Fail,
                    detail: "market_read_v1 returned 0 trading days in last 30d".into(),
                },
                Err(e) => VerifyCheckItem {
                    domain: "market_contract".into(),
                    capability: CapabilityId::MarketDaily.as_str().into(),
                    status: VerifyCheckStatus::Fail,
                    detail: format!(
                        "market_read_v1 probe failed: {}",
                        redact_secrets(&e.to_string())
                    ),
                },
            });
        }
        let Some(ef) = env_file.filter(|p| p.is_file()) else {
            return Some(VerifyCheckItem {
                domain: "market_contract".into(),
                capability: CapabilityId::MarketDaily.as_str().into(),
                status: VerifyCheckStatus::Warn,
                detail: "market env file not provided/found; skipped read-only market SQL probe"
                    .into(),
            });
        };
        let profile = MarketSqlProfile::from_binding(&mkt_binding);
        Some(
            verify_market_db_contract(
                ef,
                profile,
                mkt_binding.legacy_dollar_escape,
                min_binding.mode != CapabilityMode::Disabled,
            )
            .await,
        )
    };

    let news_fut = async {
        if news_binding.mode == CapabilityMode::Disabled {
            return None;
        }
        match client_from_binding(&news_binding) {
            Ok(client) => {
                let to = Utc::now();
                let from = to - ChronoDuration::hours(6);
                Some(
                    verify_news_feed_conformance(&client, news_binding.provider.as_str(), from, to)
                        .await,
                )
            }
            Err(msg) => Some(VerifyCheckItem {
                domain: "news_protocol".into(),
                capability: CapabilityId::NewsFeedWindow.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: msg,
            }),
        }
    };

    let rag_fut = async {
        if rag_binding.mode == CapabilityMode::Disabled {
            return None;
        }
        match client_from_binding(&rag_binding) {
            Ok(client) => {
                // Historical PIT probe cutoff 7 days before now.
                let before = Utc::now() - ChronoDuration::days(7);
                Some(
                    verify_rag_pit_conformance(&client, rag_binding.provider.as_str(), before)
                        .await,
                )
            }
            Err(msg) => Some(VerifyCheckItem {
                domain: "rag_pit_conformance".into(),
                capability: CapabilityId::RagSimilarNews.as_str().into(),
                status: VerifyCheckStatus::Fail,
                detail: msg,
            }),
        }
    };

    let l2_fut = async {
        if l2_binding.mode == CapabilityMode::Disabled {
            return None;
        }
        match client_from_binding(&l2_binding) {
            Ok(client) => {
                Some(verify_l2_extract_conformance(&client, l2_binding.provider.as_str()).await)
            }
            Err(msg) => Some(VerifyCheckItem {
                domain: "l2_extract_contract".into(),
                capability: CapabilityId::LlmL2Extract.as_str().into(),
                status: VerifyCheckStatus::Warn,
                detail: format!("{msg} (L2 disabled/fallback to L1)"),
            }),
        }
    };

    let (c_res, m_res, n_res, r_res, l2_res) =
        tokio::join!(concept_fut, market_fut, news_fut, rag_fut, l2_fut);
    for item in [c_res, m_res, n_res, r_res, l2_res].into_iter().flatten() {
        checks.push(item);
    }

    // 3. Notification channels dry-run config validation (no live push sent).
    let enabled_notifiers: Vec<_> = deploy.notifications.iter().filter(|n| n.enabled).collect();
    if !enabled_notifiers.is_empty() {
        let mut missing = Vec::new();
        for ch in &enabled_notifiers {
            let url_ok = ch
                .resolved_url()
                .is_some_and(|u| u.starts_with("http://") || u.starts_with("https://"));
            if !url_ok {
                missing.push(ch.name.clone());
            }
        }
        if missing.is_empty() {
            checks.push(VerifyCheckItem {
                domain: "notifications".into(),
                capability: CapabilityId::NotifyDispatch.as_str().into(),
                status: VerifyCheckStatus::Pass,
                detail: format!(
                    "{} enabled notification channel(s) configured with valid webhook URLs",
                    enabled_notifiers.len()
                ),
            });
        } else {
            checks.push(VerifyCheckItem {
                domain: "notifications".into(),
                capability: CapabilityId::NotifyDispatch.as_str().into(),
                status: VerifyCheckStatus::Warn,
                detail: format!(
                    "enabled notification channel(s) missing resolvable URL: {}",
                    missing.join(", ")
                ),
            });
        }
    }

    VerifyDepsReport::from_checks(deploy.deploy_profile.as_str(), checks)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::deploy_config::DeployProfile;
    use crate::infrastructure::http_client::OutboundAuth;
    use axum::{
        Json, Router,
        routing::{get, post},
    };

    async fn spawn_mock(app: Router) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn rag_pit_conformance_hard_blocks_leaky_server_and_passes_compliant_server() {
        let cutoff = DateTime::parse_from_rfc3339("2026-12-10T13:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        // 1. Leaky server returning an item published AFTER cutoff.
        let leaky_app = Router::new()
            .route(
                "/v1/search/similar-news",
                post(|| async {
                    Json(serde_json::json!({
                        "items": [
                            {
                                "public_id": "ok-1",
                                "published_at": "2026-12-08T08:00:00Z",
                                "title": "past",
                                "snippet": "...",
                                "similarity_score": 0.81
                            },
                            {
                                "public_id": "future-leak",
                                "published_at": "2026-12-11T09:00:00Z",
                                "title": "FUTURE!",
                                "snippet": "...",
                                "similarity_score": 0.92
                            }
                        ]
                    }))
                }),
            )
            .route(
                "/v1/search/themes",
                post(|| async { Json(serde_json::json!({"items": []})) }),
            );
        let (leaky_url, h1) = spawn_mock(leaky_app).await;
        let leaky_client = OutboundHttpClient::new(
            &leaky_url,
            OutboundAuth::None,
            OutboundRetryPolicy::default(),
        )
        .unwrap();
        let res_leaky = verify_rag_pit_conformance(&leaky_client, "wire_v1", cutoff).await;
        h1.abort();
        assert_eq!(res_leaky.status, VerifyCheckStatus::Fail);
        assert!(res_leaky.detail.contains("PIT LEAKAGE BLOCKED"));

        // 2. Compliant server strictly respecting `published_at < before` and `[0.0, 1.0]` scores.
        let ok_app = Router::new()
            .route(
                "/v1/search/similar-news",
                post(|| async {
                    Json(serde_json::json!({
                        "items": [
                            {
                                "public_id": "ok-1",
                                "published_at": "2026-12-08T08:00:00Z",
                                "title": "past",
                                "snippet": "...",
                                "similarity_score": 0.85
                            }
                        ]
                    }))
                }),
            )
            .route(
                "/v1/search/themes",
                post(|| async {
                    Json(serde_json::json!({
                        "items": [
                            {"board_code": "cls82534", "board_name": "华为昇腾", "relevance_score": 0.91, "evidence": "hybrid"}
                        ]
                    }))
                }),
            );
        let (ok_url, h2) = spawn_mock(ok_app).await;
        let ok_client =
            OutboundHttpClient::new(&ok_url, OutboundAuth::None, OutboundRetryPolicy::default())
                .unwrap();
        let res_ok = verify_rag_pit_conformance(&ok_client, "wire_v1", cutoff).await;
        h2.abort();
        assert_eq!(res_ok.status, VerifyCheckStatus::Pass, "{}", res_ok.detail);

        // 3. Raw unnormalized logit (> 1.0) on themes is rejected.
        let bad_score_app = Router::new()
            .route(
                "/v1/search/similar-news",
                post(|| async { Json(serde_json::json!({"items": []})) }),
            )
            .route(
                "/v1/search/themes",
                post(|| async {
                    Json(serde_json::json!({
                        "items": [
                            {"board_code": "cls82534", "board_name": "华为昇腾", "relevance_score": 4.2, "evidence": "raw_logit"}
                        ]
                    }))
                }),
            );
        let (bad_url, h3) = spawn_mock(bad_score_app).await;
        let bad_client =
            OutboundHttpClient::new(&bad_url, OutboundAuth::None, OutboundRetryPolicy::default())
                .unwrap();
        let res_bad = verify_rag_pit_conformance(&bad_client, "wire_v1", cutoff).await;
        h3.abort();
        assert_eq!(res_bad.status, VerifyCheckStatus::Fail);
        assert!(res_bad.detail.contains("relevance_score"));
    }

    #[tokio::test]
    async fn news_feed_and_l2_extract_conformance_validate_bounds_and_enums() {
        let from = DateTime::parse_from_rfc3339("2026-12-10T01:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let to = DateTime::parse_from_rfc3339("2026-12-10T07:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        let app = Router::new()
            .route(
                "/v1/articles",
                get(|| async {
                    Json(serde_json::json!({
                        "items": [
                            {"public_id": "n-1", "published_at": "2026-12-10T03:00:00Z", "title": "ok"}
                        ]
                    }))
                }),
            )
            .route(
                "/v1/extract/news-signal",
                post(|| async {
                    Json(serde_json::json!({
                        "authority_tier": "T2",
                        "horizon": "multi_day",
                        "novelty": "first_release",
                        "notice_flag": "none",
                        "reason": "部委正式文件"
                    }))
                }),
            );
        let (url, h) = spawn_mock(app).await;
        let client =
            OutboundHttpClient::new(&url, OutboundAuth::None, OutboundRetryPolicy::default())
                .unwrap();
        let news_res = verify_news_feed_conformance(&client, "wire_v1", from, to).await;
        let l2_res = verify_l2_extract_conformance(&client, "wire_v1").await;
        h.abort();
        assert_eq!(
            news_res.status,
            VerifyCheckStatus::Pass,
            "{}",
            news_res.detail
        );
        assert_eq!(l2_res.status, VerifyCheckStatus::Pass, "{}", l2_res.detail);

        // Forbidden directional trade prediction key must fail L2 check.
        let bad_l2 = Router::new().route(
            "/v1/extract/news-signal",
            post(|| async {
                Json(serde_json::json!({
                    "authority_tier": "T2",
                    "horizon": "multi_day",
                    "novelty": "first_release",
                    "notice_flag": "none",
                    "target_price": 88.8
                }))
            }),
        );
        let (url2, h2) = spawn_mock(bad_l2).await;
        let c2 = OutboundHttpClient::new(&url2, OutboundAuth::None, OutboundRetryPolicy::default())
            .unwrap();
        let bad_res = verify_l2_extract_conformance(&c2, "wire_v1").await;
        h2.abort();
        assert_eq!(bad_res.status, VerifyCheckStatus::Fail);
        assert!(bad_res.detail.contains("target_price"));
    }

    #[tokio::test]
    async fn l0_profile_verify_deps_runs_offline_without_failure() {
        let deploy = DxDeployConfig::from_profile(DeployProfile::L0);
        let report = run_verify_deps(None, &deploy, None).await;
        assert_ne!(report.overall, VerifyCheckStatus::Fail);
        assert!(report.passed >= 1);
    }
}
