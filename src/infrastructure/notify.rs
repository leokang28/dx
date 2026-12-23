//! Non-blocking multi-channel notification dispatcher (Feishu / WeCom / generic Webhook)
//! reusing `OutboundHttpClient` (RFC-0007 & RFC-0010).
//!
//! Guarantees:
//! - Off-path async delivery (`tokio::spawn`) NEVER blocks brief persistence or CDC cursor commits.
//! - 4xx errors and Feishu business-code (`code != 0`) failures NEVER retry.
//! - 5xx / transport errors retry boundedly via `OutboundHttpClient` (up to 3 attempts).
use crate::{
    domain::notify::{
        NotificationEvent, NotificationGuardState, format_feishu_card, format_wecom_markdown,
        webhook_hmac_signature,
    },
    infrastructure::{
        deploy_config::{DxDeployConfig, NotificationChannelDeploy},
        http_client::{OutboundAuth, OutboundHttpClient, OutboundRetryPolicy, redact_secrets},
    },
};
use chrono::Utc;
use serde::Serialize;
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ChannelKind {
    Feishu,
    WeCom,
    Webhook,
}

impl ChannelKind {
    fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "feishu" | "lark" => Self::Feishu,
            "wecom" | "qywx" | "wechat_work" => Self::WeCom,
            _ => Self::Webhook,
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Feishu => "feishu",
            Self::WeCom => "wecom",
            Self::Webhook => "webhook",
        }
    }
}

#[derive(Clone, Debug)]
struct ResolvedChannel {
    name: String,
    kind: ChannelKind,
    path_and_query: String,
    client: OutboundHttpClient,
    secret: Option<String>,
    cooldown_secs: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChannelDeliveryResult {
    pub channel: String,
    pub kind: String,
    pub ok: bool,
    pub status: Option<u16>,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct NotifyDispatchReport {
    pub event_type: String,
    pub suppressed: bool,
    pub channels_attempted: usize,
    pub channels_succeeded: usize,
    pub results: Vec<ChannelDeliveryResult>,
}

/// Split an absolute webhook URL (`https://host:port/path?query`) into `(base_origin, path_and_query)`
/// so `OutboundHttpClient` preserves webhook tokens carried in paths or query strings.
fn split_webhook_url(raw_url: &str) -> Option<(String, String)> {
    let trimmed = raw_url.trim();
    let (scheme, rest) = if let Some(r) = trimmed.strip_prefix("https://") {
        ("https", r)
    } else {
        ("http", trimmed.strip_prefix("http://")?)
    };
    let (authority, path_q) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        return None;
    }
    Some((format!("{scheme}://{authority}"), path_q.to_string()))
}

fn resolve_channel(cfg: &NotificationChannelDeploy) -> Option<ResolvedChannel> {
    if !cfg.enabled {
        return None;
    }
    let raw_url = cfg
        .url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            cfg.url_env
                .as_deref()
                .and_then(|k| std::env::var(k).ok())
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        })?;
    let (origin, path_and_query) = split_webhook_url(&raw_url)?;
    let secret = cfg
        .secret_env
        .as_deref()
        .and_then(|k| std::env::var(k).ok())
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let policy = OutboundRetryPolicy {
        timeout: Duration::from_secs(10),
        max_retries: 3,
        base_backoff: Duration::from_millis(250),
        cb_threshold: 5,
        cb_cooldown: Duration::from_secs(60),
    };
    let client = OutboundHttpClient::new(&origin, OutboundAuth::None, policy).ok()?;
    Some(ResolvedChannel {
        name: cfg.name.clone(),
        kind: ChannelKind::parse(&cfg.kind),
        path_and_query,
        client,
        secret,
        cooldown_secs: cfg.cooldown_secs,
    })
}

#[derive(Clone, Debug)]
pub struct NotificationDispatcher {
    channels: Arc<Vec<ResolvedChannel>>,
    guard: Arc<Mutex<NotificationGuardState>>,
}

impl NotificationDispatcher {
    pub fn from_deploy_config(deploy: &DxDeployConfig) -> Self {
        let channels: Vec<ResolvedChannel> = deploy
            .notifications
            .iter()
            .filter_map(resolve_channel)
            .collect();
        Self {
            channels: Arc::new(channels),
            guard: Arc::new(Mutex::new(NotificationGuardState::new())),
        }
    }

    pub fn enabled_channel_count(&self) -> usize {
        self.channels.len()
    }

