use super::error::Result;
use crate::domain::{
    policy::{Policies, ReadContext},
    record::Payload,
    selection::{Revision, Selection},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BatchEvidence {
    #[serde(default)]
    pub coverage_limitation: Option<String>,
    pub starts_traversal: bool,
    pub id: Uuid,
    pub source: String,
    pub status: String,
    pub coverage_start: DateTime<Utc>,
    pub coverage_end: DateTime<Utc>,
    pub accepted: i32,
    pub duplicate: i32,
    pub quarantined: i32,
    pub captured_at: DateTime<Utc>,
    pub exhausted: bool,
}
#[derive(Clone, Debug)]
pub struct CapturedInput {
    pub provenance: crate::domain::record::Provenance,
    pub dataset_hash: String,
    pub context: ReadContext,
    pub policies: Policies,
    pub selection: Selection,
    pub batches: Vec<BatchEvidence>,
}
impl CapturedInput {
    pub fn revision_ids(&self) -> Vec<Uuid> {
        let (market, _) = self.market();
        let mut ids: Vec<_> = self
            .news()
            .into_iter()
            .chain(market)
            .chain(self.securities())
            .chain(self.calendars())
            .chain(self.relations())
            .chain(self.selection.retracted.iter())
            .map(|r| r.id)
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }
    pub fn relations(&self) -> Vec<&Revision> {
        let available: std::collections::BTreeSet<_> = self
            .selection
            .selected
            .iter()
            .chain(&self.selection.retracted)
            .map(|r| r.id)
            .chain(
                self.selection
                    .excluded
                    .iter()
                    .filter(|e| matches!(e.reason.as_str(), "superseded" | "lower_source_priority"))
                    .map(|e| e.revision_id),
            )
            .collect();
        self.selection.selected.iter().filter(|r|matches!(&r.record.fact,Payload::SecurityRelation(v) if v.validity.contains(self.context.as_of) && v.evidence_revision_id.is_none_or(|id|available.contains(&id)))).collect()
    }
    pub fn securities(&self) -> Vec<&Revision> {
        self.selection.selected.iter().filter(|r|matches!(&r.record.fact,Payload::Security(v) if v.validity.contains(self.context.as_of))).collect()
    }
    pub fn market(&self) -> (Vec<&Revision>, Vec<crate::domain::selection::Exclusion>) {
        use crate::domain::{record::IntervalKind, selection::Exclusion};
        let calendars = self.calendars();
        let mut bars = Vec::new();
        let mut excluded = Vec::new();
        for revision in &self.selection.selected {
            let Payload::MarketBar(bar) = &revision.record.fact else {
                continue;
            };
            let calendar = calendars.iter().find_map(|r| match &r.record.fact {
                Payload::Calendar(c)
                    if c.exchange == bar.exchange && c.session_date == bar.session_date =>
                {
                    Some(c)
                }
                _ => None,
            });
            let reason = if bar.interval_end > self.context.as_of {
                Some("interval_not_finished")
            } else if let Some(calendar) = calendar {
                if !calendar.is_open {
                    Some("closed_session")
                } else if bar.interval_kind == IntervalKind::Daily
                    && calendar.close().is_none_or(|end| end > self.context.as_of)
                {
                    Some("daily_session_not_finished")
                } else if bar.interval_kind == IntervalKind::Daily
                    && (calendar.close() != Some(bar.interval_end)
                        || calendar
                            .sessions
                            .first()
                            .is_none_or(|s| s.start != bar.interval_start))
                {
                    Some("daily_interval_mismatch")
                } else if bar.interval_kind == IntervalKind::Minute
                    && !calendar
                        .sessions
                        .iter()
                        .any(|s| s.start <= bar.interval_start && bar.interval_end <= s.end)
                {
                    Some("outside_trading_session")
                } else {
                    None
                }
            } else {
                Some("missing_calendar")
            };
            if let Some(reason) = reason {
                excluded.push(Exclusion {
                    fact_kind: crate::domain::record::FactKind::MarketBar,
                    revision_id: revision.id,
                    reason: reason.into(),
                });
            } else {
                bars.push(revision);
            }
        }
        (bars, excluded)
    }
    pub fn calendars(&self) -> Vec<&Revision> {
        self.selection
            .selected
            .iter()
            .filter(|r| {
                matches!(r.record.fact, Payload::Calendar(_))
                    && self.policies.calendar.content.revision_ids.contains(&r.id)
            })
            .collect()
    }
    pub fn session_grid(
        &self,
        from: DateTime<Utc>,
        to: DateTime<Utc>,
    ) -> Result<Vec<DateTime<Utc>>> {
        use crate::domain::error::DomainError;
        if from > to || to.signed_duration_since(from).num_days() > 365 {
            return Err(DomainError::invalid("range", "from must not exceed to").into());
        }
        let calendars = self.calendars();
        if calendars.is_empty() {
            return Err(DomainError::new(
                "capability_missing",
                "calendar",
                "no eligible frozen calendar sessions",
            )
            .into());
        }
        let mut dates = std::collections::BTreeMap::new();
        for revision in &calendars {
            if let Payload::Calendar(v) = &revision.record.fact {
                dates
                    .entry((&v.exchange, &v.timezone))
                    .or_insert_with(std::collections::BTreeSet::new)
                    .insert(v.session_date);
            }
        }
        for ((_, zone), known) in dates {
            let zone = zone
                .parse::<chrono_tz::Tz>()
                .map_err(|_| DomainError::invalid("timezone", "invalid calendar timezone"))?;
            let mut date = from.with_timezone(&zone).date_naive();
            let end = to.with_timezone(&zone).date_naive();
            while date <= end {
                if !known.contains(&date) {
                    return Err(DomainError::new(
                        "capability_missing",
                        "calendar",
                        "calendar coverage contains unknown dates; weekdays are not a substitute",
                    )
                    .into());
                }
                date = date
                    .succ_opt()
                    .ok_or_else(|| DomainError::invalid("range", "date overflow"))?;
            }
        }
        let ticks: std::collections::BTreeSet<_> = calendars
            .into_iter()
            .filter_map(|r| match &r.record.fact {
                Payload::Calendar(v) => v.close(),
                _ => None,
            })
            .filter(|at| *at >= from && *at <= to)
            .collect();
        if ticks.len() > 366 {
            return Err(DomainError::new(
                "capacity_exceeded",
                "ticks",
                "M0 daily runs support at most 366 ticks",
            )
            .into());
        }
        Ok(ticks.into_iter().collect())
    }
    pub fn news(&self) -> Vec<&Revision> {
        self.selection
            .selected
            .iter()
            .filter(|r| matches!(r.record.fact, Payload::News(_)))
            .collect()
    }
}
pub trait InputRepository: Send + Sync {
    fn load(&self, context: ReadContext) -> impl Future<Output = Result<CapturedInput>> + Send;
}
