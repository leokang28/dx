//! Full plan, publication directory and original saved input use one read-only RR and meter.
use super::validation_statistics_registration::{SelectedSource, Selection};
use super::{
    comparison_read_meter::{ComparisonReadMeter, Retained},
    facts::PgStore,
    validation_history_snapshot::HistorySnapshot,
    validation_input_reads::checked,
    validation_input_restoration::PgValidationSavedInputReader,
};
use crate::{
    application::{
        comparison_summary_preparation::budget,
        error::{AppError, Result},
        validation_input_reads::{ValidationInputUsage, VerifiedValidationInputs},
        validation_input_restoration::{
            ValidationSavedInputPage, ValidationSavedInputReader, ValidationSavedInputScan,
            ValidationSavedInputSource,
        },
        validation_published_inputs::{
            StoredPublicationInventory, ValidationInputPublicationSource,
            ValidationPublishedInputQuery, ValidationPublishedInputReader,
            ValidationPublishedInputRepository,
        },
        validation_registered_sources::RegistrationSourceCheck,
        validation_statistics_registration::ValidationStatisticsRegistration,
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const DIRECTORY: &str = "SELECT jsonb_build_object(
 'protocol_id',p.job_id,'source_index',$2::int,'statistics_hash',p.content_hash,'plan_hash',p.plan_hash,
 'source',(SELECT jsonb_build_object('generation',s.generation,'recorded_at',s.recorded_at)
   FROM validation_evaluation_publication_source s WHERE s.job_id=p.job_id AND s.source_ordinal=$2),
 'pages',(SELECT coalesce(jsonb_agg(v ORDER BY ordinal),'[]'::jsonb) FROM
   (SELECT page_ordinal AS ordinal,unit_ordinal,unit_hash,content_hash,
     jsonb_build_object('generation',generation,'recorded_at',recorded_at) AS point
    FROM validation_evaluation_page_publication WHERE job_id=p.job_id AND source_ordinal=$2
    ORDER BY page_ordinal LIMIT 513) v),
 'scan',(SELECT jsonb_build_object('content_hash',s.content_hash,
     'point',jsonb_build_object('generation',s.generation,'recorded_at',s.recorded_at))
   FROM validation_evaluation_scan_publication s WHERE s.job_id=p.job_id AND s.source_ordinal=$2))::text AS document
 FROM validation_statistics_plan p WHERE p.job_id=$1";

pub struct PgValidationPublishedInputReader<'a> {
    // Nested raw-input reservations must unwind before the outer directory and plan.
    raw: PgValidationSavedInputReader<'a>,
    publication: ValidationInputPublicationSource,
    statistics: ValidationStatisticsRegistration,
    _directory_held: Retained,
    _statistics_held: Retained,
    meter: Arc<ComparisonReadMeter>,
}
impl ValidationPublishedInputRepository for PgStore {
    type Reader<'a> = PgValidationPublishedInputReader<'a>;
    async fn published_validation_inputs<'a>(
        &'a self,
        query: ValidationPublishedInputQuery<'_>,
        check: RegistrationSourceCheck<'a>,
    ) -> Result<Self::Reader<'a>> {
        check()?;
        let original = &query.statistics;
        if query.source_index >= original.expected.storage_counts().0
            || !(1..=300).contains(&original.timeout_seconds)
            || self.comparison_read_meter.is_some()
            || original.previous_visits < original.expected.reference_visits()
        {
            return Err(conflict("validation_published_input_read_scope").into());
        }
        let base = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                original.reserved_bytes,
                original.expected.retained_bytes(),
                65536,
            ],
        )?;
        let deadline = Instant::now() + Duration::from_secs(original.timeout_seconds.into());
        let meter = Arc::new(ComparisonReadMeter::new(
            original.previous_source_bytes,
            original.previous_visits,
            base,
            deadline,
        )?);
        checked(
            async {
                let snapshot =
                    HistorySnapshot::begin(&self.pool, meter.clone(), deadline, check).await?;
                let (statistics, inputs) =
                    Box::pin(super::validation_statistics_registration::read_in(
                        &snapshot,
                        original,
                        Some(Selection::Published(query.source_index)),
                        check,
                    ))
                    .await?;
                let Some(SelectedSource::Published(inputs)) = inputs else {
                    return Err(conflict("validation_statistics_input_source").into());
                };
                let statistics_held = meter.retain(statistics.retained_bytes())?;
                let inputs_held = meter.retain(inputs.retained_bytes())?;
                let bytes: i32 = {
                    let mut tx = snapshot.tx.lock().await;
                    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                        "SELECT octet_length(document) FROM ({DIRECTORY}) d"
                    )))
                    .bind(original.protocol_id)
                    .bind(query.source_index as i32)
                    .fetch_optional(&mut **tx)
                    .await?
                    .ok_or(AppError::NotFound)?
                };
                let bytes = usize::try_from(bytes)
                    .map_err(|_| conflict("validation_publication_directory_bytes"))?;
                meter.charge(32, 1)?;
                meter.preflight(bytes, 3)?;
                meter.charge(bytes, 1)?;
                let text: String = {
                    let mut tx = snapshot.tx.lock().await;
                    sqlx::query_scalar(DIRECTORY)
                        .bind(original.protocol_id)
                        .bind(query.source_index as i32)
                        .fetch_one(&mut **tx)
                        .await?
                };
                if text.len() != bytes {
                    return Err(conflict("validation_publication_directory_bytes").into());
                }
                let verify = || {
                    check()?;
                    meter.charge(0, 1)
                };
                let directory =
                    StoredPublicationInventory::decode(&text, meter.reserved(), &verify)?;
                drop(text);
                drop(inputs_held);
                let directory_held = meter.retain(directory.retained_bytes())?;
                let raw = Box::pin(PgValidationSavedInputReader::open_in_with_verified(
                    snapshot,
                    original.protocol_id,
                    query.source_index,
                    statistics.read_at(),
                    inputs,
                    check,
                ))
                .await?;
                let publication = directory.bind(&statistics, raw.saved(), &verify)?;
                check()?;
                meter.check()?;
                Ok(PgValidationPublishedInputReader {
                    raw,
                    publication,
                    statistics,
                    _directory_held: directory_held,
                    _statistics_held: statistics_held,
                    meter: meter.clone(),
                })
            },
            &meter,
            check,
        )
        .await
    }
}
impl ValidationPublishedInputReader for PgValidationPublishedInputReader<'_> {
    fn statistics(&self) -> &ValidationStatisticsRegistration {
        &self.statistics
    }
    fn publication(&self) -> &ValidationInputPublicationSource {
        &self.publication
    }
    fn calibration(
        &self,
        unit_ordinal: usize,
        reserved: usize,
    ) -> impl Future<
        Output = Result<
            crate::application::validation_calibration_restoration::StoredValidationCalibration,
        >,
    > + Send {
        self.raw
            .read_calibration(&self.statistics, unit_ordinal, reserved)
    }
    fn account_preparation(&self, additional: ValidationInputUsage) -> Result<()> {
        self.raw.check()?;
        self.meter
            .charge(additional.source_bytes, additional.reference_visits)
    }
}
impl ValidationSavedInputReader for PgValidationPublishedInputReader<'_> {
    fn inputs(&self) -> &VerifiedValidationInputs {
        self.raw.inputs()
    }
    fn saved(&self) -> &ValidationSavedInputSource {
        self.raw.saved()
    }
    fn usage(&self) -> Result<ValidationInputUsage> {
        self.raw.usage()
    }
    fn check(&self) -> Result<()> {
        self.raw.check()
    }
    async fn page(&self, ordinal: usize, reserved: usize) -> Result<ValidationSavedInputPage> {
        self.raw.page(ordinal, reserved).await
    }
    async fn scan(&self, reserved: usize) -> Result<Option<ValidationSavedInputScan>> {
        self.raw.scan(reserved).await
    }
    async fn close(self) -> Result<ValidationInputUsage> {
        self.raw.close().await
    }
}
