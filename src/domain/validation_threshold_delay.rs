//! Relative delay over the same complete threshold-detection input, never event lead time.
use super::{
    comparison_delay::{
        ComparisonDelayBuilder, ComparisonDelayContinuation, ComparisonDelayInput,
        ComparisonDelaySummary,
    },
    comparison_trigger::ComparisonTriggerRow,
    error::{DomainError, Result},
    policy::content_hash,
    state_inputs::{conflict, encoded_size},
    validation_rules::ValidationRules,
    validation_threshold_detection::ValidationThresholdDetection,
};
use serde::Serialize;
use std::cell::Cell;

const VERSION: &str = "m4-validation-threshold-relative-delay-v1";
const SCRATCH: usize = 64 * 1024;
type Check<'a, E = DomainError> = &'a (dyn Fn() -> std::result::Result<(), E> + Sync);
fn capacity() -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        "validation_threshold_delay_budget",
        "complete threshold delay exceeds shared space or cumulative references",
    )
}
fn space(parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |used, part| {
        used.checked_add(*part)
            .filter(|n| *n <= ValidationRules::baseline().maximum_frozen_bytes)
            .ok_or_else(capacity)
    })
}
fn size(value: &impl Serialize) -> Result<usize> {
    encoded_size(value, ValidationRules::baseline().maximum_frozen_bytes)
}
fn tick<E: From<DomainError>>(
    visits: &Cell<usize>,
    check: Check<'_, E>,
) -> std::result::Result<(), E> {
    check()?;
    visits.set(
        visits
            .get()
            .checked_add(1)
            .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
            .ok_or_else(capacity)?,
    );
    Ok(())
}

/// Episode/snapshot declarations; application code must bind these to each actual original page.
#[derive(Serialize)]
pub struct ValidationThresholdDelayInput<'a> {
    pub episode_id: &'a str,
    pub snapshot_id: &'a str,
    pub rows: &'a [ComparisonTriggerRow],
}

/// Complete numerical delay bound to the prior complete detection, not a published-source capability.
/// ```compile_fail
/// let _: dx::domain::validation_threshold_delay::ValidationThresholdDelay = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationThresholdDelay {
    version: &'static str,
    threshold_detection_hash: String,
    delay: ComparisonDelaySummary,
    content_hash: String,
    #[serde(skip)]
    visits: usize,
    #[serde(skip)]
    retained: usize,
}
impl ValidationThresholdDelay {
    pub fn detection_hash(&self) -> &str {
        &self.threshold_detection_hash
    }
    pub fn delay(&self) -> &ComparisonDelaySummary {
        &self.delay
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}

pub struct ValidationThresholdDelayBuilder<'a> {
    detection: &'a ValidationThresholdDetection,
    delay: ComparisonDelayBuilder<'a>,
    accepted: usize,
    visits: usize,
    retained: usize,
}

/// Complete second-pass state; no external JSON can manufacture a verified prefix.
/// ```compile_fail
/// let _: dx::domain::validation_threshold_delay::ValidationThresholdDelayContinuation = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Serialize)]
pub struct ValidationThresholdDelayContinuation {
    version: &'static str,
    detection_hash: String,
    delay: ComparisonDelayContinuation,
    accepted: usize,
    visits: usize,
    retained: usize,
}
impl ValidationThresholdDelayContinuation {
    pub(crate) fn prepared_prefix(&self) -> impl Serialize + '_ {
        #[derive(Serialize)]
        struct Prefix<'a, T: Serialize> {
            version: &'static str,
            detection_hash: &'a str,
            delay: T,
            accepted: usize,
        }
        Prefix {
            version: self.version,
            detection_hash: &self.detection_hash,
            delay: self.delay.prepared_prefix(),
            accepted: self.accepted,
        }
    }
    pub fn accepted_batches(&self) -> usize {
        self.accepted
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
    pub fn retained_bytes(&self) -> Result<usize> {
        space(&[self.retained, self.detection_hash.capacity(), SCRATCH])
    }
    pub fn resume<'a, E: From<DomainError>>(
        self,
        detection: &'a ValidationThresholdDetection,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_, E>,
    ) -> std::result::Result<ValidationThresholdDelayBuilder<'a>, E> {
        check()?;
        if self.version != VERSION
            || self.detection_hash != detection.content_hash()
            || self.accepted > detection.batch_roots().len()
        {
            return Err(conflict("validation_threshold_delay_continuation_detection").into());
        }
        if previous_visits < self.visits || previous_visits < detection.reference_visits() {
            return Err(conflict("validation_threshold_delay_visit_prefix").into());
        }
        if previous_visits > ValidationRules::baseline().maximum_visits {
            return Err(capacity().into());
        }
        space(&[
            reserved,
            detection.retained_bytes(),
            self.retained_bytes()?,
            SCRATCH,
        ])?;
        let delay = self.delay.resume(detection.detection())?;
        let visits = Cell::new(previous_visits);
        tick(&visits, check)?;
        check()?;
        Ok(ValidationThresholdDelayBuilder {
            detection,
            delay,
            accepted: self.accepted,
            visits: visits.get(),
            retained: self.retained,
        })
    }
}
impl<'a> ValidationThresholdDelayBuilder<'a> {
    pub fn into_continuation(self) -> ValidationThresholdDelayContinuation {
        ValidationThresholdDelayContinuation {
            version: VERSION,
            detection_hash: self.detection.content_hash().into(),
            delay: self.delay.into_continuation(),
            accepted: self.accepted,
            visits: self.visits,
            retained: self.retained,
        }
    }
    pub fn new<E: From<DomainError>>(
        detection: &'a ValidationThresholdDetection,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_, E>,
    ) -> std::result::Result<Self, E> {
        check()?;
        if previous_visits < detection.reference_visits()
            || detection.batch_roots().len()
                != detection
                    .detection()
                    .declared_sample_count()
                    .div_ceil(ValidationRules::baseline().batch_size)
            || detection
                .batch_roots()
                .last()
                .is_some_and(|root| root != detection.detection().input_hash())
        {
            return Err(conflict("validation_threshold_delay_detection").into());
        }
        let visits = Cell::new(previous_visits);
        tick(&visits, check)?;
        let delay = ComparisonDelayBuilder::new(detection.detection());
        let retained = retained(&delay)?;
        space(&[reserved, detection.retained_bytes(), retained, SCRATCH])?;
        check()?;
        Ok(Self {
            detection,
            delay,
            accepted: 0,
            visits: visits.get(),
            retained,
        })
    }
    pub fn accepted_batches(&self) -> usize {
        self.accepted
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }

