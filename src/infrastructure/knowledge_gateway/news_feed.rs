//! `NewsFeedClient` adapter for authoritative news windows, keyword search, and CDC outbox polling.
use crate::{
    application::error::Result,
    domain::error::DomainError,
    infrastructure::{
        deploy_config::{CapabilityBinding, CapabilityMode},
        http_client::{OutboundAuth, OutboundHttpClient, OutboundRetryPolicy},
    },
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::time::Duration;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdcNewsArticle {
    pub public_id: String,
    pub source: String,
    pub title: String,
    pub content: String,
    pub published_at: String,
    #[serde(default)]
    pub level: String,
    #[serde(default)]
    pub primary_topic: String,
    #[serde(default)]
    pub score: Option<i64>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdcOutboxItem {
    pub seq: i64,
    pub op: String,
    pub public_id: String,
    pub article: Option<CdcNewsArticle>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CdcOutboxBatch {
    pub after_seq: i64,
    pub next_seq: i64,
    pub max_seq: i64,
    pub has_more: bool,
    pub items: Vec<CdcOutboxItem>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CdcCursorResp {
    last_seq: i64,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewsPageResp {
    #[serde(default)]
    pub list: Vec<CdcNewsArticle>,
    #[serde(default)]
    pub total: usize,
}

fn percent_encode_rfc3339(s: &str) -> String {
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

#[derive(Clone, Debug)]
pub struct NewsFeedClient {
    client: OutboundHttpClient,
    protocol: String,
}

impl NewsFeedClient {
    pub fn from_url(raw_url: &str) -> Result<Self> {
        let client = OutboundHttpClient::new(
            raw_url,
            OutboundAuth::None,
            OutboundRetryPolicy {
                timeout: Duration::from_secs(15),
                max_retries: 1,
                ..OutboundRetryPolicy::default()
            },
        )?;
        Ok(Self {
            client,
            protocol: "news_feed_v1".into(),
        })
    }

    /// Construct from a `CapabilityBinding` honoring Tombstone semantics.
    pub fn from_binding(binding: &CapabilityBinding) -> Option<Self> {
        if binding.mode == CapabilityMode::Disabled {
            return None;
        }
        let url = binding
            .url
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())?;
        if let Some(ref tok_env) = binding.token_env
            && !tok_env.trim().is_empty()
            && binding.resolved_token().is_none()
        {
            return None;
        }
        let client =
            OutboundHttpClient::new(url, binding.to_outbound_auth(), binding.to_retry_policy())
                .ok()?;
        Some(Self {
            client,
            protocol: binding.provider.as_str().to_string(),
        })
    }

    pub fn protocol(&self) -> &str {
        &self.protocol
    }

    pub async fn get_cursor(&self, consumer_id: &str) -> Result<i64> {
        let path = format!("/v1/news/cdc-cursors/{consumer_id}");
        let resp = self.client.request("GET", &path, None, &[]).await?;
        let (status, bytes) = (resp.status, resp.body);
        if status == 404 {
            return Ok(0);
        }
        if status != 200 {
            tracing::warn!(status, consumer_id, "news-feed-service get_cursor non-200");
            return Err(DomainError::new(
                "upstream_error",
                "news_feed_service",
                "get_cursor returned non-200 status",
            )
            .into());
        }
        let parsed: CdcCursorResp = serde_json::from_slice(&bytes).map_err(|_| {
            DomainError::new(
                "upstream_decode",
                "news_feed_service",
                "invalid cursor json",
            )
        })?;
        Ok(parsed.last_seq.max(0))
    }

    pub async fn put_cursor(&self, consumer_id: &str, last_seq: i64) -> Result<()> {
        let path = format!("/v1/news/cdc-cursors/{consumer_id}");
        let body =
            serde_json::to_vec(&serde_json::json!({ "lastSeq": last_seq })).expect("valid json");
        let resp = self.client.request("PUT", &path, Some(&body), &[]).await?;
        let (status, bytes) = (resp.status, resp.body);
        if status != 200 && status != 204 {
            let msg: String = String::from_utf8_lossy(&bytes).chars().take(160).collect();
            tracing::warn!(status, consumer_id, body = %msg, "news-feed-service put_cursor non-200");
            return Err(DomainError::new(
                "upstream_error",
                "news_feed_service",
                "put_cursor returned non-200 status",
            )
            .into());
        }
        Ok(())
    }

    pub async fn fetch_cdc_outbox(&self, after_seq: i64, limit: usize) -> Result<CdcOutboxBatch> {
        let lim = limit.clamp(1, 200);
        let path = format!("/v1/news/cdc-outbox?after_seq={after_seq}&limit={lim}");
        let resp = self.client.request("GET", &path, None, &[]).await?;
        let (status, bytes) = (resp.status, resp.body);
        if status != 200 {
            tracing::warn!(
                status,
                after_seq,
                "news-feed-service fetch_cdc_outbox non-200"
            );
            return Err(DomainError::new(
                "upstream_error",
                "news_feed_service",
                "fetch_cdc_outbox returned non-200 status",
            )
            .into());
        }
        serde_json::from_slice(&bytes).map_err(|e| {
            tracing::debug!(error = %e, "invalid outbox batch json");
            DomainError::new(
                "upstream_decode",
                "news_feed_service",
                "invalid outbox batch json",
            )
            .into()
        })
    }

    /// Fetch all authoritative news articles in `[from, to]` via `news-feed-service` `/v1/news/page`.
    /// Automatically bisects the time window if a span exceeds the 5,000-article page cap, and
    /// returns an explicit error (triggering upstream fallback) if a span still hits the cap.
    pub async fn fetch_articles_in_window(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<CdcNewsArticle>> {
        use std::collections::HashSet;
        let mut all = Vec::new();
        let mut seen = HashSet::new();
        let mut stack: Vec<(DateTime<Utc>, DateTime<Utc>, u8)> = vec![(from, to, 0)];
        while let Some((win_from, win_to, depth)) = stack.pop() {
            let from_enc = percent_encode_rfc3339(&win_from.to_rfc3339());
            let to_enc = percent_encode_rfc3339(&win_to.to_rfc3339());
            let mut chunk = Vec::new();
            let mut page = 1usize;
            let mut truncated = false;
            let mut total_reported = 0usize;
            const MAX_PAGES: usize = 50;
            const PAGE_SIZE: usize = 100;
            while page <= MAX_PAGES {
                let path = format!(
                    "/v1/news/page?page={page}&pageSize={PAGE_SIZE}&from={from_enc}&to={to_enc}"
                );
                let resp = self.client.request("GET", &path, None, &[]).await?;
                let (status, bytes) = (resp.status, resp.body);
                if status != 200 {
                    tracing::warn!(
                        status,
                        page,
                        "news-feed-service fetch_articles_in_window non-200"
                    );
                    return Err(DomainError::new(
                        "upstream_error",
                        "news_feed_service",
                        "fetch_articles_in_window returned non-200 status",
                    )
                    .into());
                }
                let parsed: NewsPageResp = serde_json::from_slice(&bytes).map_err(|e| {
                    tracing::debug!(error = %e, "invalid news page window json");
                    DomainError::new("upstream_decode", "news_feed_service", "invalid page json")
                })?;
                if parsed.total > total_reported {
                    total_reported = parsed.total;
                }
                let batch_len = parsed.list.len();
                chunk.extend(parsed.list);
                if batch_len < PAGE_SIZE || (parsed.total > 0 && chunk.len() >= parsed.total) {
                    break;
                }
                if page == MAX_PAGES {
                    truncated = true;
                    break;
                }
                page += 1;
            }
            if truncated || (total_reported > 0 && chunk.len() < total_reported) {
                let span_secs = (win_to - win_from).num_seconds();
                if depth < 6 && span_secs >= 2 {
                    let mid = win_from + chrono::Duration::seconds(span_secs / 2);
                    tracing::warn!(
                        from = %win_from,
                        to = %win_to,
                        fetched = chunk.len(),
                        total = total_reported,
                        depth,
                        "news-feed-service window exceeded 5000-article cap; bisecting"
                    );
                    // Push right half first so left half pops in chronological order.
                    stack.push((mid, win_to, depth + 1));
                    stack.push((win_from, mid, depth + 1));
                    continue;
                }
                tracing::warn!(
                    from = %win_from,
                    to = %win_to,
                    fetched = chunk.len(),
                    total = total_reported,
                    depth,
                    "news-feed-service window truncated after max bisection depth"
                );
                return Err(DomainError::new(
                    "upstream_truncated",
                    "news_feed_service",
                    "news window exceeded 5000-article cap even after bisection",
                )
                .into());
            }
            for art in chunk {
                if seen.insert(art.public_id.clone()) {
                    all.push(art);
                }
            }
        }
        Ok(all)
    }

    pub async fn search_by_keyword(
        &self,
        keyword: &str,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
        limit: usize,
    ) -> Result<Vec<CdcNewsArticle>> {
        let kw = keyword.trim();
        if kw.is_empty() {
            return Ok(Vec::new());
        }
        let lim = limit.clamp(1, 100);
        let kw_enc = percent_encode_utf8(kw);
        let from_enc = percent_encode_rfc3339(&from.to_rfc3339());
        let to_enc = percent_encode_rfc3339(&to.to_rfc3339());
        let path = format!(
            "/v1/news/page?page=1&pageSize={lim}&keyword={kw_enc}&from={from_enc}&to={to_enc}"
        );
        let resp = self.client.request("GET", &path, None, &[]).await?;
        let (status, bytes) = (resp.status, resp.body);
        if status != 200 {
            tracing::warn!(status, keyword = %kw, "news-feed-service search_by_keyword non-200");
            return Err(DomainError::new(
                "upstream_error",
                "news_feed_service",
                "search_by_keyword returned non-200 status",
            )
            .into());
        }
        let parsed: NewsPageResp = serde_json::from_slice(&bytes).map_err(|e| {
            tracing::debug!(error = %e, "invalid search page json");
            DomainError::new("upstream_decode", "news_feed_service", "invalid page json")
        })?;
        Ok(parsed.list)
    }

    pub async fn fetch_recent_page(&self, limit: usize) -> Result<Vec<CdcNewsArticle>> {
        let lim = limit.clamp(1, 200);
        let path = format!("/v1/news/page?limit={lim}");
        let resp = self.client.request("GET", &path, None, &[]).await?;
        let (status, bytes) = (resp.status, resp.body);
        if status != 200 {
            tracing::warn!(status, "news-feed-service fetch_recent_page non-200");
            return Err(DomainError::new(
                "upstream_error",
                "news_feed_service",
                "fetch_recent_page returned non-200 status",
            )
            .into());
        }
        let parsed: NewsPageResp = serde_json::from_slice(&bytes).map_err(|e| {
            tracing::debug!(error = %e, "invalid page json");
            DomainError::new("upstream_decode", "news_feed_service", "invalid page json")
        })?;
        Ok(parsed.list)
    }
}

fn percent_encode_utf8(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() * 3);
    for b in raw.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}
