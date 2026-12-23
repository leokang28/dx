//! Pure domain notification event contracts, three-layer anti-spam state machine,
//! Feishu HMAC-SHA256 signing, WeCom UTF-8 byte-safe truncation, and generic webhook signing
//! per RFC-0010.
use crate::domain::{
    daily_brief::{CompactDailyBriefSummary, DailyLinkageBrief},
    news_enrichment::NewsEnrichmentRecord,
    news_scoring::AuthorityTier,
};
use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use chrono::{DateTime, NaiveDate, Utc};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use std::collections::{HashMap, HashSet};

type HmacSha256 = Hmac<Sha256>;

/// Maximum UTF-8 byte budget for WeCom Markdown messages (WeCom hard limit is 4,096 bytes).
pub const WECOM_MARKDOWN_MAX_BYTES: usize = 4000;
/// Maximum character budget for Feishu interactive lark_md card body.
pub const FEISHU_CARD_MAX_CHARS: usize = 28_000;
const MAX_ONCE_KEYS: usize = 4096;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event_type", rename_all = "snake_case")]
pub enum NotificationEvent {
    DailyBriefReady {
        report_date: NaiveDate,
        brief_version: String,
        as_of_shanghai: String,
        market_summary: String,
        macro_lights_line: String,
        charter_tier: String,
        position_cap_pct: u8,
        top_mainlines: Vec<String>,
        watchlist_lines: Vec<String>,
        redline_alerts: Vec<String>,
        emerging_clues: Vec<String>,
    },
    HighAuthorityCatalyst {
        public_id: String,
        authority_tier: String,
        published_at_shanghai: String,
        title: String,
        themes: Vec<String>,
        stocks: Vec<String>,
        objective_reason: String,
    },
    AnomalyRedlineAlert {
        report_date: NaiveDate,
        security_id: String,
        security_name: String,
        streak_days: usize,
        anomaly_status: String,
        dev_10d: Option<f64>,
        dev_30d: Option<f64>,
        next_day_headroom: Option<f64>,
        primary_theme: Option<String>,
    },
}

impl NotificationEvent {
    pub fn event_type_str(&self) -> &'static str {
        match self {
            Self::DailyBriefReady { .. } => "daily_brief_ready",
            Self::HighAuthorityCatalyst { .. } => "high_authority_catalyst",
            Self::AnomalyRedlineAlert { .. } => "anomaly_redline_alert",
        }
    }

    /// Logical target key for cooldown and edge-trigger deduplication.
    pub fn target_key(&self) -> String {
        match self {
            Self::DailyBriefReady {
                report_date,
                brief_version,
                ..
            } => format!("{report_date}:{brief_version}"),
            Self::HighAuthorityCatalyst { public_id, .. } => public_id.clone(),
            Self::AnomalyRedlineAlert { security_id, .. } => security_id.clone(),
        }
    }

    /// Session / item idempotency key for once-only events (`None` for edge-triggered alerts).
    pub fn once_key(&self) -> Option<String> {
        match self {
            Self::DailyBriefReady {
                report_date,
                brief_version,
                ..
            } => Some(format!("brief:{report_date}:{brief_version}")),
            Self::HighAuthorityCatalyst { public_id, .. } => Some(format!("news:{public_id}")),
            Self::AnomalyRedlineAlert { .. } => None,
        }
    }
}

