//! `EventExtract v1` schema conformance check and full `dx verify-deps` orchestrator.
use super::{
    VerifyCheckItem, VerifyCheckStatus, VerifyDepsReport, client_from_binding,
    verify_concept_catalog_db, verify_market_db_contract, verify_news_feed_conformance,
    verify_rag_pit_conformance,
};
use crate::infrastructure::{
    deploy_config::{CapabilityMode, DxDeployConfig},
    http_client::{OutboundHttpClient, redact_secrets},
    market_provider::{MarketReadHttpClient, MarketSqlProfile},
    ports::{CapabilityId, CapabilityProvider},
};
use chrono::{Duration as ChronoDuration, Utc};
use sqlx::PgPool;
use std::path::Path;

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
