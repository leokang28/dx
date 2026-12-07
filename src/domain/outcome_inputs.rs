//! Frozen facts retain reception, mode availability and correction knowledge separately.
use super::{
    episode_contract::digest,
    error::Result,
    market_series::MarketReference,
    outcome_plan::{OutcomeBenchmark, OutcomePlan, capacity, conflict, session_close},
    outcome_rules::OutcomeRules,
    policy::content_hash,
    state_inputs::bounded_encoding,
    state_numeric as n,
    time::{Availability, Mode, VersionTimes, availability, validate_timestamp},
};
use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeEvidence {
    pub source_hash: String,
    pub times: VersionTimes,
    /// Later corrections cannot borrow the original observation's availability.
    pub correction_known_at: Option<DateTime<Utc>>,
}
impl OutcomeEvidence {
    pub fn available(&self, mode: Mode) -> Result<Availability> {
        if !digest(&self.source_hash) {
            return Err(conflict("outcome_evidence_hash"));
        }
        let mut value = availability(mode, &self.times, 0)?;
        if let Some(known) = self.correction_known_at {
            validate_timestamp(known, "correction_known_at")?;
            value.at = value.at.map(|at| at.max(known));
            value.reasons.push("correction_knowledge_boundary".into());
        }
        Ok(value)
    }
    pub fn visible_at(&self, mode: Mode, as_of: DateTime<Utc>) -> Result<Option<DateTime<Utc>>> {
        Ok(self.available(mode)?.at.filter(|at| *at <= as_of))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeQuote {
    pub raw_close: String,
    pub adj_factor: Option<String>,
    pub amount_cny: String,
    pub reference: MarketReference,
    pub evidence: OutcomeEvidence,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeDerived {
    pub feature_hash: String,
    pub residual: Option<String>,
    pub z: Option<String>,
    pub amount_baseline_cny: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeActionEvent {
    pub sequence: usize,
    pub share_multiplier: String,
    pub cash_per_pre_action_share: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeActionCoverage {
    /// Complete exchange-close interval (previous close, current close].
    pub from_date: NaiveDate,
    pub through_date: NaiveDate,
    pub complete: bool,
    /// Empty and complete is evidenced absence, unlike missing coverage.
    pub events: Vec<OutcomeActionEvent>,
    pub evidence: OutcomeEvidence,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum OutcomeSpecialValuation {
    SuspendedMarked {
        raw_mark: String,
        marked_from_date: NaiveDate,
        historical_status_hash: String,
        valuation_source_hash: String,
        policy_version: String,
        evidence: OutcomeEvidence,
    },
    CashSettled {
        cash_per_current_share: String,
        historical_status_hash: String,
        settlement_source_hash: String,
        evidence: OutcomeEvidence,
    },
}
impl OutcomeSpecialValuation {
    pub fn evidence(&self) -> &OutcomeEvidence {
        match self {
            Self::SuspendedMarked { evidence, .. } | Self::CashSettled { evidence, .. } => evidence,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeSecurityInput {
    pub security_id: String,
    pub quote: Option<OutcomeQuote>,
    pub derived: Option<OutcomeDerived>,
    pub actions: Option<OutcomeActionCoverage>,
    pub special: Option<OutcomeSpecialValuation>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeReportSource {
    pub report_id: Uuid,
    pub report_hash: String,
    pub input_manifest_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub analysis_policy_hash: String,
    pub calendar_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeBenchmarkPoint {
    pub instrument_id: String,
    pub contract_hash: String,
    pub total_return_level: String,
    pub evidence: OutcomeEvidence,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeDailyInput {
    pub session_date: NaiveDate,
    pub report: Option<OutcomeReportSource>,
    pub observations: Vec<OutcomeSecurityInput>,
    pub benchmark: Option<OutcomeBenchmarkPoint>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomeInputs {
    pub plan: OutcomePlan,
    pub evaluation_as_of: DateTime<Utc>,
    /// Sparse facts; absent exchange sessions remain explicit missing rows in calculations.
    pub days: Vec<OutcomeDailyInput>,
}

fn positive(value: &str) -> Result<()> {
    if n::number(value)? <= Decimal::ZERO {
        return Err(conflict("outcome_positive_price_or_factor"));
    }
    Ok(())
}
fn nonnegative(value: &str) -> Result<()> {
    if n::number(value)? < Decimal::ZERO {
        return Err(conflict("outcome_nonnegative_value"));
    }
    Ok(())
}
fn evidence(e: &OutcomeEvidence, mode: Mode, date: NaiveDate) -> Result<()> {
    let close = session_close(date)?;
    if e.available(mode)?.at.is_some_and(|at| at < close) {
        return Err(conflict("outcome_evidence_before_close"));
    }
    Ok(())
}

impl OutcomeInputs {
    pub fn path_dates(&self, rules: &OutcomeRules) -> Result<Vec<NaiveDate>> {
        let Some(anchor) = self.plan.anchor.session_date else {
            return Ok(vec![]);
        };
        Ok(self
            .plan
            .calendar
            .trading_days()?
            .into_iter()
            .filter(|date| *date >= anchor)
            .take(rules.maximum_path_days)
            .collect())
    }
    pub fn validate(&self, rules: &OutcomeRules) -> Result<()> {
        self.plan.validate(rules)?;
        validate_timestamp(self.evaluation_as_of, "outcome_evaluation_as_of")?;
        if self.evaluation_as_of < self.plan.candidate.trigger_at {
            return Err(conflict("outcome_evaluation_as_of"));
        }
        let count = self.days.iter().try_fold(0usize, |n, day| {
            n.checked_add(day.observations.len())
                .ok_or_else(|| capacity("outcome_observations"))
        })?;
        if self.days.len() > rules.maximum_source_days || count > rules.maximum_observations {
            return Err(capacity("outcome_observations"));
        }
        bounded_encoding(self, rules.maximum_input_bytes)?;
        if self
            .days
            .windows(2)
            .any(|pair| pair[0].session_date >= pair[1].session_date)
        {
            return Err(conflict("outcome_day_order"));
        }
        let path = self.path_dates(rules)?;
        let trading_days = self.plan.calendar.trading_days()?;
        let mode = self.plan.candidate.mode;
        for day in &self.days {
            if day.session_date != self.plan.candidate.session_date
                && !path.contains(&day.session_date)
            {
                return Err(conflict("outcome_day_scope"));
            }
            if let Some(report) = &day.report {
                validate_timestamp(report.as_of, "outcome_report_as_of")?;
                if report.report_id.is_nil()
                    || report.input_manifest_id.is_nil()
                    || !digest(&report.report_hash)
                    || !digest(&report.calendar_hash)
                    || report.analysis_policy_hash != self.plan.candidate.analysis_policy_hash
                    || report.as_of < session_close(day.session_date)?
                    || report.as_of > self.evaluation_as_of
                    || report
                        .as_of
                        .with_timezone(&chrono_tz::Asia::Shanghai)
                        .date_naive()
                        != day.session_date
                {
                    return Err(conflict("outcome_report_context"));
                }
                if day.session_date == self.plan.candidate.session_date
                    && (report.report_id != self.plan.candidate.report_id
                        || report.report_hash != self.plan.candidate.report_hash
                        || report.input_manifest_id != self.plan.candidate.input_manifest_id
                        || report.as_of != self.plan.candidate.trigger_at)
                {
                    return Err(conflict("outcome_trigger_report"));
                }
            }
            if day
                .observations
                .windows(2)
                .any(|pair| pair[0].security_id >= pair[1].security_id)
            {
                return Err(conflict("outcome_security_order"));
            }
            for row in &day.observations {
                if self
                    .plan
                    .candidate
                    .securities
                    .binary_search(&row.security_id)
                    .is_err()
                {
                    return Err(conflict("outcome_frozen_membership"));
                }
                if let Some(quote) = &row.quote {
                    if day.report.is_none()
                        || row.special.is_some()
                        || quote.reference.input_unit_id.is_nil()
                        || quote.reference.source_content_hash != quote.evidence.source_hash
                    {
                        return Err(conflict("outcome_quote_reference"));
                    }
                    positive(&quote.raw_close)?;
                    if let Some(factor) = &quote.adj_factor {
                        positive(factor)?;
                    }
                    nonnegative(&quote.amount_cny)?;
                    evidence(&quote.evidence, mode, day.session_date)?;
                }
                if let Some(derived) = &row.derived {
                    if day.report.is_none() || !digest(&derived.feature_hash) {
                        return Err(conflict("outcome_derived_source"));
                    }
                    for value in [&derived.residual, &derived.z].into_iter().flatten() {
                        n::number(value)?;
                    }
                    if let Some(amount) = &derived.amount_baseline_cny {
                        nonnegative(amount)?;
                    }
                }
                if let Some(actions) = &row.actions {
                    let position = path
                        .iter()
                        .position(|d| *d == day.session_date)
                        .ok_or_else(|| conflict("outcome_action_interval"))?;
                    if position == 0
                        || actions.from_date != path[position - 1]
                        || actions.through_date != day.session_date
                    {
                        return Err(conflict("outcome_action_interval"));
                    }
                    if actions.events.len() > rules.maximum_actions_per_session {
                        return Err(capacity("outcome_actions"));
                    }
                    for (index, event) in actions.events.iter().enumerate() {
                        if event.sequence != index {
                            return Err(conflict("outcome_action_order"));
                        }
                        positive(&event.share_multiplier)?;
                        nonnegative(&event.cash_per_pre_action_share)?;
                    }
                    actions.evidence.available(mode)?;
                }
                if let Some(special) = &row.special {
                    if self
                        .plan
                        .anchor
                        .session_date
                        .is_none_or(|anchor| day.session_date <= anchor)
                    {
                        return Err(conflict("outcome_special_anchor"));
                    }
                    match special {
                        OutcomeSpecialValuation::SuspendedMarked {
                            raw_mark,
                            marked_from_date,
                            historical_status_hash,
                            valuation_source_hash,
                            policy_version,
                            ..
                        } => {
                            positive(raw_mark)?;
                            if *marked_from_date > day.session_date
                                || !trading_days.contains(marked_from_date)
                                || !digest(historical_status_hash)
                                || !digest(valuation_source_hash)
                                || policy_version != "m3-outcome-suspension-mark-v1"
                            {
                                return Err(conflict("outcome_suspension_evidence"));
                            }
                        }
                        OutcomeSpecialValuation::CashSettled {
                            cash_per_current_share,
                            historical_status_hash,
                            settlement_source_hash,
                            ..
                        } => {
                            nonnegative(cash_per_current_share)?;
                            if !digest(historical_status_hash) || !digest(settlement_source_hash) {
                                return Err(conflict("outcome_settlement_evidence"));
                            }
                        }
                    }
                    special.evidence().available(mode)?;
                }
            }
            if let Some(point) = &day.benchmark {
                match &self.plan.candidate.benchmark {
                    OutcomeBenchmark::TotalReturnIndex {
                        instrument_id,
                        contract_hash,
                        ..
                    } if *instrument_id == point.instrument_id
                        && *contract_hash == point.contract_hash => {}
                    _ => return Err(conflict("outcome_benchmark_identity")),
                }
                if self.plan.anchor.session_date == Some(day.session_date) {
                    positive(&point.total_return_level)?;
                } else {
                    nonnegative(&point.total_return_level)?;
                }
                evidence(&point.evidence, mode, day.session_date)?;
            }
        }
        Ok(())
    }
    pub fn fingerprint(&self, rules: &OutcomeRules) -> Result<String> {
        self.validate(rules)?;
        content_hash(self)
    }
}
