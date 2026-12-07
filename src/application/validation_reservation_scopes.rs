//! Complete original scopes and recorded ledgers of actual prior reservations. Current-use
//! classification and historical execution/access gaps still precede first-use assessment.
use super::{
    error::Result, validation_observation_scope::ValidationObservationOverlap,
    validation_registered_sources::RegistrationSourceCheck,
    validation_registration::ValidationReservedChild,
    validation_registration_scope::ValidationRegistrationScopes,
};
use crate::domain::state_inputs::conflict;
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub struct ValidationReservationClocks {
    pub(crate) registered_at: DateTime<Utc>,
    pub(crate) prepared_at: DateTime<Utc>,
    pub(crate) scope_recorded_at: DateTime<Utc>,
    pub(crate) reserved_at: DateTime<Utc>,
    pub(crate) checked_through: DateTime<Utc>,
    pub(crate) started_at: DateTime<Utc>,
}
impl ValidationReservationClocks {
    pub fn reserved_at(&self) -> DateTime<Utc> {
        self.reserved_at
    }
    pub fn scope_recorded_at(&self) -> DateTime<Utc> {
        self.scope_recorded_at
    }
    pub(crate) fn validate(
        &self,
        children: &[ValidationReservedChild],
        at: DateTime<Utc>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        check()?;
        if self.registered_at > self.prepared_at
            || self.prepared_at > self.scope_recorded_at
            || self.scope_recorded_at > self.reserved_at
            || self.reserved_at > at
            || self.checked_through != self.reserved_at
            || self.started_at != self.reserved_at
        {
            return Err(conflict("validation_prior_scope_clock").into());
        }
        for child in children {
            check()?;
            if child.reserved_at() < self.registered_at || child.reserved_at() > self.reserved_at {
                return Err(conflict("validation_prior_scope_child_clock").into());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
pub struct ValidationPriorReservationScope {
    pub(crate) job_id: Uuid,
    pub(crate) state_at_snapshot: String,
    pub(crate) clocks: ValidationReservationClocks,
    pub(crate) scopes: ValidationRegistrationScopes,
    pub(crate) overlap: ValidationObservationOverlap,
    pub(crate) recorded_ledger: super::validation_recorded_ledger::ValidationRecordedLedger,
    pub(crate) children: super::validation_history_children::ValidationHistoryChildren,
}
impl ValidationPriorReservationScope {
    pub fn children(&self) -> &super::validation_history_children::ValidationHistoryChildren {
        &self.children
    }
    pub fn job_id(&self) -> Uuid {
        self.job_id
    }
    pub fn state_at_snapshot(&self) -> &str {
        &self.state_at_snapshot
    }
    pub fn clocks(&self) -> &ValidationReservationClocks {
        &self.clocks
    }
    pub fn scopes(&self) -> &ValidationRegistrationScopes {
        &self.scopes
    }
    pub fn overlap(&self) -> &ValidationObservationOverlap {
        &self.overlap
    }
    pub fn recorded_ledger(&self) -> &super::validation_recorded_ledger::ValidationRecordedLedger {
        &self.recorded_ledger
    }
}

/// Only actual original restoration and complete physical scope verification create this.
/// All reservation states, zero/disjoint scopes and old ledger claims remain. This is not
/// certification of complete current-use history or of the old producer's actual scan.
/// ```compile_fail
/// let _: dx::application::validation_reservation_scopes::ValidationReservationScopes = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn omit(h: &mut dx::application::validation_reservation_scopes::ValidationReservationScopes) { h.reservations().clear(); }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationReservationScopes {
    pub(crate) version: &'static str,
    pub(crate) protocol_id: Uuid,
    pub(crate) protocol_hash: String,
    pub(crate) inventory_hash: String,
    pub(crate) snapshot_revision: i64,
    pub(crate) snapshot_read_at: DateTime<Utc>,
    pub(crate) reservations: Vec<ValidationPriorReservationScope>,
    pub(crate) content_hash: String,
    #[serde(skip)]
    pub(crate) source_bytes: usize,
    #[serde(skip)]
    pub(crate) visits: usize,
    #[serde(skip)]
    pub(crate) retained_extra: usize,
}
impl ValidationReservationScopes {
    pub fn reservations(&self) -> &[ValidationPriorReservationScope] {
        &self.reservations
    }
    pub fn snapshot_revision(&self) -> i64 {
        self.snapshot_revision
    }
    pub fn snapshot_read_at(&self) -> DateTime<Utc> {
        self.snapshot_read_at
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn source_bytes_used(&self) -> usize {
        self.source_bytes
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
    pub(crate) fn retained_extra(&self) -> usize {
        self.retained_extra
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    fn clocks() -> ValidationReservationClocks {
        let t = "2024-01-01T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
        ValidationReservationClocks {
            registered_at: t,
            prepared_at: t + Duration::seconds(1),
            scope_recorded_at: t + Duration::seconds(2),
            reserved_at: t + Duration::seconds(3),
            checked_through: t + Duration::seconds(3),
            started_at: t + Duration::seconds(3),
        }
    }
    #[test]
    fn original_clocks_preserve_order_exact_cutoff_and_equal_boundaries() {
        let c = clocks();
        c.validate(&[], c.reserved_at, &|| Ok(())).unwrap();
        let t = c.reserved_at;
        let equal = ValidationReservationClocks {
            registered_at: t,
            prepared_at: t,
            scope_recorded_at: t,
            reserved_at: t,
            checked_through: t,
            started_at: t,
        };
        equal.validate(&[], t, &|| Ok(())).unwrap();
        for case in 0..6 {
            let mut c = clocks();
            let at = c.reserved_at;
            match case {
                0 => c.registered_at = c.prepared_at + Duration::microseconds(1),
                1 => c.prepared_at = c.scope_recorded_at + Duration::microseconds(1),
                2 => c.scope_recorded_at = c.reserved_at + Duration::microseconds(1),
                3 => c.checked_through += Duration::microseconds(1),
                4 => c.started_at -= Duration::microseconds(1),
                _ => {
                    c.reserved_at += Duration::microseconds(1);
                    c.checked_through = c.reserved_at;
                    c.started_at = c.reserved_at;
                }
            }
            assert_eq!(
                c.validate(&[], at, &|| Ok(())).unwrap_err().code(),
                "context_conflict"
            );
        }
    }
    #[test]
    fn original_child_clock_and_cancellation_cannot_be_hidden_by_valid_parent_clocks() {
        let c = clocks();
        let mut child = ValidationReservedChild {
            source_ordinal: 0,
            kind: "research_experiment".into(),
            intent_key: "synthetic".into(),
            build_fingerprint: "a".repeat(64),
            reserved_at: c.registered_at,
        };
        for t in [c.registered_at, c.prepared_at, c.reserved_at] {
            child.reserved_at = t;
            c.validate(std::slice::from_ref(&child), c.reserved_at, &|| Ok(()))
                .unwrap();
        }
        for t in [
            c.registered_at - Duration::microseconds(1),
            c.reserved_at + Duration::microseconds(1),
        ] {
            child.reserved_at = t;
            assert_eq!(
                c.validate(std::slice::from_ref(&child), c.reserved_at, &|| Ok(()))
                    .unwrap_err()
                    .code(),
                "context_conflict"
            );
        }
        assert_eq!(
            c.validate(&[], c.reserved_at, &|| Err(
                super::super::error::AppError::WorkTimeout
            ))
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
}