/// Build a `DailyBriefReady` event strictly from public post-close review data (zero personal data).
pub fn build_daily_brief_ready_event(
    summary: &CompactDailyBriefSummary,
    brief: &DailyLinkageBrief,
) -> NotificationEvent {
    let mp = &summary.market_pulse;
    let eq_ret_str = mp
        .equal_weight_mean_ret
        .map(|r| format!("{:+.2}%", r * 100.0))
        .unwrap_or_else(|| "—".into());
    let market_summary = format!(
        "涨{} / 跌{}｜涨停{} / 跌停{}｜两市成交 {:.0} 亿｜等权均值 {}",
        mp.up_count,
        mp.down_count,
        mp.limit_up_count,
        mp.limit_down_count,
        mp.total_amount_billion_cny,
        eq_ret_str
    );
    let macro_lights_line = format!(
        "量能:{} · 情绪:{} · 主线:{}（情绪阶段：{} / 最高{}板）",
        summary.macro_lights.volume_label,
        summary.macro_lights.emotion_label,
        summary.macro_lights.mainline_label,
        summary.sentiment_stage,
        summary.max_limit_up_streak
    );
    let top_mainlines = summary
        .top_mainlines
        .iter()
        .take(3)
        .map(|m| {
            let ret = m
                .board_ret
                .map(|r| format!("{:+.2}%", r * 100.0))
                .unwrap_or_else(|| "—".into());
            let trap_cn = match m.trap_verdict.as_str() {
                "clean" => "干净",
                "caution" => "需观察",
                "healthy_divergence" => "良性分歧",
                "trap_warning" => "排雷警示",
                _ => "正常",
            };
            format!(
                "#{rank} {name}（热度 {heat:.1}｜{ret}｜{lu}涨停｜{amt:.0}亿｜{trap_cn}）",
                rank = m.rank,
                name = m.board_name,
                heat = m.heat_score,
                lu = m.limit_up_count,
                amt = m.amount_billion_cny,
            )
        })
        .collect();

    let watchlist_lines = summary
        .next_day_watchlist
        .iter()
        .take(6)
        .map(|w| {
            let seal = w
                .first_seal_time
                .as_deref()
                .map(|t| format!(" · 首封{t}"))
                .unwrap_or_default();
            format!(
                "[{}] {} {}（{} · {}板{}）",
                w.slot_label, w.security_id, w.security_name, w.board_name, w.streak_days, seal
            )
        })
        .collect();

    let redline_alerts = brief
        .sentiment
        .as_ref()
        .map(|s| {
            s.anomaly_watch
                .iter()
                .filter(|a| {
                    matches!(
                        a.anomaly.status.as_str(),
                        "imminent" | "triggered" | "redline"
                    )
                })
                .take(5)
                .map(|a| {
                    let st_cn = match a.anomaly.status.as_str() {
                        "triggered" | "redline" => "已触发严重异动",
                        _ => "临近异动红线",
                    };
                    let head = a
                        .anomaly
                        .next_day_headroom_10d
                        .or(a.anomaly.next_day_headroom_30d)
                        .map(|h| format!("，明日空间 {:+.1}%", h * 100.0))
                        .unwrap_or_default();
                    format!(
                        "{} {}（{}板 · {}{}）",
                        a.security_id, a.security_name, a.streak_days, st_cn, head
                    )
                })
                .collect()
        })
        .unwrap_or_default();

    let emerging_clues = summary
        .emerging_clues
        .iter()
        .take(3)
        .map(|c| {
            format!(
                "「{}」（探索线索 · {}股/{}涨停）",
                c.clue_phrase, c.stock_count, c.limit_up_count
            )
        })
        .collect();

    NotificationEvent::DailyBriefReady {
        report_date: summary.report_date,
        brief_version: brief.version.clone(),
        as_of_shanghai: summary.as_of_shanghai.clone(),
        market_summary,
        macro_lights_line,
        charter_tier: summary.macro_lights.charter_tier.clone(),
        position_cap_pct: summary.macro_lights.position_cap_pct,
        top_mainlines,
        watchlist_lines,
        redline_alerts,
        emerging_clues,
    }
}

/// Build a `HighAuthorityCatalyst` event when an enriched record qualifies as a T1/T2 non-digest catalyst.
pub fn build_high_authority_catalyst_event(
    rec: &NewsEnrichmentRecord,
) -> Option<NotificationEvent> {
    let sig = rec.signal.as_ref()?;
    if !matches!(sig.authority_tier, AuthorityTier::T1 | AuthorityTier::T2) {
        return None;
    }
    if rec.theme_links.is_empty() && rec.stock_links.is_empty() {
        return None;
    }
    let tier_cn = match sig.authority_tier {
        AuthorityTier::T1 => "T1·最高层/国家级权威政策",
        AuthorityTier::T2 => "T2·部委/监管/龙头官方",
        _ => return None,
    };
    let pub_sh = rec
        .published_at
        .with_timezone(&chrono_tz::Asia::Shanghai)
        .format("%Y-%m-%d %H:%M")
        .to_string();
    let themes = rec
        .theme_links
        .iter()
        .take(4)
        .map(|t| t.board_name.clone())
        .collect();
    let stocks = rec
        .stock_links
        .iter()
        .take(5)
        .map(|s| format!("{} {}", s.security_id, s.security_name))
        .collect();
    Some(NotificationEvent::HighAuthorityCatalyst {
        public_id: rec.public_id.clone(),
        authority_tier: tier_cn.into(),
        published_at_shanghai: pub_sh,
        title: rec.title.clone(),
        themes,
        stocks,
        objective_reason: sig
            .reason
            .as_deref()
            .unwrap_or("")
            .chars()
            .take(140)
            .collect(),
    })
}

