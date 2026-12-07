//! Request-local accounting shared by the original readers, including nested page rereads.
use crate::{
    application::{
        error::{AppError, Result},
        history_inputs::capacity,
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

pub(super) struct ComparisonReadMeter {
    totals: Mutex<(usize, usize)>,
    reserved: AtomicUsize,
    deadline: Instant,
}
impl ComparisonReadMeter {
    pub(super) fn new(
        bytes: usize,
        visits: usize,
        reserved: usize,
        deadline: Instant,
    ) -> Result<Self> {
        let value = Self {
            totals: Mutex::new((bytes, visits)),
            reserved: AtomicUsize::new(reserved),
            deadline,
        };
        value.charge(0, 0)?;
        value.allowance()?;
        Ok(value)
    }
    pub(super) fn check(&self) -> Result<()> {
        if Instant::now() >= self.deadline {
            return Err(AppError::WorkTimeout);
        }
        Ok(())
    }
    pub(super) fn totals(&self) -> Result<(usize, usize)> {
        self.totals
            .lock()
            .map(|v| *v)
            .map_err(|_| conflict("comparison_read_budget").into())
    }
    pub(super) fn charge(&self, bytes: usize, visits: usize) -> Result<()> {
        self.check()?;
        let rules = ValidationRules::baseline();
        let mut held = self
            .totals
            .lock()
            .map_err(|_| conflict("comparison_read_budget"))?;
        let next_bytes = held
            .0
            .checked_add(bytes)
            .filter(|v| *v <= rules.maximum_source_bytes)
            .ok_or_else(|| capacity("validation_original_source_bytes"))?;
        let next_visits = held
            .1
            .checked_add(visits)
            .filter(|v| *v <= rules.maximum_visits)
            .ok_or_else(|| capacity("validation_original_visits"))?;
        *held = (next_bytes, next_visits);
        Ok(())
    }
    pub(super) fn reserved(&self) -> usize {
        self.reserved.load(Ordering::Relaxed)
    }
    pub(super) fn allowance(&self) -> Result<usize> {
        self.check()?;
        ValidationRules::baseline()
            .maximum_frozen_bytes
            .checked_sub(self.reserved())
            .ok_or_else(|| capacity("validation_original_workspace").into())
    }
    pub(super) fn preflight(&self, bytes: usize, copies: usize) -> Result<()> {
        let available = self.allowance()?;
        if bytes.checked_mul(copies).is_none_or(|n| n > available) {
            return Err(capacity("validation_original_workspace").into());
        }
        Ok(())
    }
    pub(super) fn retain(self: &Arc<Self>, bytes: usize) -> Result<Retained> {
        let old = self.reserved();
        let next = old
            .checked_add(bytes)
            .filter(|n| *n <= ValidationRules::baseline().maximum_frozen_bytes)
            .ok_or_else(|| capacity("validation_original_workspace"))?;
        self.check()?;
        // One source is read sequentially; nested repository calls share this same scope.
        self.reserved.store(next, Ordering::Relaxed);
        Ok(Retained {
            meter: self.clone(),
            previous: old,
        })
    }
}
pub(super) struct Retained {
    meter: Arc<ComparisonReadMeter>,
    previous: usize,
}
impl Drop for Retained {
    fn drop(&mut self) {
        self.meter.reserved.store(self.previous, Ordering::Relaxed);
    }
}

impl super::facts::PgStore {
    pub(super) fn comparison_read_allowance(&self, maximum: usize) -> Result<usize> {
        self.comparison_read_meter
            .as_ref()
            .map_or(Ok(maximum), |m| Ok(maximum.min(m.allowance()?)))
    }
    pub(super) fn comparison_read_retain(&self, bytes: usize) -> Result<Option<Retained>> {
        self.comparison_read_meter
            .as_ref()
            .map(|m| m.retain(bytes))
            .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    fn meter(bytes: usize, visits: usize, held: usize) -> Result<ComparisonReadMeter> {
        ComparisonReadMeter::new(
            bytes,
            visits,
            held,
            Instant::now() + Duration::from_secs(30),
        )
    }
    #[test]
    fn shared_reads_never_reset_bytes_or_visits_and_rejection_is_atomic() {
        let r = ValidationRules::baseline();
        let a = Arc::new(meter(r.maximum_source_bytes - 7, r.maximum_visits - 3, 0).unwrap());
        let b = a.clone();
        a.charge(4, 1).unwrap();
        b.charge(3, 2).unwrap();
        for (bytes, visits) in [(1, 0), (0, 1), (usize::MAX, 0), (0, usize::MAX)] {
            assert_eq!(
                b.charge(bytes, visits).unwrap_err().code(),
                "capacity_exceeded"
            );
            assert_eq!(
                a.totals().unwrap(),
                (r.maximum_source_bytes, r.maximum_visits)
            );
        }
    }
    #[test]
    fn nested_live_material_is_released_on_error_without_releasing_read_charges() {
        let r = ValidationRules::baseline();
        let m = Arc::new(meter(17, 19, r.maximum_frozen_bytes - 100).unwrap());
        {
            let _a = m.retain(60).unwrap();
            {
                let _b = m.retain(40).unwrap();
                assert_eq!(m.allowance().unwrap(), 0);
                assert!(m.retain(1).is_err());
                m.charge(5, 3).unwrap();
            }
            assert_eq!(m.allowance().unwrap(), 40);
        }
        assert_eq!(m.allowance().unwrap(), 100);
        assert_eq!(m.totals().unwrap(), (22, 22));
    }
    #[test]
    fn body_workspace_preflight_includes_copies_and_rejects_overflow() {
        let r = ValidationRules::baseline();
        let m = meter(0, 0, r.maximum_frozen_bytes - 100).unwrap();
        m.preflight(25, 4).unwrap();
        assert!(m.preflight(26, 4).is_err());
        assert!(m.preflight(usize::MAX, 2).is_err());
        assert!(meter(r.maximum_source_bytes + 1, 0, 0).is_err());
        assert!(meter(0, r.maximum_visits + 1, 0).is_err());
        assert!(meter(0, 0, r.maximum_frozen_bytes + 1).is_err());
    }
    #[test]
    fn deadline_is_inherited_and_never_reissued_by_a_nested_read() {
        assert_eq!(
            ComparisonReadMeter::new(0, 0, 0, Instant::now())
                .err()
                .unwrap()
                .code(),
            "work_timeout"
        );
    }
}
