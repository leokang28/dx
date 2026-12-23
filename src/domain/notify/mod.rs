//! Pure domain notification event contracts, three-layer anti-spam state machine,
//! Feishu HMAC-SHA256 signing, WeCom UTF-8 byte-safe truncation, and generic webhook signing
//! per RFC-0010.
mod format;
#[cfg(test)]
mod tests;

pub use format::{
    feishu_hmac_sign, format_feishu_card, format_wecom_markdown, render_event_markdown,
    truncate_utf8_bytes, webhook_hmac_signature,
};

use crate::domain::{
    daily_brief::{CompactDailyBriefSummary, DailyLinkageBrief},
    news_enrichment::NewsEnrichmentRecord,
    news_scoring::AuthorityTier,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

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