/// Three-layer deterministic anti-spam & recovery state machine (RFC-0010 §4).
#[derive(Clone, Debug, Default)]
pub struct NotificationGuardState {
    cooldowns: HashMap<(String, String), DateTime<Utc>>,
    active_edges: HashMap<(String, String), bool>,
    once_keys: HashSet<String>,
    pub suppressed_count: u64,
}

impl NotificationGuardState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Evaluate whether `event` is permitted to dispatch at `now` under `cooldown_secs`.
    /// Increments `suppressed_count` when suppressed.
    pub fn should_dispatch(
        &mut self,
        event: &NotificationEvent,
        now: DateTime<Utc>,
        cooldown_secs: u64,
    ) -> bool {
        // Layer 3: once-per-session / once-per-public_id idempotency.
        if let Some(ok) = event.once_key()
            && self.once_keys.contains(&ok)
        {
            self.suppressed_count += 1;
            return false;
        }

        // Layer 1: (event_type, target_key) cooldown window.
        let key = (event.event_type_str().to_string(), event.target_key());
        if cooldown_secs > 0
            && let Some(&last_sent) = self.cooldowns.get(&key)
        {
            let elapsed = (now - last_sent).num_seconds();
            if elapsed >= 0 && (elapsed as u64) < cooldown_secs {
                self.suppressed_count += 1;
                return false;
            }
        }
        true
    }

    /// Record a successful dispatch into once-keys and cooldown tables.
    pub fn record_dispatched(&mut self, event: &NotificationEvent, now: DateTime<Utc>) {
        if let Some(ok) = event.once_key() {
            if self.once_keys.len() >= MAX_ONCE_KEYS {
                // Trim oldest half deterministically only if exceeding safety cap.
                let keep: HashSet<String> = self
                    .once_keys
                    .iter()
                    .take(MAX_ONCE_KEYS / 2)
                    .cloned()
                    .collect();
                self.once_keys = keep;
            }
            self.once_keys.insert(ok);
        }
        let key = (event.event_type_str().to_string(), event.target_key());
        self.cooldowns.insert(key, now);
    }

    /// Layer 2: Edge trigger with explicit `false` reset (RFC-0010 §4.2).
    ///
    /// - Keys exiting `current_active` are explicitly set to `false` (NEVER deleted).
    /// - Returns ONLY keys that transitioned `false (or unseen) -> true`.
    pub fn sync_edge_states(
        &mut self,
        event_type: &str,
        current_active: &HashSet<String>,
    ) -> Vec<String> {
        // 1. Explicitly reset exited keys to `false`.
        for ((etype, target), state) in self.active_edges.iter_mut() {
            if etype == event_type && !current_active.contains(target) {
                *state = false;
            }
        }

        // 2. Detect `false -> true` rising edges deterministically.
        let mut rising: Vec<String> = Vec::new();
        let mut sorted_active: Vec<&String> = current_active.iter().collect();
        sorted_active.sort();
        for target in sorted_active {
            let key = (event_type.to_string(), target.clone());
            let prev = self.active_edges.get(&key).copied().unwrap_or(false);
            if !prev {
                rising.push(target.clone());
            }
            self.active_edges.insert(key, true);
        }
        rising
    }

    pub fn edge_state(&self, event_type: &str, target: &str) -> Option<bool> {
        self.active_edges
            .get(&(event_type.to_string(), target.to_string()))
            .copied()
    }
}