    /// Fire-and-forget off-path async notification dispatch (RFC-0010 §2.1).
    /// Returns immediately and never blocks or fails the caller's critical business path.
    pub fn dispatch_async(&self, event: NotificationEvent) {
        if self.channels.is_empty() {
            return;
        }
        let this = self.clone();
        tokio::spawn(async move {
            let report = this.dispatch_sync(&event, false).await;
            if report.suppressed {
                tracing::debug!(
                    event_type = %report.event_type,
                    "notification suppressed by anti-spam guard"
                );
            } else {
                tracing::info!(
                    event_type = %report.event_type,
                    attempted = report.channels_attempted,
                    succeeded = report.channels_succeeded,
                    "async notification dispatch completed"
                );
            }
        });
    }

    /// Synchronously deliver `event` across all enabled channels concurrently (used by CLI tests
    /// and background spawned tasks).
    pub async fn dispatch_sync(
        &self,
        event: &NotificationEvent,
        bypass_guard: bool,
    ) -> NotifyDispatchReport {
        if self.channels.is_empty() {
            return NotifyDispatchReport {
                event_type: event.event_type_str().to_string(),
                suppressed: false,
                channels_attempted: 0,
                channels_succeeded: 0,
                results: Vec::new(),
            };
        }

        let now = Utc::now();
        let min_cooldown = self
            .channels
            .iter()
            .map(|c| c.cooldown_secs)
            .min()
            .unwrap_or(1800);
        if !bypass_guard {
            let allowed = self
                .guard
                .lock()
                .map(|mut g| g.should_dispatch(event, now, min_cooldown))
                .unwrap_or(true);
            if !allowed {
                return NotifyDispatchReport {
                    event_type: event.event_type_str().to_string(),
                    suppressed: true,
                    channels_attempted: 0,
                    channels_succeeded: 0,
                    results: Vec::new(),
                };
            }
        }

        // Dispatch across all enabled channels concurrently via JoinSet.
        let mut join_set = tokio::task::JoinSet::new();
        for idx in 0..self.channels.len() {
            let channels = Arc::clone(&self.channels);
            let ev = event.clone();
            join_set.spawn(async move { send_to_channel(&channels[idx], &ev).await });
        }
        let mut results = Vec::with_capacity(self.channels.len());
        while let Some(joined) = join_set.join_next().await {
            if let Ok(res) = joined {
                results.push(res);
            }
        }
        results.sort_by(|a, b| a.channel.cmp(&b.channel));
        let succeeded = results.iter().filter(|r| r.ok).count();

        if succeeded > 0
            && !bypass_guard
            && let Ok(mut g) = self.guard.lock()
        {
            g.record_dispatched(event, now);
        }

        NotifyDispatchReport {
            event_type: event.event_type_str().to_string(),
            suppressed: false,
            channels_attempted: results.len(),
            channels_succeeded: succeeded,
            results,
        }
    }
}

