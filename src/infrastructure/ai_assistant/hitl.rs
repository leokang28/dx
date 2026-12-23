//! Desensitized ledger summary validation and single-use asymmetric HITL confirmation store.
use super::{
    AiAssistantConfig, DEFAULT_HITL_TTL_SECS, FALLBACK_AI_MODEL, MAX_PENDING_HITL_NONCES,
    sha256_bytes_hex,
};
use crate::{application::error::Result, domain::error::DomainError};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DesensitizedGateSummary {
    pub label: String,
    pub passed: bool,
    pub value_text: String,
    pub threshold_text: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DesensitizedViolationItem {
    pub severity: String,
    pub category: String,
    pub count: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DesensitizedGroupStat {
    pub label: String,
    pub count: usize,
    pub win_rate: Option<f64>,
    pub avg_ret: Option<f64>,
}

/// Strictly desensitized aggregated discipline summary for AI coach review (RFC-0011 §4.3).
/// Contains ZERO stock codes/names, ZERO raw broker lines, ZERO account/contract IDs, and ZERO exact RMB PnL/cash balances.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DesensitizedLedgerSummary {
    pub stage: u8,
    pub stage_name: String,
    pub date_range: String,
    pub closed_trade_count: usize,
    pub all_gates_passed: bool,
    pub verdict: String,
    pub compliant_count: usize,
    pub violated_count: usize,
    pub severe_violation_trades: usize,
    pub severe_violation_rate: f64,
    #[serde(default)]
    pub compliant_win_rate: Option<f64>,
    #[serde(default)]
    pub compliant_profit_factor: Option<f64>,
    #[serde(default)]
    pub violated_win_rate: Option<f64>,
    #[serde(default)]
    pub violated_profit_factor: Option<f64>,
    #[serde(default)]
    pub gate_summaries: Vec<DesensitizedGateSummary>,
    #[serde(default)]
    pub top_violations: Vec<DesensitizedViolationItem>,
    #[serde(default)]
    pub time_window_stats: Vec<DesensitizedGroupStat>,
    #[serde(default)]
    pub entry_style_stats: Vec<DesensitizedGroupStat>,
}

impl DesensitizedLedgerSummary {
    /// Enforce strict size and field bounds so raw brokerage text cannot be smuggled through fields.
    pub fn validate(&self) -> Result<()> {
        if !(1..=3).contains(&self.stage) {
            return Err(DomainError::invalid("stage", "stage must be 1, 2, or 3").into());
        }
        if !self.severe_violation_rate.is_finite()
            || !(0.0..=1.0).contains(&self.severe_violation_rate)
        {
            return Err(DomainError::invalid(
                "severe_violation_rate",
                "severe_violation_rate must be within [0, 1]",
            )
            .into());
        }
        if self.stage_name.chars().count() > 64
            || self.date_range.chars().count() > 64
            || self.verdict.chars().count() > 200
        {
            return Err(DomainError::invalid(
                "summary",
                "desensitized ledger summary text field exceeds allowed length",
            )
            .into());
        }
        if self.gate_summaries.len() > 12
            || self.top_violations.len() > 16
            || self.time_window_stats.len() > 16
            || self.entry_style_stats.len() > 16
        {
            return Err(DomainError::invalid(
                "summary",
                "desensitized ledger summary array exceeds maximum bounded length",
            )
            .into());
        }
        for g in &self.gate_summaries {
            if g.label.chars().count() > 64
                || g.value_text.chars().count() > 64
                || g.threshold_text.chars().count() > 64
            {
                return Err(DomainError::invalid("gate_summaries", "field too long").into());
            }
        }
        for v in &self.top_violations {
            if v.severity.chars().count() > 24 || v.category.chars().count() > 80 {
                return Err(DomainError::invalid("top_violations", "field too long").into());
            }
        }
        for s in self
            .time_window_stats
            .iter()
            .chain(self.entry_style_stats.iter())
        {
            if s.label.chars().count() > 64 {
                return Err(DomainError::invalid("group_stats", "label too long").into());
            }
        }
        Ok(())
    }

    pub fn fingerprint(&self) -> String {
        let canonical = serde_json::to_vec(self).unwrap_or_default();
        sha256_bytes_hex(&canonical)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HitlConfirmToken {
    pub confirm_nonce: String,
    pub expires_in_secs: u64,
    pub expires_at: DateTime<Utc>,
    pub payload_fingerprint: String,
    pub payload_preview: DesensitizedLedgerSummary,
    pub external_model_configured: bool,
    pub target_model: String,
    pub privacy_notice: String,
}

#[derive(Clone, Debug)]
struct HitlPendingEntry {
    payload_fingerprint: String,
    created_at: Instant,
    expires_at: Instant,
}

/// Bounded, single-use, fail-closed in-memory HITL confirmation nonce store (RFC-0011 §4.3).
/// Never persisted to disk or PostgreSQL; zero "skip confirmation" bypass exists.
#[derive(Debug)]
pub struct HitlConfirmationStore {
    ttl: Duration,
    entries: Mutex<HashMap<String, HitlPendingEntry>>,
}

impl Default for HitlConfirmationStore {
    fn default() -> Self {
        Self::with_ttl(Duration::from_secs(DEFAULT_HITL_TTL_SECS))
    }
}

impl HitlConfirmationStore {
    pub fn with_ttl(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: Mutex::new(HashMap::new()),
        }
    }

    pub fn issue(
        &self,
        summary: DesensitizedLedgerSummary,
        ai_cfg: &AiAssistantConfig,
    ) -> Result<HitlConfirmToken> {
        summary.validate()?;
        let fp = summary.fingerprint();
        let nonce = format!("hitl_{}", Uuid::new_v4().simple());
        let now = Instant::now();
        let expires_at_inst = now + self.ttl;
        let expires_at_utc = Utc::now()
            + chrono::Duration::from_std(self.ttl)
                .unwrap_or_else(|_| chrono::Duration::seconds(60));

        {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            guard.retain(|_, v| now < v.expires_at);
            if guard.len() >= MAX_PENDING_HITL_NONCES
                && let Some(oldest_key) = guard
                    .iter()
                    .min_by_key(|(_, v)| v.created_at)
                    .map(|(k, _)| k.clone())
            {
                guard.remove(&oldest_key);
            }
            guard.insert(
                nonce.clone(),
                HitlPendingEntry {
                    payload_fingerprint: fp.clone(),
                    created_at: now,
                    expires_at: expires_at_inst,
                },
            );
        }

        let external = ai_cfg.is_external_configured();
        let target_model = if external {
            ai_cfg.model.clone()
        } else {
            FALLBACK_AI_MODEL.to_string()
        };
        let privacy_notice = if external {
            format!(
                "本次仅外发上述脱敏纪律统计指标（不含个股名称/代码、合同号、现金余额与原始交割单文本）至已配置模型 ({target_model})。确认口令 {} 秒内单次有效，超时自动按拒绝处理。",
                self.ttl.as_secs()
            )
        } else {
            format!(
                "当前未配置外部 AI 接口（DX_AI_BASE_URL 为空），确认后将使用本地确定性教练引擎生成脱敏总结（数据不出本机）。确认口令 {} 秒内单次有效。",
                self.ttl.as_secs()
            )
        };

        Ok(HitlConfirmToken {
            confirm_nonce: nonce,
            expires_in_secs: self.ttl.as_secs(),
            expires_at: expires_at_utc,
            payload_fingerprint: fp,
            payload_preview: summary,
            external_model_configured: external,
            target_model,
            privacy_notice,
        })
    }

    /// Atomically consume a pending nonce (single-use, fail-closed on missing/expired/mismatched/replayed).
    pub fn consume(&self, nonce: &str, expected_fingerprint: &str) -> Result<()> {
        let trimmed = nonce.trim();
        if trimmed.is_empty() {
            return Err(DomainError::invalid(
                "confirm_nonce",
                "HITL confirmation nonce is required before running ledger coach",
            )
            .into());
        }
        let now = Instant::now();
        let entry = {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            guard.retain(|_, v| now < v.expires_at);
            guard.remove(trimmed)
        };
        let Some(entry) = entry else {
            return Err(DomainError::invalid(
                "confirm_nonce",
                "HITL confirmation nonce is missing, expired, or already consumed (fail-closed)",
            )
            .into());
        };
        if now >= entry.expires_at {
            return Err(DomainError::invalid(
                "confirm_nonce",
                "HITL confirmation nonce has expired (fail-closed)",
            )
            .into());
        }
        if entry.payload_fingerprint != expected_fingerprint {
            return Err(DomainError::invalid(
                "confirm_nonce",
                "HITL payload fingerprint mismatch: re-confirm with current desensitized preview",
            )
            .into());
        }
        Ok(())
    }
}

// ==================== Deterministic Local Fact-Grounded Fallback Builders ====================