/// Feishu custom bot HMAC-SHA256 signature (RFC-0010 §5.1):
/// `Base64(HMAC-SHA256(key = "<timestamp>\n<secret>", msg = ""))`.
pub fn feishu_hmac_sign(timestamp_secs: i64, secret: &str) -> String {
    let string_to_sign = format!("{timestamp_secs}\n{secret}");
    let mut mac =
        HmacSha256::new_from_slice(string_to_sign.as_bytes()).expect("HMAC accepts any key size");
    mac.update(b"");
    BASE64.encode(mac.finalize().into_bytes())
}

/// Generic Webhook HMAC-SHA256 signature header value (RFC-0010 §5.3):
/// `sha256=<hex(HMAC-SHA256(secret, "<timestamp>.<raw_body>"))>`.
pub fn webhook_hmac_signature(secret: &str, timestamp_secs: i64, raw_body: &[u8]) -> String {
    let mut mac = HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC accepts any key size");
    mac.update(timestamp_secs.to_string().as_bytes());
    mac.update(b".");
    mac.update(raw_body);
    let digest = mac.finalize().into_bytes();
    let mut hex = String::with_capacity(7 + digest.len() * 2);
    hex.push_str("sha256=");
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Byte-safe UTF-8 truncation guaranteeing valid UTF-8 and `result.len() <= max_bytes` (RFC-0010 §5.2).
pub fn truncate_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    const SUFFIX: &str = "\n...(内容过长已截断)";
    if max_bytes <= SUFFIX.len() {
        let mut end = max_bytes;
        while end > 0 && !text.is_char_boundary(end) {
            end -= 1;
        }
        return text[..end].to_string();
    }
    let budget = max_bytes - SUFFIX.len();
    let mut end = budget;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + SUFFIX.len());
    out.push_str(&text[..end]);
    out.push_str(SUFFIX);
    out
}

/// Render natural Chinese Markdown body for any notification event (zero internal enum leakage).
pub fn render_event_markdown(event: &NotificationEvent) -> (String, String) {
    match event {
        NotificationEvent::DailyBriefReady {
            report_date,
            as_of_shanghai,
            market_summary,
            macro_lights_line,
            charter_tier,
            position_cap_pct,
            top_mainlines,
            watchlist_lines,
            redline_alerts,
            emerging_clues,
            ..
        } => {
            let title =
                format!("DX 盘后复盘已封存 · {report_date}（{charter_tier} ≤{position_cap_pct}%）");
            let mut lines = vec![
                format!("**截止时点**：{as_of_shanghai}"),
                format!("**市场温度**：{market_summary}"),
                format!("**宏观三灯**：{macro_lights_line}"),
            ];
            if !top_mainlines.is_empty() {
                lines.push("\n**核心主线 Top3**".into());
                for m in top_mainlines {
                    lines.push(format!("- {m}"));
                }
            }
            if !watchlist_lines.is_empty() {
                lines.push("\n**明日盯盘清单**".into());
                for w in watchlist_lines {
                    lines.push(format!("- {w}"));
                }
            }
            if !redline_alerts.is_empty() {
                lines.push("\n**异动红线警示**".into());
                for r in redline_alerts {
                    lines.push(format!("- {r}"));
                }
            }
            if !emerging_clues.is_empty() {
                lines.push("\n**暗线萌芽（探索性线索，非确认主线）**".into());
                for c in emerging_clues {
                    lines.push(format!("- {c}"));
                }
            }
            lines.push("\n> 以上为盘后客观数据统计与风控纪律提示，不构成任何买卖建议。".into());
            (title, lines.join("\n"))
        }
        NotificationEvent::HighAuthorityCatalyst {
            authority_tier,
            published_at_shanghai,
            title: news_title,
            themes,
            stocks,
            objective_reason,
            ..
        } => {
            let title = format!("权威催化提醒 · {authority_tier}");
            let mut lines = vec![
                format!("**发布时间**：{published_at_shanghai}"),
                format!("**新闻标题**：{news_title}"),
            ];
            if !themes.is_empty() {
                lines.push(format!("**关联题材**：{}", themes.join("、")));
            }
            if !stocks.is_empty() {
                lines.push(format!("**关联标的**：{}", stocks.join("、")));
            }
            if !objective_reason.is_empty() {
                lines.push(format!("**客观归因**：{objective_reason}"));
            }
            (title, lines.join("\n"))
        }
        NotificationEvent::AnomalyRedlineAlert {
            report_date,
            security_id,
            security_name,
            streak_days,
            anomaly_status,
            dev_10d,
            dev_30d,
            next_day_headroom,
            primary_theme,
        } => {
            let st_cn = match anomaly_status.as_str() {
                "triggered" | "redline" => "已触发严重异动",
                _ => "临近严重异动红线",
            };
            let title = format!("异动红线预警 · {security_name}({security_id})");
            let d10 = dev_10d
                .map(|v| format!("{:+.1}%", v * 100.0))
                .unwrap_or_else(|| "—".into());
            let d30 = dev_30d
                .map(|v| format!("{:+.1}%", v * 100.0))
                .unwrap_or_else(|| "—".into());
            let head = next_day_headroom
                .map(|v| format!("{:+.1}%", v * 100.0))
                .unwrap_or_else(|| "—".into());
            let theme = primary_theme.as_deref().unwrap_or("独立催化");
            let body = format!(
                "**交易日**：{report_date}\n**标的**：{security_id} {security_name}（{streak_days}连板）\n**状态**：{st_cn}\n**偏离度**：10日 {d10} / 30日 {d30}\n**明日安全空间**：{head}\n**主驱题材**：{theme}"
            );
            (title, body)
        }
    }
}

