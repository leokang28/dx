//! Stored directory, original comparison and saved bodies share one physical read-only snapshot.
use super::{
    comparison_read_meter::{ComparisonReadMeter, Retained},
    facts::PgStore,
    validation_history_snapshot::HistorySnapshot,
    validation_input_reads::{PgValidationInputReader, checked},
};
use crate::{
    application::{
        error::{AppError, Result},
        validation_input_reads::{
            ValidationInputReader, ValidationInputUsage, VerifiedValidationInputs,
        },
        validation_input_restoration::{
            StoredInputInventory, ValidationSavedInputPage, ValidationSavedInputQuery,
            ValidationSavedInputReader, ValidationSavedInputRepository, ValidationSavedInputScan,
            ValidationSavedInputSource,
        },
        validation_registered_sources::RegistrationSourceCheck,
    },
    domain::state_inputs::conflict,
};
use chrono::{DateTime, Utc};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::Mutex;

#[path = "validation_calibration_reads.rs"]
mod calibration;

// Body lengths are measured without sending them to the application. The directory itself
// is also measured before fetching; 513 detects corrupt inventories beyond the 512-page limit.
const DIRECTORY: &str = "SELECT jsonb_build_object('header',to_jsonb(s),'pages',
 (SELECT coalesce(jsonb_agg(p ORDER BY ordinal),'[]'::jsonb) FROM
  (SELECT comparison_job_id,ordinal,first_sample,sample_count,
    jsonb_build_object('content_hash',content_hash,'canonical_bytes',canonical_bytes,
      'text_bytes',octet_length(content::text),'recorded_at',recorded_at) AS body
   FROM validation_evaluation_page WHERE job_id=$1 AND source_ordinal=$2 ORDER BY ordinal LIMIT 513) p),
 'scan',(SELECT jsonb_build_object('content_hash',content_hash,'canonical_bytes',canonical_bytes,
    'text_bytes',octet_length(content::text),'recorded_at',recorded_at)
   FROM validation_evaluation_scan WHERE job_id=$1 AND source_ordinal=$2))::text AS document
 FROM validation_evaluation_source s WHERE job_id=$1 AND source_ordinal=$2";

