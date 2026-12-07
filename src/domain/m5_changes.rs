//! M5 Post-Close Change Detection & Idempotent Alert Generation.
use super::{
    error::{DomainError, Result},
    m5_hypothesis::{EvalStatus, HypothesisEvaluation},
    m5_snapshot::{DailySnapshot, DataQuality, ThemeSummaryEntry},
    policy::content_hash,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeKind {
    ThemeStateChange,
    RoleChange,
    HypothesisStatusChange,
    PriceRiskBoundary,
    DataQualityChange,
    NewThemeDetected,
    ThemeExpired,
}

impl ChangeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ThemeStateChange => "theme_state_change",
            Self::RoleChange => "role_change",
            Self::HypothesisStatusChange => "hypothesis_status_change",
            Self::PriceRiskBoundary => "price_risk_boundary",
            Self::DataQualityChange => "data_quality_change",
            Self::NewThemeDetected => "new_theme_detected",
            Self::ThemeExpired => "theme_expired",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "theme_state_change" => Ok(Self::ThemeStateChange),
            "role_change" => Ok(Self::RoleChange),
            "hypothesis_status_change" => Ok(Self::HypothesisStatusChange),
            "price_risk_boundary" => Ok(Self::PriceRiskBoundary),
            "data_quality_change" => Ok(Self::DataQualityChange),
            "new_theme_detected" => Ok(Self::NewThemeDetected),
            "theme_expired" => Ok(Self::ThemeExpired),
            _ => Err(DomainError::invalid("change_kind", "unknown change_kind")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeEntityKind {
    Market,
    Theme,
    Episode,
    Security,
    Hypothesis,
}

impl ChangeEntityKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Market => "market",
            Self::Theme => "theme",
            Self::Episode => "episode",
            Self::Security => "security",
            Self::Hypothesis => "hypothesis",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "market" => Ok(Self::Market),
            "theme" => Ok(Self::Theme),
            "episode" => Ok(Self::Episode),
            "security" => Ok(Self::Security),
            "hypothesis" => Ok(Self::Hypothesis),
            _ => Err(DomainError::invalid("entity_kind", "unknown entity_kind")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Critical,
}

impl Severity {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Critical => "critical",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "info" => Ok(Self::Info),
            "warning" => Ok(Self::Warning),
            "critical" => Ok(Self::Critical),
            _ => Err(DomainError::invalid("severity", "unknown severity")),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PostCloseChange {
    pub id: Uuid,
    pub snapshot_id: Uuid,
    pub previous_snapshot_id: Option<Uuid>,
    pub trade_date: NaiveDate,
    pub change_kind: ChangeKind,
    pub entity_kind: ChangeEntityKind,
    pub entity_id: String,
    pub severity: Severity,
    pub dedup_key: String,
    pub title: String,
    pub detail: serde_json::Value,
    pub created_at: DateTime<Utc>,
}

struct ChangeCtx<'a> {
    curr: &'a DailySnapshot,
    prev_id: Option<Uuid>,
    now: DateTime<Utc>,
}

impl ChangeCtx<'_> {
    fn emit(
        &self,
        kind: ChangeKind,
        entity_kind: ChangeEntityKind,
        entity_id: String,
        severity: Severity,
        title: String,
        detail: serde_json::Value,
    ) -> Result<PostCloseChange> {
        let dedup_key = content_hash(&(
            self.curr.id,
            kind.as_str(),
            entity_kind.as_str(),
            &entity_id,
        ))?;
        Ok(PostCloseChange {
            id: Uuid::new_v4(),
            snapshot_id: self.curr.id,
            previous_snapshot_id: self.prev_id,
            trade_date: self.curr.trade_date,
            change_kind: kind,
            entity_kind,
            entity_id,
            severity,
            dedup_key,
            title,
            detail,
            created_at: self.now,
        })
    }
}

/// Deterministically compute all post-close change alerts between `prev` and `curr`,
/// plus hypothesis status transitions and price risk boundary alerts.
pub fn diff_snapshots(
    prev: Option<&DailySnapshot>,
    curr: &DailySnapshot,
    evaluations: &[HypothesisEvaluation],
    now: DateTime<Utc>,
) -> Result<Vec<PostCloseChange>> {
    let mut changes = Vec::new();
    let ctx = ChangeCtx {
        curr,
        prev_id: prev.map(|p| p.id),
        now,
    };

    if let Some(p) = prev {
        if p.data_quality != curr.data_quality {
            let severity = if curr.data_quality < p.data_quality {
                if curr.data_quality == DataQuality::Unavailable {
                    Severity::Critical
                } else {
                    Severity::Warning
                }
            } else {
                Severity::Info
            };
            changes.push(ctx.emit(
                ChangeKind::DataQualityChange,
                ChangeEntityKind::Market,
                curr.trade_date.to_string(),
                severity,
                format!(
                    "数据质量变化: {} -> {}",
                    p.data_quality.as_str(),
                    curr.data_quality.as_str()
                ),
                serde_json::json!({
                    "previous": p.data_quality.as_str(),
                    "current": curr.data_quality.as_str(),
                    "quality_notes": curr.quality_notes,
                }),
            )?);
        }

        let prev_map: BTreeMap<&str, &ThemeSummaryEntry> = p
            .themes_summary
            .iter()
            .map(|t| (t.episode_id.as_deref().unwrap_or(t.theme_id.as_str()), t))
            .collect();
        let curr_map: BTreeMap<&str, &ThemeSummaryEntry> = curr
            .themes_summary
            .iter()
            .map(|t| (t.episode_id.as_deref().unwrap_or(t.theme_id.as_str()), t))
            .collect();

        for (key, ct) in &curr_map {
            let entity_kind = if ct.episode_id.is_some() {
                ChangeEntityKind::Episode
            } else {
                ChangeEntityKind::Theme
            };
            match prev_map.get(key) {
                None => {
                    changes.push(ctx.emit(
                        ChangeKind::NewThemeDetected,
                        entity_kind,
                        (*key).to_string(),
                        Severity::Info,
                        format!("新发现题材: {}", ct.label),
                        serde_json::json!({
                            "theme_id": ct.theme_id,
                            "episode_id": ct.episode_id,
                            "label": ct.label,
                            "state": ct.state,
                            "member_count": ct.member_count,
                        }),
                    )?);
                }
                Some(pt) => {
                    if pt.state != ct.state {
                        let severity = match ct.state.as_deref() {
                            Some("declining" | "diverging" | "inactive") => Severity::Warning,
                            _ => Severity::Info,
                        };
                        changes.push(ctx.emit(
                            ChangeKind::ThemeStateChange,
                            entity_kind,
                            (*key).to_string(),
                            severity,
                            format!(
                                "题材状态切换 [{}]: {} -> {}",
                                ct.label,
                                pt.state.as_deref().unwrap_or("unknown"),
                                ct.state.as_deref().unwrap_or("unknown")
                            ),
                            serde_json::json!({
                                "theme_id": ct.theme_id,
                                "episode_id": ct.episode_id,
                                "previous_state": pt.state,
                                "current_state": ct.state,
                            }),
                        )?);
                    }
                    if pt.core_members != ct.core_members
                        || pt.responsive_members != ct.responsive_members
                    {
                        changes.push(ctx.emit(
                            ChangeKind::RoleChange,
                            entity_kind,
                            (*key).to_string(),
                            Severity::Info,
                            format!("题材核心/响应成员变更 [{}]", ct.label),
                            serde_json::json!({
                                "theme_id": ct.theme_id,
                                "previous_core": pt.core_members,
                                "current_core": ct.core_members,
                                "previous_responsive": pt.responsive_members,
                                "current_responsive": ct.responsive_members,
                            }),
                        )?);
                    }
                }
            }
        }
        for (key, pt) in &prev_map {
            if !curr_map.contains_key(key) {
                let entity_kind = if pt.episode_id.is_some() {
                    ChangeEntityKind::Episode
                } else {
                    ChangeEntityKind::Theme
                };
                changes.push(ctx.emit(
                    ChangeKind::ThemeExpired,
                    entity_kind,
                    (*key).to_string(),
                    Severity::Warning,
                    format!("题材退出当日活跃视图: {}", pt.label),
                    serde_json::json!({
                        "theme_id": pt.theme_id,
                        "episode_id": pt.episode_id,
                        "previous_state": pt.state,
                    }),
                )?);
            }
        }
    }

    for eval in evaluations {
        if eval.status.as_str() != eval.previous_status.as_str() {
            let severity = match eval.status {
                EvalStatus::Invalidated => Severity::Critical,
                EvalStatus::Weakened | EvalStatus::Expired => Severity::Warning,
                EvalStatus::Supported | EvalStatus::Unresolved => Severity::Info,
            };
            changes.push(ctx.emit(
                ChangeKind::HypothesisStatusChange,
                ChangeEntityKind::Hypothesis,
                eval.hypothesis_id.to_string(),
                severity,
                format!(
                    "研究假设状态变化: {} -> {}",
                    eval.previous_status.as_str(),
                    eval.status.as_str()
                ),
                serde_json::json!({
                    "hypothesis_id": eval.hypothesis_id,
                    "previous_status": eval.previous_status.as_str(),
                    "current_status": eval.status.as_str(),
                    "missing_fields": eval.missing_fields,
                    "explanation": eval.explanation,
                }),
            )?);
        }
        if eval.price_risk_triggered {
            changes.push(ctx.emit(
                ChangeKind::PriceRiskBoundary,
                ChangeEntityKind::Hypothesis,
                eval.hypothesis_id.to_string(),
                Severity::Critical,
                "独立价格风险边界触发".to_string(),
                serde_json::json!({
                    "hypothesis_id": eval.hypothesis_id,
                    "status": eval.status.as_str(),
                    "explanation": eval.explanation,
                }),
            )?);
        }
    }

    Ok(changes)
}