    pub fn accept<E: From<DomainError>>(
        &mut self,
        batch: &[ValidationThresholdDelayInput<'_>],
        previous_visits: usize,
        reserved: usize,
        check: Check<'_, E>,
    ) -> std::result::Result<(), E> {
        check()?;
        self.prefix(previous_visits)?;
        if batch.len() > ValidationRules::baseline().batch_size {
            return Err(capacity().into());
        }
        let expected = self
            .detection
            .batch_roots()
            .get(self.accepted)
            .ok_or_else(|| conflict("validation_threshold_delay_extra_batch"))?;
        let input_bytes = size(&batch)?;
        // A row can create eight counters, points and a new episode/stage. Reserve the full
        // bounded growth before staging it, including map entries and both copies of touched state.
        let growth = batch.len().checked_mul(64 * 1024).ok_or_else(capacity)?;
        let base = space(&[
            reserved,
            self.detection.retained_bytes(),
            input_bytes,
            input_bytes,
            input_bytes,
            growth,
            SCRATCH,
        ])?;
        space(&[base, self.retained, self.retained, self.retained])?;
        let borrowed: Vec<_> = batch
            .iter()
            .map(|r| ComparisonDelayInput {
                episode_id: r.episode_id,
                snapshot_id: r.snapshot_id,
                rows: r.rows,
            })
            .collect();
        let mut next = self.delay.clone();
        let visits = Cell::new(previous_visits);
        next.accept_threshold(&borrowed, self.detection.rule(), expected, &|| {
            tick(&visits, check)
        })?;
        let next_retained = retained(&next)?;
        space(&[base, self.retained, next_retained, next_retained])?;
        tick(&visits, check)?;
        check()?;
        self.delay = next;
        self.retained = next_retained;
        self.visits = visits.get();
        self.accepted += 1;
        Ok(())
    }
    pub fn finish<E: From<DomainError>>(
        &self,
        previous_visits: usize,
        reserved: usize,
        check: Check<'_, E>,
    ) -> std::result::Result<ValidationThresholdDelay, E> {
        check()?;
        self.prefix(previous_visits)?;
        if self.accepted != self.detection.batch_roots().len() {
            return Err(conflict("validation_threshold_delay_incomplete").into());
        }
        let visits = Cell::new(previous_visits);
        tick(&visits, check)?;
        let held = space(&[
            reserved,
            self.detection.retained_bytes(),
            self.retained,
            self.retained,
            self.retained,
            self.retained,
            SCRATCH,
        ])?;
        let delay = self.delay.clone().finish()?;
        let mut out = ValidationThresholdDelay {
            version: VERSION,
            threshold_detection_hash: self.detection.content_hash().into(),
            delay,
            content_hash: String::new(),
            visits: 0,
            retained: 0,
        };
        let encoded = size(&out)?;
        space(&[held, encoded, encoded, encoded, SCRATCH])?;
        out.content_hash = content_hash(&(
            VERSION,
            &out.threshold_detection_hash,
            out.delay.content_hash(),
        ))?;
        out.retained = space(&[encoded, encoded, encoded, SCRATCH])?;
        tick(&visits, check)?;
        check()?;
        out.visits = visits.get();
        Ok(out)
    }
    fn prefix(&self, previous: usize) -> Result<()> {
        if previous < self.visits {
            return Err(conflict("validation_threshold_delay_visit_prefix"));
        }
        if previous > ValidationRules::baseline().maximum_visits {
            return Err(capacity());
        }
        Ok(())
    }
}
fn retained(delay: &ComparisonDelayBuilder<'_>) -> Result<usize> {
    let bytes = delay.workspace_bytes(ValidationRules::baseline().maximum_frozen_bytes)?;
    space(&[bytes, bytes, bytes, SCRATCH])
}

#[cfg(test)]
#[path = "validation_threshold_delay_tests.rs"]
mod tests;
