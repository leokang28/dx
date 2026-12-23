//! Full-chain 11-capability status matrix (`GET /api/v2/system/capabilities`, RFC-0007 §4).
//!
//! Enforces the Tombstone Principle: an `external` capability missing required URL/credentials
//! reports `degraded` (`usable = false`) instead of silently falling back to loopback defaults.
use crate::{
    application::error::Result,
    infrastructure::{
        deploy_config::{CapabilityBinding, CapabilityMode, DxDeployConfig},
        ports::CapabilityId,
        store::PgStore,
    },
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sqlx::Row;
use std::time::Duration;

pub const CAPABILITY_CACHE_TTL: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityStatus {
    Usable,
    Fallback,
    Degraded,
    Disabled,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CapabilityEntry {
    pub id: String,
    pub layer: String,
    pub label: String,
    pub required: bool,
    pub mode: CapabilityMode,
    pub provider: String,
    pub status: CapabilityStatus,
    pub usable: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub freshness: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CapabilitySummary {
    pub usable: usize,
    pub fallback: usize,
    pub degraded: usize,
    pub disabled: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CapabilityMatrixResponse {
    pub deploy_profile: String,
    pub checked_at: DateTime<Utc>,
    pub summary: CapabilitySummary,
    pub capabilities: Vec<CapabilityEntry>,
}

fn eval_http_capability(
    id: CapabilityId,
    binding: &CapabilityBinding,
    client_ready: bool,
    extra_reason: Option<String>,
) -> CapabilityEntry {
    if binding.mode == CapabilityMode::Disabled {
        return CapabilityEntry {
            id: id.as_str().into(),
            layer: id.layer().into(),
            label: id.label().into(),
            required: id.required(),
            mode: binding.mode,
            provider: binding.provider.as_str().into(),
            status: CapabilityStatus::Disabled,
            usable: false,
            reason: None,
            freshness: None,
        };
    }

    // Tombstone check: explicit external mode without valid URL or required token env MUST fail-closed.
    let url_missing = binding
        .url
        .as_deref()
        .map(str::trim)
        .is_none_or(str::is_empty);
    if url_missing {
        return CapabilityEntry {
            id: id.as_str().into(),
            layer: id.layer().into(),
            label: id.label().into(),
            required: id.required(),
            mode: binding.mode,
            provider: binding.provider.as_str().into(),
            status: CapabilityStatus::Degraded,
            usable: false,
            reason: Some("未配置服务端点 URL".into()),
            freshness: None,
        };
    }
    if let Some(ref tok_env) = binding.token_env
        && !tok_env.trim().is_empty()
        && binding.resolved_token().is_none()
    {
        return CapabilityEntry {
            id: id.as_str().into(),
            layer: id.layer().into(),
            label: id.label().into(),
            required: id.required(),
            mode: binding.mode,
            provider: binding.provider.as_str().into(),
            status: CapabilityStatus::Degraded,
            usable: false,
            reason: Some(format!("缺少鉴权环境变量 {tok_env}")),
            freshness: None,
        };
    }

    let (status, usable, reason) = if client_ready {
        (CapabilityStatus::Usable, true, extra_reason)
    } else {
        (
            CapabilityStatus::Degraded,
            false,
            extra_reason.or_else(|| Some("服务端点未就绪或客户端初始化失败".into())),
        )
    };

    CapabilityEntry {
        id: id.as_str().into(),
        layer: id.layer().into(),
        label: id.label().into(),
        required: id.required(),
        mode: binding.mode,
        provider: binding.provider.as_str().into(),
        status,
        usable,
        reason,
        freshness: None,
    }
}

#[derive(Clone, Debug, Default)]
pub struct CapabilityProbeSnapshot {
    pub market_configured: bool,
    pub concept_count: i64,
    pub concept_updated_at: Option<DateTime<Utc>>,
    pub latest_brief_date: Option<chrono::NaiveDate>,
    pub latest_news_enriched_at: Option<DateTime<Utc>>,
    pub news_feed_ready: bool,
    pub news_db_configured: bool,
    pub knowledge_ready: bool,
}

/// Pure evaluation helper (testable without live external DB/HTTP).
pub fn build_capability_matrix(
    cfg: &DxDeployConfig,
    probe: &CapabilityProbeSnapshot,
) -> CapabilityMatrixResponse {
    let market_configured = probe.market_configured;
    let concept_count = probe.concept_count;
    let concept_updated_at = probe.concept_updated_at;
    let latest_brief_date = probe.latest_brief_date;
    let latest_news_enriched_at = probe.latest_news_enriched_at;
    let news_feed_ready = probe.news_feed_ready;
    let news_db_configured = probe.news_db_configured;
    let knowledge_ready = probe.knowledge_ready;
    let now = Utc::now();
    let mut entries = Vec::with_capacity(CapabilityId::ALL.len());

    for id in CapabilityId::ALL {
        let binding = cfg.binding(id);
        let entry = match id {
            CapabilityId::MarketDaily => {
                if binding.mode == CapabilityMode::Disabled {
                    CapabilityEntry {
                        id: id.as_str().into(),
                        layer: id.layer().into(),
                        label: id.label().into(),
                        required: true,
                        mode: binding.mode,
                        provider: binding.provider.as_str().into(),
                        status: CapabilityStatus::Degraded,
                        usable: false,
                        reason: Some("核心行情能力不可关闭".into()),
                        freshness: latest_brief_date.map(|d| d.to_string()),
                    }
                } else if market_configured {
                    CapabilityEntry {
                        id: id.as_str().into(),
                        layer: id.layer().into(),
                        label: id.label().into(),
                        required: true,
                        mode: binding.mode,
                        provider: binding.provider.as_str().into(),
                        status: CapabilityStatus::Usable,
                        usable: true,
                        reason: None,
                        freshness: latest_brief_date.map(|d| d.to_string()),
                    }
                } else {
                    CapabilityEntry {
                        id: id.as_str().into(),
                        layer: id.layer().into(),
                        label: id.label().into(),
                        required: true,
                        mode: binding.mode,
                        provider: binding.provider.as_str().into(),
                        status: CapabilityStatus::Degraded,
                        usable: false,
                        reason: Some("未配置只读行情源 (EXTERNAL_DB_*)".into()),
                        freshness: latest_brief_date.map(|d| d.to_string()),
                    }
                }
            }
            CapabilityId::PostCloseMinute => {
                if binding.mode == CapabilityMode::Disabled {
                    eval_http_capability(id, &binding, false, None)
                } else {
                    CapabilityEntry {
                        id: id.as_str().into(),
                        layer: id.layer().into(),
                        label: id.label().into(),
                        required: false,
                        mode: binding.mode,
                        provider: binding.provider.as_str().into(),
                        status: if market_configured {
                            CapabilityStatus::Usable
                        } else {
                            CapabilityStatus::Degraded
                        },
                        usable: market_configured,
                        reason: (!market_configured).then(|| "未配置只读行情分钟源".into()),
                        freshness: latest_brief_date.map(|d| d.to_string()),
                    }
                }
            }
            CapabilityId::AuxShortTerm => eval_http_capability(id, &binding, false, None),
            CapabilityId::ConceptCatalog => {
                let stale_hours = binding.stale_after_hours.unwrap_or(96) as i64;
                let (status, usable, reason) = if concept_count <= 0 {
                    (
                        CapabilityStatus::Degraded,
                        false,
                        Some("概念目录为空，请执行概念导入".into()),
                    )
                } else if let Some(upd) = concept_updated_at
                    && (now - upd).num_hours() > stale_hours
                {
                    (
                        CapabilityStatus::Degraded,
                        true,
                        Some(format!(
                            "概念目录已超过 {} 小时未更新",
                            (now - upd).num_hours()
                        )),
                    )
                } else {
                    (CapabilityStatus::Usable, true, None)
                };
                CapabilityEntry {
                    id: id.as_str().into(),
                    layer: id.layer().into(),
                    label: id.label().into(),
                    required: true,
                    mode: binding.mode,
                    provider: binding.provider.as_str().into(),
                    status,
                    usable,
                    reason,
                    freshness: concept_updated_at
                        .map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string()),
                }
            }
            CapabilityId::ConceptKpMirror => {
                eval_http_capability(id, &binding, knowledge_ready, None)
            }
            CapabilityId::NewsFeedWindow => {
                if binding.mode == CapabilityMode::Disabled {
                    eval_http_capability(id, &binding, false, None)
                } else if news_feed_ready {
                    let mut e = eval_http_capability(id, &binding, true, None);
                    e.freshness =
                        latest_news_enriched_at.map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string());
                    e
                } else if binding.fallback_news_db && news_db_configured {
                    CapabilityEntry {
                        id: id.as_str().into(),
                        layer: id.layer().into(),
                        label: id.label().into(),
                        required: false,
                        mode: binding.mode,
                        provider: "news_db_fallback".into(),
                        status: CapabilityStatus::Fallback,
                        usable: true,
                        reason: Some("主新闻服务不可用，已显式切换至只读 NEWS_DB 备源".into()),
                        freshness: latest_news_enriched_at
                            .map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string()),
                    }
                } else {
                    eval_http_capability(id, &binding, false, None)
                }
            }
            CapabilityId::NewsCdcStream => {
                let mut e = eval_http_capability(id, &binding, news_feed_ready, None);
                e.freshness =
                    latest_news_enriched_at.map(|t| t.format("%Y-%m-%d %H:%M UTC").to_string());
                e
            }
            CapabilityId::RagThemeMemberSearch
            | CapabilityId::RagSimilarNews
            | CapabilityId::LlmL2Extract => {
                eval_http_capability(id, &binding, knowledge_ready, None)
            }
            CapabilityId::NotifyDispatch => {
                let enabled_channels = cfg.notifications.iter().filter(|n| n.enabled).count();
                if binding.mode == CapabilityMode::Disabled && enabled_channels == 0 {
                    CapabilityEntry {
                        id: id.as_str().into(),
                        layer: id.layer().into(),
                        label: id.label().into(),
                        required: false,
                        mode: CapabilityMode::Disabled,
                        provider: binding.provider.as_str().into(),
                        status: CapabilityStatus::Disabled,
                        usable: false,
                        reason: None,
                        freshness: None,
                    }
                } else if enabled_channels > 0 {
                    CapabilityEntry {
                        id: id.as_str().into(),
                        layer: id.layer().into(),
                        label: id.label().into(),
                        required: false,
                        mode: CapabilityMode::External,
                        provider: format!("{enabled_channels}_channels"),
                        status: CapabilityStatus::Usable,
                        usable: true,
                        reason: None,
                        freshness: None,
                    }
                } else {
                    CapabilityEntry {
                        id: id.as_str().into(),
                        layer: id.layer().into(),
                        label: id.label().into(),
                        required: false,
                        mode: binding.mode,
                        provider: binding.provider.as_str().into(),
                        status: CapabilityStatus::Degraded,
                        usable: false,
                        reason: Some("已启用推送能力但未配置任何启用的通道".into()),
                        freshness: None,
                    }
                }
            }
        };
        entries.push(entry);
    }

    let summary = CapabilitySummary {
        usable: entries
            .iter()
            .filter(|e| e.status == CapabilityStatus::Usable)
            .count(),
        fallback: entries
            .iter()
            .filter(|e| e.status == CapabilityStatus::Fallback)
            .count(),
        degraded: entries
            .iter()
            .filter(|e| e.status == CapabilityStatus::Degraded)
            .count(),
        disabled: entries
            .iter()
            .filter(|e| e.status == CapabilityStatus::Disabled)
            .count(),
    };

    CapabilityMatrixResponse {
        deploy_profile: cfg.deploy_profile.as_str().into(),
        checked_at: now,
        summary,
        capabilities: entries,
    }
}

impl PgStore {
    /// Evaluate the 11-capability matrix using a 30s TTL cache + SingleFlight coalescing.
    pub async fn get_capability_matrix(&self) -> Result<CapabilityMatrixResponse> {
        if let Some(hit) = self
            .capability_matrix_cache
            .get_within(&(), CAPABILITY_CACHE_TTL)
        {
            return Ok(hit);
        }
        let _flight = self.singleflight.lock("system:capabilities").await;
        if let Some(hit) = self
            .capability_matrix_cache
            .get_within(&(), CAPABILITY_CACHE_TTL)
        {
            return Ok(hit);
        }

        // Parallel lightweight scalar probes (zero TOAST, zero blocking external network calls).
        let (concept_row, brief_date, news_ts) = tokio::join!(
            sqlx::query(
                "SELECT count(*)::bigint AS cnt, max(updated_at) AS max_upd FROM cls_concept_board"
            )
            .fetch_one(&self.pool),
            sqlx::query_scalar::<_, Option<chrono::NaiveDate>>(
                "SELECT max(market_session_date) FROM daily_brief WHERE is_trading_day = true"
            )
            .fetch_one(&self.pool),
            sqlx::query_scalar::<_, Option<DateTime<Utc>>>(
                "SELECT max(enriched_at) FROM news_enrichment"
            )
            .fetch_one(&self.pool),
        );

        let (concept_count, concept_updated_at) = match concept_row {
            Ok(row) => (
                row.try_get::<i64, _>("cnt").unwrap_or(0),
                row.try_get::<Option<DateTime<Utc>>, _>("max_upd")
                    .ok()
                    .flatten(),
            ),
            Err(_) => (0, None),
        };
        let latest_brief_date = brief_date.ok().flatten();
        let latest_news_enriched_at = news_ts.ok().flatten();

        let resp = build_capability_matrix(
            &self.deploy_config,
            &CapabilityProbeSnapshot {
                market_configured: self.has_market_source_configured(),
                concept_count,
                concept_updated_at,
                latest_brief_date,
                latest_news_enriched_at,
                news_feed_ready: self.news_feed_client.is_some(),
                news_db_configured: self.has_news_db_configured(),
                knowledge_ready: self.knowledge_gateway.is_some(),
            },
        );
        self.capability_matrix_cache.insert((), resp.clone());
        Ok(resp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::deploy_config::DeployProfile;

    #[test]
    fn matrix_always_emits_all_11_capabilities_and_enforces_tombstone() {
        let mut cfg = DxDeployConfig::from_profile(DeployProfile::L0);
        cfg.capabilities.insert(
            CapabilityId::RagSimilarNews.as_str().into(),
            CapabilityBinding {
                mode: CapabilityMode::External,
                provider: crate::infrastructure::ports::CapabilityProvider::WireV1,
                url: Some("https://rag.example.com".into()),
                token_env: Some("DX_MISSING_TEST_TOKEN_XYZ".into()),
                ..CapabilityBinding::default()
            },
        );
        let m = build_capability_matrix(
            &cfg,
            &CapabilityProbeSnapshot {
                market_configured: true,
                concept_count: 400,
                concept_updated_at: Some(Utc::now()),
                ..CapabilityProbeSnapshot::default()
            },
        );
        assert_eq!(m.capabilities.len(), 11);
        assert_eq!(
            m.summary.usable + m.summary.fallback + m.summary.degraded + m.summary.disabled,
            11
        );
        let rag = m
            .capabilities
            .iter()
            .find(|c| c.id == "rag_similar_news")
            .unwrap();
        assert_eq!(rag.status, CapabilityStatus::Degraded);
        assert!(!rag.usable);
        assert!(
            rag.reason
                .as_deref()
                .unwrap()
                .contains("DX_MISSING_TEST_TOKEN_XYZ")
        );
    }

    #[test]
    fn news_window_explicitly_marks_fallback_when_feed_down_and_news_db_available() {
        let cfg = DxDeployConfig::from_profile(DeployProfile::L1);
        let m = build_capability_matrix(
            &cfg,
            &CapabilityProbeSnapshot {
                market_configured: true,
                concept_count: 400,
                concept_updated_at: Some(Utc::now()),
                news_db_configured: true,
                ..CapabilityProbeSnapshot::default()
            },
        );
        let nw = m
            .capabilities
            .iter()
            .find(|c| c.id == "news_feed_window")
            .unwrap();
        assert_eq!(nw.status, CapabilityStatus::Fallback);
        assert!(nw.usable);
    }
}