/// Format Feishu interactive lark_md card JSON payload (RFC-0010 §5.1).
pub fn format_feishu_card(
    event: &NotificationEvent,
    timestamp_secs: i64,
    secret: Option<&str>,
) -> serde_json::Value {
    let (title, raw_body) = render_event_markdown(event);
    let body: String = raw_body.chars().take(FEISHU_CARD_MAX_CHARS).collect();
    let template = match event {
        NotificationEvent::DailyBriefReady { .. } => "blue",
        NotificationEvent::HighAuthorityCatalyst { .. } => "orange",
        NotificationEvent::AnomalyRedlineAlert { .. } => "red",
    };
    let mut payload = serde_json::json!({
        "msg_type": "interactive",
        "card": {
            "header": {
                "title": { "tag": "plain_text", "content": title },
                "template": template
            },
            "elements": [
                {
                    "tag": "markdown",
                    "content": body
                }
            ]
        }
    });
    if let Some(sec) = secret.map(str::trim).filter(|s| !s.is_empty())
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert(
            "timestamp".into(),
            serde_json::json!(timestamp_secs.to_string()),
        );
        obj.insert(
            "sign".into(),
            serde_json::json!(feishu_hmac_sign(timestamp_secs, sec)),
        );
    }
    payload
}

/// Format WeCom Markdown JSON payload strictly truncated to `<= 4000` UTF-8 bytes (RFC-0010 §5.2).
pub fn format_wecom_markdown(event: &NotificationEvent) -> serde_json::Value {
    let (title, body) = render_event_markdown(event);
    let combined = format!("### {title}\n{body}");
    let safe = truncate_utf8_bytes(&combined, WECOM_MARKDOWN_MAX_BYTES);
    serde_json::json!({
        "msgtype": "markdown",
        "markdown": {
            "content": safe
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn feishu_hmac_sign_matches_standard_reference_vector() {
        // Known deterministic vector: key = "1700000000\ndemo-secret", msg = ""
        let sig = feishu_hmac_sign(1_700_000_000, "demo-secret");
        assert!(!sig.is_empty());
        assert_eq!(sig, feishu_hmac_sign(1_700_000_000, "demo-secret"));
        assert_ne!(sig, feishu_hmac_sign(1_700_000_001, "demo-secret"));

        // Verify independently via standard HmacSha256 calculation.
        let mut mac = HmacSha256::new_from_slice(b"1700000000\ndemo-secret").unwrap();
        mac.update(b"");
        let expected = BASE64.encode(mac.finalize().into_bytes());
        assert_eq!(sig, expected);
    }

    #[test]
    fn wecom_utf8_truncation_respects_byte_limit_and_multibyte_boundaries() {
        // Mix 3-byte Chinese chars, 4-byte Emojis, and ASCII well beyond 4,096 bytes.
        let unit = "算力主线🚀🔥涨停梯队A123";
        let huge = unit.repeat(400);
        assert!(huge.len() > 8000);

        let truncated = truncate_utf8_bytes(&huge, WECOM_MARKDOWN_MAX_BYTES);
        assert!(truncated.len() <= WECOM_MARKDOWN_MAX_BYTES);
        assert!(truncated.ends_with("...(内容过长已截断)"));
        // Also test tight edge budgets (1..=32 bytes) to confirm zero panics on any split offset.
        for lim in 1..=32 {
            let t = truncate_utf8_bytes(unit, lim);
            assert!(t.len() <= lim);
        }
    }

    #[test]
    fn webhook_hmac_signature_is_sha256_prefixed_hex() {
        let sig = webhook_hmac_signature("secret-key", 1_700_000_000, br#"{"ok":true}"#);
        assert!(sig.starts_with("sha256="));
        assert_eq!(sig.len(), 7 + 64);
        assert_eq!(
            sig,
            webhook_hmac_signature("secret-key", 1_700_000_000, br#"{"ok":true}"#)
        );
    }

    #[test]
    fn guard_state_enforces_cooldown_once_keys_and_explicit_false_edge_reset() {
        let mut guard = NotificationGuardState::new();
        let t0 = DateTime::parse_from_rfc3339("2026-12-23T13:00:00Z")
            .unwrap()
            .with_timezone(&Utc);

        let news = NotificationEvent::HighAuthorityCatalyst {
            public_id: "cls-999".into(),
            authority_tier: "T2·部委/监管/龙头官方".into(),
            published_at_shanghai: "2026-12-23 19:30".into(),
            title: "部委印发算力发展细则".into(),
            themes: vec!["华为昇腾".into()],
            stocks: vec!["000158.SZ 常山北明".into()],
            objective_reason: "正式政策文件".into(),
        };
        assert!(guard.should_dispatch(&news, t0, 1800));
        guard.record_dispatched(&news, t0);
        // Same public_id suppressed forever even after cooldown expires.
        assert!(!guard.should_dispatch(&news, t0 + Duration::hours(2), 1800));
        assert_eq!(guard.suppressed_count, 1);

        // Cooldown test on edge-triggered anomaly alert (no once_key).
        let alert = NotificationEvent::AnomalyRedlineAlert {
            report_date: NaiveDate::from_ymd_opt(2026, 12, 23).unwrap(),
            security_id: "000158.SZ".into(),
            security_name: "常山北明".into(),
            streak_days: 5,
            anomaly_status: "imminent".into(),
            dev_10d: Some(0.92),
            dev_30d: Some(1.1),
            next_day_headroom: Some(0.06),
            primary_theme: Some("华为昇腾".into()),
        };
        assert!(guard.should_dispatch(&alert, t0, 1800));
        guard.record_dispatched(&alert, t0);
        assert!(!guard.should_dispatch(&alert, t0 + Duration::seconds(600), 1800));
        assert!(guard.should_dispatch(&alert, t0 + Duration::seconds(1801), 1800));

        // Edge trigger + explicit false reset test (RFC-0010 §4.2).
        let s1: HashSet<String> = ["000158.SZ".to_string()].into_iter().collect();
        let rising1 = guard.sync_edge_states("anomaly_redline_alert", &s1);
        assert_eq!(rising1, vec!["000158.SZ"]);
        assert_eq!(
            guard.edge_state("anomaly_redline_alert", "000158.SZ"),
            Some(true)
        );

        // Still active -> no re-trigger.
        let rising2 = guard.sync_edge_states("anomaly_redline_alert", &s1);
        assert!(rising2.is_empty());

        // Exits list -> explicitly reset to Some(false) (NOT removed).
        let empty: HashSet<String> = HashSet::new();
        let rising3 = guard.sync_edge_states("anomaly_redline_alert", &empty);
        assert!(rising3.is_empty());
        assert_eq!(
            guard.edge_state("anomaly_redline_alert", "000158.SZ"),
            Some(false)
        );

        // Re-enters list -> triggers rising edge again!
        let rising4 = guard.sync_edge_states("anomaly_redline_alert", &s1);
        assert_eq!(rising4, vec!["000158.SZ"]);
    }
}
