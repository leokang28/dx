//! Rebuild from frozen input, then bind the exact body to a physical publication.
use super::{
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
    comparison_samples::size,
    comparison_statistics_preparation::{
        PreparedComparisonStatistics, prepare_comparison_statistics_reserved,
    },
    comparison_training::{ComparisonTraining, prepare_comparison_training_reserved},
    error::{AppError, Result},
    history_inputs::capacity,
};
use crate::domain::state_inputs::conflict;
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::time::{Duration, Instant};
use uuid::Uuid;

/// Immutable publication coordinates, never the current lease owner.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonPublication {
    pub(crate) job_id: Uuid,
    pub(crate) ordinal: usize,
    pub(crate) header_hash: String,
    pub(crate) content_hash: String,
    pub(crate) build_fingerprint: String,
    pub(crate) generation: i64,
    pub(crate) owner_token: Uuid,
    pub(crate) committed_at: DateTime<Utc>,
    pub(crate) receipt_committed_at: DateTime<Utc>,
}
impl ComparisonPublication {
    pub fn generation(&self) -> i64 {
        self.generation
    }
    pub fn committed_at(&self) -> DateTime<Utc> {
        self.committed_at
    }
    pub fn validate_binding(
        &self,
        registration: &ComparisonRegistration,
        ordinal: usize,
        root: &str,
    ) -> Result<()> {
        if self.job_id != registration.job_id()
            || self.ordinal != ordinal
            || self.content_hash != root
            || self.header_hash != registration.header().content_hash()
            || self.build_fingerprint != registration.header().plan().build_fingerprint
            || self.generation <= 0
            || self.committed_at < registration.registered_at()
            || self.receipt_committed_at < self.committed_at
        {
            return Err(conflict("comparison_publication").into());
        }
        Ok(())
    }
}

/// Complete Train plus its first physical receipt. A JSON claim is not authority.
/// ```compile_fail
/// let _: dx::application::comparison_statistics_restoration::RestoredComparisonTraining = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct RestoredComparisonTraining {
    training: ComparisonTraining,
    publication: ComparisonPublication,
}
impl RestoredComparisonTraining {
    pub fn training(&self) -> &ComparisonTraining {
        &self.training
    }
    pub fn publication(&self) -> &ComparisonPublication {
        &self.publication
    }
    pub fn validate_registration(&self, registration: &ComparisonRegistration) -> Result<()> {
        self.training.validate_registration(registration)?;
        self.publication
            .validate_binding(registration, 0, self.training.content_hash())
    }
}

/// One complete committed unit; the model still needs every original unit.
/// ```compile_fail
/// let _: dx::application::comparison_statistics_restoration::RestoredComparisonStatistics = serde_json::from_str("{}").unwrap();
/// ```
#[derive(Debug, Serialize)]
pub struct RestoredComparisonStatistics {
    statistics: PreparedComparisonStatistics,
    publication: ComparisonPublication,
}
impl RestoredComparisonStatistics {
    pub fn statistics(&self) -> &PreparedComparisonStatistics {
        &self.statistics
    }
    pub fn publication(&self) -> &ComparisonPublication {
        &self.publication
    }
}

pub trait ComparisonStatisticsReadRepository: ComparisonRepository {
    /// Compare full prepared body and physical origin; no deserialization shortcut.
    fn comparison_training_publication(
        &self,
        registration: &ComparisonRegistration,
        training: &ComparisonTraining,
        reserved_bytes: usize,
    ) -> impl Future<Output = Result<ComparisonPublication>> + Send;
    fn comparison_statistics_publication(
        &self,
        registration: &ComparisonRegistration,
        training: &RestoredComparisonTraining,
        statistics: &PreparedComparisonStatistics,
        reserved_bytes: usize,
    ) -> impl Future<Output = Result<ComparisonPublication>> + Send;
}

pub async fn restore_comparison_training<R: ComparisonStatisticsReadRepository + Sync>(
    repository: &R,
    registration: &ComparisonRegistration,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<RestoredComparisonTraining> {
    let timeout = Duration::from_secs(registration.request().retry.unit_timeout_seconds.into());
    let deadline = Instant::now() + timeout;
    let check = || {
        check()?;
        if Instant::now() >= deadline {
            return Err(AppError::WorkTimeout);
        }
        Ok(())
    };
    tokio::time::timeout(timeout, async {
        check()?;
        let training =
            prepare_comparison_training_reserved(repository, registration, reserved_bytes, &check)
                .await?;
        check()?;
        let publication = repository
            .comparison_training_publication(registration, &training, reserved_bytes)
            .await?;
        publication.validate_binding(registration, 0, training.content_hash())?;
        check()?;
        Ok(RestoredComparisonTraining {
            training,
            publication,
        })
    })
    .await
    .map_err(|_| AppError::WorkTimeout)?
}

pub async fn restore_comparison_statistics<R: ComparisonStatisticsReadRepository + Sync>(
    repository: &R,
    registration: &ComparisonRegistration,
    training: &RestoredComparisonTraining,
    ordinal: usize,
    reserved_bytes: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<RestoredComparisonStatistics> {
    let timeout = Duration::from_secs(registration.request().retry.unit_timeout_seconds.into());
    let deadline = Instant::now() + timeout;
    let check = || {
        check()?;
        if Instant::now() >= deadline {
            return Err(AppError::WorkTimeout);
        }
        Ok(())
    };
    tokio::time::timeout(timeout, async {
        check()?;
        training.validate_registration(registration)?;
        let maximum = registration.request().rules.maximum_frozen_bytes;
        // Preparation counts the Train body; also retain its publication evidence.
        let reserved = reserved_bytes
            .checked_add(size(training.publication(), maximum)? + 16)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| capacity("comparison_restore_workspace"))?;
        let statistics = prepare_comparison_statistics_reserved(
            repository,
            registration,
            training.training(),
            ordinal,
            reserved,
            &check,
        )
        .await?;
        check()?;
        let publication = repository
            .comparison_statistics_publication(registration, training, &statistics, reserved_bytes)
            .await?;
        publication.validate_binding(registration, ordinal, statistics.content_hash())?;
        check()?;
        Ok(RestoredComparisonStatistics {
            statistics,
            publication,
        })
    })
    .await
    .map_err(|_| AppError::WorkTimeout)?
}
