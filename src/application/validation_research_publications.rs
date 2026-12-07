//! Actual published research evidence; a receipt is not evidence of model fitting.
use super::{
    error::Result, research_queries::ResearchView,
    validation_registered_sources::RegistrationSourceCheck,
};
use crate::domain::state_inputs::conflict;
use chrono::{DateTime, Utc};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct ValidationResearchReceipt {
    pub(crate) ordinal: usize,
    pub(crate) generation: i64,
    pub(crate) committed_at: DateTime<Utc>,
    pub(crate) sealed_at: Option<DateTime<Utc>>,
    pub(crate) body_hash: String,
}

/// Created only after the physical directory, all published batches and result are verified.
/// The original input rows remain in the corresponding history source, including unpublished rows.
/// ```compile_fail
/// let _: dx::application::validation_research_publications::ValidationResearchPublications = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationResearchPublications {
    pub(crate) view: ResearchView,
    pub(crate) receipts: Vec<ValidationResearchReceipt>,
}
impl ValidationResearchPublications {
    pub fn view(&self) -> &ResearchView {
        &self.view
    }
    pub fn receipts(&self) -> &[ValidationResearchReceipt] {
        &self.receipts
    }
}

/// A history scan must account for every physical receipt, unlike a historical prefix query.
pub(crate) fn verify_timeline(
    registered_at: DateTime<Utc>,
    read_at: DateTime<Utc>,
    checkpoint: usize,
    receipts: &[ValidationResearchReceipt],
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    check()?;
    if registered_at > read_at || checkpoint != receipts.len() {
        return Err(conflict("validation_research_publication_inventory").into());
    }
    let mut previous = registered_at;
    for (ordinal, receipt) in receipts.iter().enumerate() {
        check()?;
        if receipt.ordinal != ordinal
            || receipt.generation < 1
            || receipt.committed_at < previous
            || receipt.committed_at > read_at
            || receipt
                .sealed_at
                .is_some_and(|at| at < registered_at || at > read_at)
        {
            return Err(conflict("validation_research_publication_clock").into());
        }
        previous = receipt.committed_at;
    }
    check()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::error::AppError;
    use chrono::Duration;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn at(n: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(n, 0).unwrap()
    }
    fn receipts() -> Vec<ValidationResearchReceipt> {
        (0..3)
            .map(|ordinal| ValidationResearchReceipt {
                ordinal,
                generation: if ordinal == 0 { 1 } else { 4 },
                committed_at: at(20 + ordinal as i64),
                sealed_at: (ordinal == 2).then_some(at(21)),
                body_hash: "a".repeat(64),
            })
            .collect()
    }
    #[test]
    fn complete_physical_timeline_keeps_empty_partial_and_reclaimed_generations() {
        let mut r = receipts();
        for prefix in 0..=3 {
            verify_timeline(at(10), at(22), prefix, &r[..prefix], &|| Ok(())).unwrap();
        }
        r[1].committed_at = r[0].committed_at;
        r[2].sealed_at = Some(at(22));
        verify_timeline(at(10), at(22), 3, &r, &|| Ok(())).unwrap();
        // A seal clock can exceed its commit clock; both must be checked independently.
        r[2].sealed_at = Some(at(23));
        assert!(verify_timeline(at(10), at(22), 3, &r, &|| Ok(())).is_err());
    }
    #[test]
    fn missing_reordered_or_one_microsecond_future_facts_never_become_empty_history() {
        for fault in 0..8 {
            let mut r = receipts();
            match fault {
                0 => {
                    r.pop();
                }
                1 => r[0].ordinal = 1,
                2 => r[1].generation = 0,
                3 => r[0].committed_at = at(10) - Duration::microseconds(1),
                4 => r[1].committed_at = r[0].committed_at - Duration::microseconds(1),
                5 => r[2].committed_at = at(22) + Duration::microseconds(1),
                6 => r[2].sealed_at = Some(at(22) + Duration::microseconds(1)),
                _ => r[2].sealed_at = Some(at(10) - Duration::microseconds(1)),
            }
            assert_eq!(
                verify_timeline(at(10), at(22), 3, &r, &|| Ok(()))
                    .unwrap_err()
                    .code(),
                "context_conflict",
                "fault {fault}"
            );
        }
        assert!(verify_timeline(at(23), at(22), 0, &[], &|| Ok(())).is_err());
    }
    #[test]
    fn cancellation_at_every_timeline_boundary_rejects_the_complete_result() {
        for stop in 1..=5 {
            let calls = AtomicUsize::new(0);
            let check = || {
                if calls.fetch_add(1, Ordering::Relaxed) + 1 == stop {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            };
            assert_eq!(
                verify_timeline(at(10), at(22), 3, &receipts(), &check)
                    .unwrap_err()
                    .code(),
                "work_timeout"
            );
        }
    }
}