async fn send_to_channel(ch: &ResolvedChannel, event: &NotificationEvent) -> ChannelDeliveryResult {
    let ts = Utc::now().timestamp();
    let (body_bytes, extra_headers): (Vec<u8>, Vec<(String, String)>) = match ch.kind {
        ChannelKind::Feishu => {
            let payload = format_feishu_card(event, ts, ch.secret.as_deref());
            (serde_json::to_vec(&payload).unwrap_or_default(), Vec::new())
        }
        ChannelKind::WeCom => {
            let payload = format_wecom_markdown(event);
            (serde_json::to_vec(&payload).unwrap_or_default(), Vec::new())
        }
        ChannelKind::Webhook => {
            let raw = serde_json::to_vec(event).unwrap_or_default();
            let mut hdrs = Vec::new();
            if let Some(ref sec) = ch.secret {
                hdrs.push(("X-DX-Timestamp".into(), ts.to_string()));
                hdrs.push((
                    "X-DX-Signature".into(),
                    webhook_hmac_signature(sec, ts, &raw),
                ));
            }
            (raw, hdrs)
        }
    };

    let hdr_refs: Vec<(&str, &str)> = extra_headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    match ch
        .client
        .request("POST", &ch.path_and_query, Some(&body_bytes), &hdr_refs)
        .await
    {
        Ok(resp) => {
            if !(200..300).contains(&resp.status) {
                return ChannelDeliveryResult {
                    channel: ch.name.clone(),
                    kind: ch.kind.as_str().into(),
                    ok: false,
                    status: Some(resp.status),
                    detail: format!("HTTP {}", resp.status),
                };
            }
            // Feishu & WeCom business error detection on HTTP 200 (never retries!).
            if matches!(ch.kind, ChannelKind::Feishu | ChannelKind::WeCom)
                && let Ok(val) = serde_json::from_slice::<serde_json::Value>(&resp.body)
            {
                let biz_code = val
                    .get("code")
                    .or_else(|| val.get("errcode"))
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0);
                if biz_code != 0 {
                    let msg = val
                        .get("msg")
                        .or_else(|| val.get("errmsg"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("business error");
                    return ChannelDeliveryResult {
                        channel: ch.name.clone(),
                        kind: ch.kind.as_str().into(),
                        ok: false,
                        status: Some(resp.status),
                        detail: format!("business error code={biz_code}: {}", redact_secrets(msg)),
                    };
                }
            }
            ChannelDeliveryResult {
                channel: ch.name.clone(),
                kind: ch.kind.as_str().into(),
                ok: true,
                status: Some(resp.status),
                detail: "delivered".into(),
            }
        }
        Err(e) => ChannelDeliveryResult {
            channel: ch.name.clone(),
            kind: ch.kind.as_str().into(),
            ok: false,
            status: None,
            detail: redact_secrets(&e.to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Json, Router, http::StatusCode, routing::post};
    use chrono::NaiveDate;
    use std::sync::atomic::{AtomicUsize, Ordering};

    async fn spawn_mock(app: Router) -> (String, tokio::task::JoinHandle<()>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let h = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        (format!("http://{addr}"), h)
    }

    fn sample_event() -> NotificationEvent {
        NotificationEvent::DailyBriefReady {
            report_date: NaiveDate::from_ymd_opt(2026, 12, 23).unwrap(),
            brief_version: "dx-daily-brief-v1".into(),
            as_of_shanghai: "2026-12-23 21:00:00".into(),
            market_summary: "涨3200/跌1700".into(),
            macro_lights_line: "常态 · 中位转强 · 有真主线".into(),
            charter_tier: "进攻档".into(),
            position_cap_pct: 30,
            top_mainlines: vec!["#1 华为昇腾".into()],
            watchlist_lines: vec!["[主力] 000158.SZ 常山北明".into()],
            redline_alerts: vec![],
            emerging_clues: vec![],
        }
    }

    #[tokio::test]
    async fn dispatcher_does_not_retry_4xx_retries_5xx_and_flags_feishu_business_error() {
        let c400 = Arc::new(AtomicUsize::new(0));
        let c500 = Arc::new(AtomicUsize::new(0));
        let c_feishu = Arc::new(AtomicUsize::new(0));

        let c400_h = c400.clone();
        let c500_h = c500.clone();
        let cf_h = c_feishu.clone();

        let app = Router::new()
            .route(
                "/hook-400",
                post(move || {
                    let c = c400_h.clone();
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        (StatusCode::BAD_REQUEST, "bad req")
                    }
                }),
            )
            .route(
                "/hook-500-recover",
                post(move || {
                    let c = c500_h.clone();
                    async move {
                        let n = c.fetch_add(1, Ordering::SeqCst);
                        if n == 0 {
                            (StatusCode::INTERNAL_SERVER_ERROR, "temp err")
                        } else {
                            (StatusCode::OK, "ok")
                        }
                    }
                }),
            )
            .route(
                "/feishu-biz-err",
                post(move || {
                    let c = cf_h.clone();
                    async move {
                        c.fetch_add(1, Ordering::SeqCst);
                        Json(serde_json::json!({"code": 19021, "msg": "sign match fail"}))
                    }
                }),
            );
        let (base, handle) = spawn_mock(app).await;

        let deploy = DxDeployConfig {
            notifications: vec![
                NotificationChannelDeploy {
                    kind: "webhook".into(),
                    name: "bad400".into(),
                    enabled: true,
                    url: Some(format!("{base}/hook-400")),
                    ..NotificationChannelDeploy::default()
                },
                NotificationChannelDeploy {
                    kind: "webhook".into(),
                    name: "flaky500".into(),
                    enabled: true,
                    url: Some(format!("{base}/hook-500-recover")),
                    ..NotificationChannelDeploy::default()
                },
                NotificationChannelDeploy {
                    kind: "feishu".into(),
                    name: "feishu-bad".into(),
                    enabled: true,
                    url: Some(format!("{base}/feishu-biz-err")),
                    ..NotificationChannelDeploy::default()
                },
            ],
            ..DxDeployConfig::default()
        };

        let disp = NotificationDispatcher::from_deploy_config(&deploy);
        let ev = sample_event();
        let rep = disp.dispatch_sync(&ev, false).await;
        handle.abort();

        assert!(!rep.suppressed);
        assert_eq!(rep.channels_attempted, 3);
        assert_eq!(rep.channels_succeeded, 1);
        assert_eq!(c400.load(Ordering::SeqCst), 1, "4xx must NEVER retry");
        assert_eq!(
            c500.load(Ordering::SeqCst),
            2,
            "5xx should retry and succeed on attempt 2"
        );
        assert_eq!(
            c_feishu.load(Ordering::SeqCst),
            1,
            "Feishu HTTP 200 business error must NOT retry"
        );

        // Second dispatch of same DailyBriefReady event is suppressed by once-per-session guard.
        let rep2 = disp.dispatch_sync(&ev, false).await;
        assert!(rep2.suppressed);
    }
}