pub struct PgValidationSavedInputReader<'a> {
    // Drop the nested original reservation before restoring the outer directory reservation.
    original: PgValidationInputReader<'a>,
    saved: ValidationSavedInputSource,
    _held: Retained,
    operation: Mutex<()>,
    check: RegistrationSourceCheck<'a>,
}
impl ValidationSavedInputRepository for PgStore {
    type Reader<'a> = PgValidationSavedInputReader<'a>;
    async fn saved_validation_inputs<'a>(
        &'a self,
        query: ValidationSavedInputQuery,
        check: RegistrationSourceCheck<'a>,
    ) -> Result<Self::Reader<'a>> {
        check()?;
        if query.source_index >= 16
            || !(1..=300).contains(&query.timeout_seconds)
            || self.comparison_read_meter.is_some()
        {
            return Err(conflict("validation_saved_input_read_scope").into());
        }
        let base = query
            .reserved_bytes
            .checked_add(65536)
            .ok_or_else(|| conflict("validation_saved_input_workspace"))?;
        let deadline = Instant::now() + Duration::from_secs(query.timeout_seconds.into());
        let meter = Arc::new(ComparisonReadMeter::new(
            query.previous_source_bytes,
            query.previous_visits,
            base,
            deadline,
        )?);
        checked(
            async {
                let snapshot =
                    HistorySnapshot::begin(&self.pool, meter.clone(), deadline, check).await?;
                PgValidationSavedInputReader::open_in(
                    snapshot,
                    query.protocol_id,
                    query.source_index,
                    None,
                    check,
                )
                .await
            },
            &meter,
            check,
        )
        .await
    }
}
impl<'a> PgValidationSavedInputReader<'a> {
    pub(super) fn open_in(
        snapshot: HistorySnapshot<'a>,
        protocol_id: uuid::Uuid,
        source_index: usize,
        read_at: Option<DateTime<Utc>>,
        check: RegistrationSourceCheck<'a>,
    ) -> impl Future<Output = Result<Self>> + Send + 'a {
        // Return the common future directly. An extra async forwarding frame retains another
        // large restoration state on deeply nested callers' default thread stacks.
        Self::open_with_inputs(snapshot, protocol_id, source_index, read_at, None, check)
    }

    pub(super) fn open_in_with_verified(
        snapshot: HistorySnapshot<'a>,
        protocol_id: uuid::Uuid,
        source_index: usize,
        read_at: DateTime<Utc>,
        inputs: Box<VerifiedValidationInputs>,
        check: RegistrationSourceCheck<'a>,
    ) -> impl Future<Output = Result<Self>> + Send + 'a {
        Self::open_with_inputs(
            snapshot,
            protocol_id,
            source_index,
            Some(read_at),
            Some(inputs),
            check,
        )
    }

    async fn open_with_inputs(
        snapshot: HistorySnapshot<'a>,
        protocol_id: uuid::Uuid,
        source_index: usize,
        read_at: Option<DateTime<Utc>>,
        inputs: Option<Box<VerifiedValidationInputs>>,
        check: RegistrationSourceCheck<'a>,
    ) -> Result<Self> {
        let meter = snapshot.meter.clone();
        let inputs_held = inputs
            .as_ref()
            .map(|inputs| meter.retain(inputs.retained_bytes()))
            .transpose()?;
        let (observed_at, bytes): (DateTime<Utc>, i32) = {
            let mut tx = snapshot.tx.lock().await;
            // Only the fixed SQL constant is interpolated; both identifiers are bound.
            sqlx::query_as(sqlx::AssertSqlSafe(format!(
                "SELECT clock_timestamp(),octet_length(document) FROM ({DIRECTORY}) d"
            )))
            .bind(protocol_id)
            .bind(source_index as i32)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(AppError::NotFound)?
        };
        let read_at = read_at.unwrap_or(observed_at);
        let bytes = usize::try_from(bytes).map_err(|_| conflict("validation_saved_input_bytes"))?;
        meter.charge(32, 1)?;
        meter.preflight(bytes, 3)?;
        meter.charge(bytes, 1)?;
        let text: String = {
            let mut tx = snapshot.tx.lock().await;
            sqlx::query_scalar(DIRECTORY)
                .bind(protocol_id)
                .bind(source_index as i32)
                .fetch_one(&mut **tx)
                .await?
        };
        if text.len() != bytes {
            return Err(conflict("validation_saved_input_directory_bytes").into());
        }
        let verify = || {
            check()?;
            meter.charge(0, 1)
        };
        let directory = StoredInputInventory::decode(
            &text,
            protocol_id,
            source_index,
            read_at,
            meter.reserved(),
            &verify,
        )?;
        drop(text);
        // Move the original reservation inside the saved-directory reservation. No read or
        // allocation intervenes before from_verified reserves the same complete input again.
        drop(inputs_held);
        let held = meter.retain(directory.retained_bytes())?;
        let header = &directory.header;
        let original = if let Some(inputs) = inputs {
            PgValidationInputReader::from_verified(snapshot, inputs, check)?
        } else {
            PgValidationInputReader::open_in(
                snapshot,
                header.job_id,
                &header.scenario_id,
                &header.comparison_context,
                check,
            )
            .await?
        };
        let saved = directory.bind(original.inputs(), read_at)?;
        check()?;
        meter.check()?;
        Ok(PgValidationSavedInputReader {
            original,
            saved,
            _held: held,
            operation: Mutex::new(()),
            check,
        })
    }
}
impl ValidationSavedInputReader for PgValidationSavedInputReader<'_> {
    fn inputs(&self) -> &VerifiedValidationInputs {
        self.original.inputs()
    }
    fn saved(&self) -> &ValidationSavedInputSource {
        &self.saved
    }
    fn usage(&self) -> Result<ValidationInputUsage> {
        self.original.usage()
    }
    fn check(&self) -> Result<()> {
        self.original.check()
    }
    async fn page(&self, ordinal: usize, reserved: usize) -> Result<ValidationSavedInputPage> {
        let meter = &self.original.snapshot.meter;
        checked(async {
            let _operation = self.operation.lock().await;
            self.check()?;
            let _caller = meter.retain(reserved)?;
            let index = self.saved.inventory.pages.get(ordinal).ok_or_else(|| conflict("validation_saved_input_page"))?;
            let original = self.original.page(ordinal, 0).await?;
            let raw = meter.retain(original.retained_bytes())?;
            meter.preflight(index.body.text_bytes, 3)?;
            meter.charge(index.body.text_bytes, 1)?;
            let text: String = {
                let mut tx = self.original.snapshot.tx.lock().await;
                sqlx::query_scalar("SELECT content::text FROM validation_evaluation_page WHERE job_id=$1 AND source_ordinal=$2 AND ordinal=$3")
                    .bind(self.saved.inventory.header.job_id).bind(self.saved.inventory.header.source_ordinal as i32).bind(ordinal as i32)
                    .fetch_optional(&mut **tx).await?.ok_or_else(|| conflict("validation_saved_input_missing_page"))?
            };
            let page = self.saved.page(original, ordinal, text)?;
            drop(raw);
            meter.preflight(page.retained_bytes(), 1)?;
            self.check()?;
            Ok(page)
        }, meter, self.check).await
    }
    async fn scan(&self, reserved: usize) -> Result<Option<ValidationSavedInputScan>> {
        let meter = &self.original.snapshot.meter;
        checked(async {
            let _operation = self.operation.lock().await;
            self.check()?;
            let _caller = meter.retain(reserved)?;
            let Some(index) = &self.saved.inventory.scan else { return Ok(None) };
            meter.preflight(index.text_bytes, 3)?;
            meter.charge(index.text_bytes, 1)?;
            let text: String = {
                let mut tx = self.original.snapshot.tx.lock().await;
                sqlx::query_scalar("SELECT content::text FROM validation_evaluation_scan WHERE job_id=$1 AND source_ordinal=$2")
                    .bind(self.saved.inventory.header.job_id).bind(self.saved.inventory.header.source_ordinal as i32)
                    .fetch_optional(&mut **tx).await?.ok_or_else(|| conflict("validation_saved_input_missing_scan"))?
            };
            let scan = self.saved.scan(text)?;
            self.check()?;
            Ok(Some(scan))
        }, meter, self.check).await
    }
    async fn close(self) -> Result<ValidationInputUsage> {
        self.original.close().await
    }
}
