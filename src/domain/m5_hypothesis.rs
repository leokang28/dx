//! M5 Structured Research Hypotheses & Tri-State Evaluation Engine.
//! Enforces strict separation between thesis validity and price risk boundaries,
//! and never coerces missing fields to zero or false.
use super::{
    error::{DomainError, Result},
    m5_snapshot::DailySnapshot,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::str::FromStr;
use uuid::Uuid;

pub const HYPOTHESIS_RULE_VERSION: &str = "m5-hypothesis-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Market,
    Theme,
    Episode,
    Security,
}

impl TargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Market => "market",
            Self::Theme => "theme",
            Self::Episode => "episode",
            Self::Security => "security",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "market" => Ok(Self::Market),
            "theme" => Ok(Self::Theme),
            "episode" => Ok(Self::Episode),
            "security" => Ok(Self::Security),
            _ => Err(DomainError::invalid("target_kind", "unknown target_kind")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HypothesisStatus {
    Active,
    Supported,
    Weakened,
    Invalidated,
    Unresolved,
    Expired,
    Archived,
}

impl HypothesisStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Supported => "supported",
            Self::Weakened => "weakened",
            Self::Invalidated => "invalidated",
            Self::Unresolved => "unresolved",
            Self::Expired => "expired",
            Self::Archived => "archived",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "active" => Ok(Self::Active),
            "supported" => Ok(Self::Supported),
            "weakened" => Ok(Self::Weakened),
            "invalidated" => Ok(Self::Invalidated),
            "unresolved" => Ok(Self::Unresolved),
            "expired" => Ok(Self::Expired),
            "archived" => Ok(Self::Archived),
            _ => Err(DomainError::invalid("status", "unknown hypothesis status")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvalStatus {
    Supported,
    Weakened,
    Invalidated,
    Unresolved,
    Expired,
}

impl EvalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Supported => "supported",
            Self::Weakened => "weakened",
            Self::Invalidated => "invalidated",
            Self::Unresolved => "unresolved",
            Self::Expired => "expired",
        }
    }
    pub fn parse(value: &str) -> Result<Self> {
        match value {
            "supported" => Ok(Self::Supported),
            "weakened" => Ok(Self::Weakened),
            "invalidated" => Ok(Self::Invalidated),
            "unresolved" => Ok(Self::Unresolved),
            "expired" => Ok(Self::Expired),
            _ => Err(DomainError::invalid("status", "unknown eval status")),
        }
    }
    pub fn to_hypothesis_status(self) -> HypothesisStatus {
        match self {
            Self::Supported => HypothesisStatus::Supported,
            Self::Weakened => HypothesisStatus::Weakened,
            Self::Invalidated => HypothesisStatus::Invalidated,
            Self::Unresolved => HypothesisStatus::Unresolved,
            Self::Expired => HypothesisStatus::Expired,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricCmp {
    Gt,
    Gte,
    Lt,
    Lte,
    Eq,
    Neq,
    In,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ConditionNode {
    And {
        children: Vec<ConditionNode>,
    },
    Or {
        children: Vec<ConditionNode>,
    },
    Not {
        child: Box<ConditionNode>,
    },
    Metric {
        field: String,
        cmp: MetricCmp,
        value: serde_json::Value,
    },
}

impl ConditionNode {
    pub fn validate(&self, depth: usize) -> Result<()> {
        if depth > 8 {
            return Err(DomainError::invalid(
                "condition_tree",
                "condition tree exceeds maximum depth 8",
            ));
        }
        match self {
            Self::And { children } | Self::Or { children } => {
                if children.is_empty() || children.len() > 32 {
                    return Err(DomainError::invalid(
                        "condition_tree",
                        "and/or requires 1..=32 children",
                    ));
                }
                for child in children {
                    child.validate(depth + 1)?;
                }
            }
            Self::Not { child } => child.validate(depth + 1)?,
            Self::Metric { field, cmp, value } => {
                if field.trim().is_empty() || field.len() > 128 {
                    return Err(DomainError::invalid(
                        "condition_tree",
                        "metric field must be 1..=128 chars",
                    ));
                }
                if *cmp == MetricCmp::In && !value.is_array() {
                    return Err(DomainError::invalid(
                        "condition_tree",
                        "'in' comparator requires a JSON array value",
                    ));
                }
                if matches!(
                    cmp,
                    MetricCmp::Gt | MetricCmp::Gte | MetricCmp::Lt | MetricCmp::Lte
                ) && parse_decimal_value(value).is_none()
                {
                    return Err(DomainError::invalid(
                        "condition_tree",
                        "numeric comparator requires finite numeric or decimal-string threshold",
                    ));
                }
            }
        }
        Ok(())
    }
}

mod opt_decimal {
    use rust_decimal::Decimal;
    use serde::{Deserialize, Deserializer, Serializer};
    use std::str::FromStr;

    pub fn serialize<S>(val: &Option<Decimal>, s: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match val {
            Some(d) => s.serialize_some(&d.to_string()),
            None => s.serialize_none(),
        }
    }

    pub fn deserialize<'de, D>(d: D) -> Result<Option<Decimal>, D::Error>
    where
        D: Deserializer<'de>,
    {
        let opt = Option::<serde_json::Value>::deserialize(d)?;
        match opt {
            None | Some(serde_json::Value::Null) => Ok(None),
            Some(serde_json::Value::String(s)) => Decimal::from_str(s.trim())
                .map(Some)
                .map_err(serde::de::Error::custom),
            Some(serde_json::Value::Number(n)) => Decimal::from_str(&n.to_string())
                .map(Some)
                .map_err(serde::de::Error::custom),
            Some(_) => Err(serde::de::Error::custom(
                "expected decimal string or number",
            )),
        }
    }
}

/// Independent price risk boundary evaluated strictly with exact `Decimal` prices.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PriceRiskBoundary {
    pub security_id: String,
    #[serde(default, with = "opt_decimal")]
    pub min_close: Option<Decimal>,
    #[serde(default, with = "opt_decimal")]
    pub max_close: Option<Decimal>,
    /// Maximum tolerated single-day negative adjusted change (e.g. `-0.05` triggers when change <= -0.05).
    #[serde(default, with = "opt_decimal")]
    pub min_daily_change: Option<Decimal>,
    #[serde(default)]
    pub note: String,
}

impl PriceRiskBoundary {
    pub fn validate(&self) -> Result<()> {
        if self.security_id.trim().is_empty() || self.security_id.len() > 32 {
            return Err(DomainError::invalid(
                "price_risk_boundary.security_id",
                "valid security_id required",
            ));
        }
        if self.min_close.is_none() && self.max_close.is_none() && self.min_daily_change.is_none() {
            return Err(DomainError::invalid(
                "price_risk_boundary",
                "at least one bound (min_close, max_close, or min_daily_change) is required",
            ));
        }
        if let (Some(lo), Some(hi)) = (self.min_close, self.max_close)
            && lo > hi
        {
            return Err(DomainError::invalid(
                "price_risk_boundary",
                "min_close cannot exceed max_close",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CreateHypothesisRequest {
    pub title: String,
    pub target_kind: TargetKind,
    pub target_id: String,
    pub created_as_of: DateTime<Utc>,
    #[serde(default)]
    pub evidence_ids: Vec<String>,
    pub condition_tree: ConditionNode,
    pub invalidation_rule: ConditionNode,
    #[serde(default)]
    pub price_risk_boundary: Option<PriceRiskBoundary>,
    pub expires_at: DateTime<Utc>,
    #[serde(default)]
    pub notes: String,
}

impl CreateHypothesisRequest {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.created_as_of, "created_as_of")?;
        validate_timestamp(self.expires_at, "expires_at")?;
        if self.title.trim().is_empty() || self.title.trim().len() > 256 {
            return Err(DomainError::invalid("title", "title must be 1..=256 chars"));
        }
        if self.target_id.trim().is_empty() || self.target_id.trim().len() > 128 {
            return Err(DomainError::invalid(
                "target_id",
                "target_id must be 1..=128 chars",
            ));
        }
        if self.expires_at <= self.created_as_of {
            return Err(DomainError::invalid(
                "expires_at",
                "expires_at must be strictly after created_as_of",
            ));
        }
        self.condition_tree.validate(0)?;
        self.invalidation_rule.validate(0)?;
        if let Some(boundary) = &self.price_risk_boundary {
            boundary.validate()?;
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UpdateHypothesisRequest {
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub status: Option<HypothesisStatus>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hypothesis {
    pub id: Uuid,
    pub title: String,
    pub target_kind: TargetKind,
    pub target_id: String,
    pub created_as_of: DateTime<Utc>,
    pub evidence_ids: Vec<String>,
    pub condition_tree: ConditionNode,
    pub invalidation_rule: ConditionNode,
    pub price_risk_boundary: Option<PriceRiskBoundary>,
    pub expires_at: DateTime<Utc>,
    pub rule_version: String,
    pub status: HypothesisStatus,
    pub notes: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HypothesisEvaluation {
    pub id: Uuid,
    pub hypothesis_id: Uuid,
    pub snapshot_id: Uuid,
    pub evaluated_as_of: DateTime<Utc>,
    pub status: EvalStatus,
    pub previous_status: HypothesisStatus,
    pub metric_values: BTreeMap<String, serde_json::Value>,
    pub missing_fields: Vec<String>,
    pub price_risk_triggered: bool,
    pub explanation: String,
    pub evaluated_at: DateTime<Utc>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TriState {
    True,
    False,
    Unknown,
}

fn parse_decimal_value(val: &serde_json::Value) -> Option<Decimal> {
    match val {
        serde_json::Value::String(s) => Decimal::from_str(s.trim()).ok(),
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(Decimal::from(i))
            } else if let Some(u) = n.as_u64() {
                Some(Decimal::from(u))
            } else {
                Decimal::from_str(&n.to_string()).ok()
            }
        }
        _ => None,
    }
}

/// Extract observed metrics for the hypothesis target from a sealed `DailySnapshot`.
/// Never synthesizes `0` for absent observations.
pub fn extract_metrics(
    hypothesis: &Hypothesis,
    snapshot: &DailySnapshot,
) -> BTreeMap<String, serde_json::Value> {
    let mut metrics = BTreeMap::new();
    metrics.insert(
        "data_quality".into(),
        serde_json::json!(snapshot.data_quality.as_str()),
    );
    metrics.insert(
        "security_count".into(),
        serde_json::json!(snapshot.market_summary.security_count),
    );
    metrics.insert(
        "anomaly_security_count".into(),
        serde_json::json!(snapshot.market_summary.anomaly_security_count),
    );
    metrics.insert(
        "candidate_group_count".into(),
        serde_json::json!(snapshot.market_summary.candidate_group_count),
    );
    metrics.insert(
        "news_event_count".into(),
        serde_json::json!(snapshot.market_summary.news_event_count),
    );
    metrics.insert(
        "active_theme_count".into(),
        serde_json::json!(snapshot.market_summary.active_theme_count),
    );

    match hypothesis.target_kind {
        TargetKind::Market => {}
        TargetKind::Theme | TargetKind::Episode => {
            let entry = snapshot
                .themes_summary
                .iter()
                .find(|t| match hypothesis.target_kind {
                    TargetKind::Theme => t.theme_id == hypothesis.target_id,
                    TargetKind::Episode => {
                        t.episode_id.as_deref() == Some(hypothesis.target_id.as_str())
                            || t.theme_id == hypothesis.target_id
                    }
                    _ => false,
                });
            if let Some(theme) = entry {
                metrics.insert("theme_present".into(), serde_json::json!(true));
                metrics.insert("member_count".into(), serde_json::json!(theme.member_count));
                metrics.insert(
                    "core_count".into(),
                    serde_json::json!(theme.core_members.len()),
                );
                metrics.insert(
                    "responsive_count".into(),
                    serde_json::json!(theme.responsive_members.len()),
                );
                if let Some(state) = &theme.state {
                    metrics.insert("state".into(), serde_json::json!(state));
                }
                if let Some(st) = &theme.state_status {
                    metrics.insert("state_status".into(), serde_json::json!(st));
                }
                if let Some(tr) = &theme.transition {
                    metrics.insert("transition".into(), serde_json::json!(tr));
                }
                if let Some(v) = &theme.breadth {
                    metrics.insert("breadth".into(), serde_json::json!(v));
                }
                if let Some(v) = &theme.activity {
                    metrics.insert("activity".into(), serde_json::json!(v));
                }
                if let Some(v) = &theme.abnormal_return {
                    metrics.insert("abnormal_return".into(), serde_json::json!(v));
                }
                if let Some(v) = &theme.concentration {
                    metrics.insert("concentration".into(), serde_json::json!(v));
                }
            }
        }
        TargetKind::Security => {
            if let Some(attr) = snapshot.explanations_cache.get(&hypothesis.target_id) {
                metrics.insert("theme_count".into(), serde_json::json!(attr.themes.len()));
                if let Some(price) = &attr.price {
                    metrics.insert(
                        "activity_status".into(),
                        serde_json::json!(price.activity_status),
                    );
                    metrics.insert(
                        "residual_status".into(),
                        serde_json::json!(price.residual_status),
                    );
                    if let Some(c) = &price.raw_close {
                        metrics.insert("raw_close".into(), serde_json::json!(c));
                    }
                    if let Some(chg) = &price.adjusted_change {
                        metrics.insert("adjusted_change".into(), serde_json::json!(chg));
                    }
                    if let Some(amt) = &price.amount_cny {
                        metrics.insert("amount_cny".into(), serde_json::json!(amt));
                    }
                }
            }
        }
    }
    metrics
}

pub fn eval_node(
    node: &ConditionNode,
    metrics: &BTreeMap<String, serde_json::Value>,
    missing: &mut BTreeSet<String>,
) -> TriState {
    match node {
        ConditionNode::And { children } => {
            let mut has_unknown = false;
            for child in children {
                match eval_node(child, metrics, missing) {
                    TriState::False => return TriState::False,
                    TriState::Unknown => has_unknown = true,
                    TriState::True => {}
                }
            }
            if has_unknown {
                TriState::Unknown
            } else {
                TriState::True
            }
        }
        ConditionNode::Or { children } => {
            let mut has_unknown = false;
            for child in children {
                match eval_node(child, metrics, missing) {
                    TriState::True => return TriState::True,
                    TriState::Unknown => has_unknown = true,
                    TriState::False => {}
                }
            }
            if has_unknown {
                TriState::Unknown
            } else {
                TriState::False
            }
        }
        ConditionNode::Not { child } => match eval_node(child, metrics, missing) {
            TriState::True => TriState::False,
            TriState::False => TriState::True,
            TriState::Unknown => TriState::Unknown,
        },
        ConditionNode::Metric { field, cmp, value } => {
            let Some(observed) = metrics.get(field) else {
                missing.insert(field.clone());
                return TriState::Unknown;
            };
            if observed.is_null() {
                missing.insert(field.clone());
                return TriState::Unknown;
            }
            let matched = match cmp {
                MetricCmp::Gt | MetricCmp::Gte | MetricCmp::Lt | MetricCmp::Lte => {
                    let (Some(lhs), Some(rhs)) =
                        (parse_decimal_value(observed), parse_decimal_value(value))
                    else {
                        missing.insert(field.clone());
                        return TriState::Unknown;
                    };
                    match cmp {
                        MetricCmp::Gt => lhs > rhs,
                        MetricCmp::Gte => lhs >= rhs,
                        MetricCmp::Lt => lhs < rhs,
                        MetricCmp::Lte => lhs <= rhs,
                        _ => unreachable!(),
                    }
                }
                MetricCmp::Eq | MetricCmp::Neq => {
                    let eq = if let (Some(lhs), Some(rhs)) =
                        (parse_decimal_value(observed), parse_decimal_value(value))
                    {
                        lhs == rhs
                    } else {
                        observed == value
                    };
                    if *cmp == MetricCmp::Eq { eq } else { !eq }
                }
                MetricCmp::In => {
                    let Some(arr) = value.as_array() else {
                        return TriState::Unknown;
                    };
                    arr.iter().any(|item| {
                        if let (Some(lhs), Some(rhs)) =
                            (parse_decimal_value(observed), parse_decimal_value(item))
                        {
                            lhs == rhs
                        } else {
                            observed == item
                        }
                    })
                }
            };
            if matched {
                TriState::True
            } else {
                TriState::False
            }
        }
    }
}

/// Evaluate a hypothesis against a sealed post-close `DailySnapshot`.
pub fn evaluate_hypothesis(
    hypothesis: &Hypothesis,
    snapshot: &DailySnapshot,
    evaluated_at: DateTime<Utc>,
) -> HypothesisEvaluation {
    let metrics = extract_metrics(hypothesis, snapshot);
    let mut missing = BTreeSet::new();

    // Independent price risk boundary check (exact Decimal arithmetic).
    let mut price_risk_triggered = false;
    let mut price_risk_reason = None::<String>;
    if let Some(boundary) = &hypothesis.price_risk_boundary {
        if let Some(price) = snapshot.security_price(&boundary.security_id) {
            if let Some(close_str) = &price.raw_close
                && let Ok(close) = Decimal::from_str(close_str)
            {
                if let Some(lo) = boundary.min_close
                    && close < lo
                {
                    price_risk_triggered = true;
                    price_risk_reason = Some(format!(
                        "{} close {} breached min_close {}",
                        boundary.security_id, close, lo
                    ));
                }
                if let Some(hi) = boundary.max_close
                    && close > hi
                {
                    price_risk_triggered = true;
                    price_risk_reason = Some(format!(
                        "{} close {} breached max_close {}",
                        boundary.security_id, close, hi
                    ));
                }
            } else {
                missing.insert(format!("price_risk:{}:raw_close", boundary.security_id));
            }
            if let Some(min_chg) = boundary.min_daily_change {
                if let Some(chg_str) = &price.adjusted_change
                    && let Ok(chg) = Decimal::from_str(chg_str)
                {
                    if chg <= min_chg {
                        price_risk_triggered = true;
                        price_risk_reason = Some(format!(
                            "{} daily_change {} breached min_daily_change {}",
                            boundary.security_id, chg, min_chg
                        ));
                    }
                } else {
                    missing.insert(format!(
                        "price_risk:{}:adjusted_change",
                        boundary.security_id
                    ));
                }
            }
        } else {
            missing.insert(format!("price_risk:{}:price", boundary.security_id));
        }
    }

    let (status, mut explanation) = if snapshot.as_of > hypothesis.expires_at {
        (
            EvalStatus::Expired,
            format!(
                "hypothesis expired at {} (snapshot as_of {})",
                hypothesis.expires_at, snapshot.as_of
            ),
        )
    } else {
        let inv = eval_node(&hypothesis.invalidation_rule, &metrics, &mut missing);
        if inv == TriState::True {
            (
                EvalStatus::Invalidated,
                "invalidation_rule evaluated to true".to_string(),
            )
        } else {
            let cond = eval_node(&hypothesis.condition_tree, &metrics, &mut missing);
            match cond {
                TriState::True => (
                    EvalStatus::Supported,
                    "condition_tree satisfied and invalidation_rule not triggered".to_string(),
                ),
                TriState::False => (
                    EvalStatus::Weakened,
                    "condition_tree evaluated to false while invalidation_rule not triggered"
                        .to_string(),
                ),
                TriState::Unknown => (
                    EvalStatus::Unresolved,
                    format!(
                        "missing required fields ({}): preserved as unresolved instead of zero-filling",
                        missing.iter().cloned().collect::<Vec<_>>().join(", ")
                    ),
                ),
            }
        }
    };

    if let Some(reason) = price_risk_reason {
        explanation.push_str(&format!("; price_risk_boundary triggered: {reason}"));
    }

    HypothesisEvaluation {
        id: Uuid::new_v4(),
        hypothesis_id: hypothesis.id,
        snapshot_id: snapshot.id,
        evaluated_as_of: snapshot.as_of,
        status,
        previous_status: hypothesis.status,
        metric_values: metrics,
        missing_fields: missing.into_iter().collect(),
        price_risk_triggered,
        explanation,
        evaluated_at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        m5_snapshot::{
            DataQuality, MarketSummary, SecurityAttributionEntry, SecurityPriceSnapshot,
            SnapshotStatus, ThemeSummaryEntry, UNVALIDATED_DISCLOSURE,
        },
        time::Mode,
    };

    fn fixture_snapshot(
        trade_date: &str,
        breadth: Option<&str>,
        state: Option<&str>,
        close: Option<&str>,
    ) -> DailySnapshot {
        let date: chrono::NaiveDate = trade_date.parse().unwrap();
        let as_of: DateTime<Utc> = format!("{trade_date}T08:00:00Z").parse().unwrap();
        let mut explanations = BTreeMap::new();
        explanations.insert(
            "000001.SZ".into(),
            SecurityAttributionEntry {
                security_id: "000001.SZ".into(),
                price: Some(SecurityPriceSnapshot {
                    security_id: "000001.SZ".into(),
                    raw_close: close.map(str::to_owned),
                    adjusted_change: Some("-0.06".into()),
                    amount_cny: Some("1000000".into()),
                    activity_status: "anomaly".into(),
                    residual_status: "anomaly".into(),
                }),
                themes: vec![],
            },
        );
        let mut snap = DailySnapshot {
            id: Uuid::from_u128(10),
            trade_date: date,
            as_of,
            mode: Mode::Exploratory,
            snapshot_version: 1,
            status: SnapshotStatus::Published,
            data_quality: DataQuality::Complete,
            pipeline_job_id: None,
            input_manifest_id: None,
            report_id: None,
            evidence_run_id: None,
            episode_run_id: None,
            state_run_ids: vec![],
            outcome_run_ids: vec![],
            market_summary: MarketSummary {
                trade_date: date,
                as_of,
                mode: Mode::Exploratory,
                security_count: 1,
                anomaly_security_count: 1,
                candidate_group_count: 1,
                news_event_count: 1,
                active_theme_count: 1,
                state_distribution: BTreeMap::new(),
                unvalidated_disclosure: UNVALIDATED_DISCLOSURE.into(),
            },
            themes_summary: vec![ThemeSummaryEntry {
                theme_id: "theme-ai".into(),
                episode_id: Some("ep-ai".into()),
                label: "AI算力".into(),
                origin_kind: "news_event".into(),
                transition: Some("continued".into()),
                state: state.map(str::to_owned),
                state_status: Some("supported".into()),
                member_count: 5,
                discovered_members: vec!["000001.SZ".into()],
                core_members: vec!["000001.SZ".into()],
                responsive_members: vec![],
                breadth: breadth.map(str::to_owned),
                activity: Some("1.8".into()),
                abnormal_return: Some("0.03".into()),
                concentration: Some("0.25".into()),
                evidence_run_id: None,
                state_run_id: None,
                member_run_id: None,
            }],
            explanations_cache: explanations,
            roles_cache: BTreeMap::new(),
            quality_notes: vec![],
            content_hash: String::new(),
            sealed: true,
            published_at: as_of,
        };
        snap.content_hash = snap.compute_hash().unwrap();
        snap
    }

    fn fixture_hypothesis() -> Hypothesis {
        let created: DateTime<Utc> = "2026-10-08T08:00:00Z".parse().unwrap();
        let expires: DateTime<Utc> = "2026-10-20T08:00:00Z".parse().unwrap();
        Hypothesis {
            id: Uuid::from_u128(1),
            title: "AI theme diffusion holds".into(),
            target_kind: TargetKind::Theme,
            target_id: "theme-ai".into(),
            created_as_of: created,
            evidence_ids: vec![],
            condition_tree: ConditionNode::And {
                children: vec![
                    ConditionNode::Metric {
                        field: "breadth".into(),
                        cmp: MetricCmp::Gte,
                        value: serde_json::json!("0.5"),
                    },
                    ConditionNode::Metric {
                        field: "state".into(),
                        cmp: MetricCmp::In,
                        value: serde_json::json!(["emerging", "expanding"]),
                    },
                ],
            },
            invalidation_rule: ConditionNode::Metric {
                field: "state".into(),
                cmp: MetricCmp::In,
                value: serde_json::json!(["declining", "inactive"]),
            },
            price_risk_boundary: Some(PriceRiskBoundary {
                security_id: "000001.SZ".into(),
                min_close: Some(Decimal::from_str("10.00").unwrap()),
                max_close: None,
                min_daily_change: Some(Decimal::from_str("-0.05").unwrap()),
                note: "hard drawdown guardrail".into(),
            }),
            expires_at: expires,
            rule_version: HYPOTHESIS_RULE_VERSION.into(),
            status: HypothesisStatus::Active,
            notes: String::new(),
            created_at: created,
            updated_at: created,
        }
    }

    #[test]
    fn tri_state_evaluation_distinguishes_supported_weakened_invalidated_unresolved_expired_and_risk()
     {
        let h = fixture_hypothesis();
        let now: DateTime<Utc> = "2026-10-09T09:00:00Z".parse().unwrap();

        // Supported thesis, independent price risk boundary triggered by close < 10.00.
        let s1 = fixture_snapshot("2026-10-09", Some("0.65"), Some("expanding"), Some("9.80"));
        let e1 = evaluate_hypothesis(&h, &s1, now);
        assert_eq!(e1.status, EvalStatus::Supported);
        assert!(e1.price_risk_triggered);

        // Missing breadth -> Unresolved (never coerced to 0 -> False!).
        let s2 = fixture_snapshot("2026-10-09", None, Some("expanding"), Some("11.00"));
        let e2 = evaluate_hypothesis(&h, &s2, now);
        assert_eq!(e2.status, EvalStatus::Unresolved);
        assert!(e2.missing_fields.contains(&"breadth".to_string()));

        // Low breadth -> Weakened.
        let s3 = fixture_snapshot(
            "2026-10-09",
            Some("0.20"),
            Some("consolidating"),
            Some("11.00"),
        );
        let e3 = evaluate_hypothesis(&h, &s3, now);
        assert_eq!(e3.status, EvalStatus::Weakened);

        // Declining state -> Invalidated.
        let s4 = fixture_snapshot("2026-10-09", Some("0.65"), Some("declining"), Some("11.00"));
        let e4 = evaluate_hypothesis(&h, &s4, now);
        assert_eq!(e4.status, EvalStatus::Invalidated);

        // Past expires_at -> Expired.
        let s5 = fixture_snapshot("2026-10-25", Some("0.65"), Some("expanding"), Some("11.00"));
        let e5 = evaluate_hypothesis(&h, &s5, now);
        assert_eq!(e5.status, EvalStatus::Expired);
    }
}
