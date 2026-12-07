//! Restore one complete Calibration using the already-open original read-only RR.
use super::*;
use crate::{
    application::{
        validation_calibration_document::ValidationCalibrationDocument,
        validation_calibration_restoration::{
            StoredValidationCalibration, ValidationCalibrationPublication,
        },
        validation_statistics_registration::ValidationStatisticsRegistration,
    },
    infrastructure::validation_calibration_writes::sql,
};
use sqlx::Row;

const MEASURE: &str = "SELECT c.content_hash,c.canonical_bytes,octet_length(c.content::text) AS body_bytes,
 j.generation AS current_generation,
 octet_length((to_jsonb(c)-'content')::text)::bigint
 +coalesce(octet_length(to_jsonb(r)::text),0)
 +(SELECT coalesce(sum(octet_length(to_jsonb(p)::text)),0)::bigint FROM validation_calibration_page p
   WHERE p.job_id=c.job_id AND p.source_ordinal=c.source_ordinal AND p.component=c.component) AS metadata_bytes
 FROM validation_calibration c JOIN m1_job j ON j.id=c.job_id
 LEFT JOIN validation_statistics_receipt r ON r.job_id=c.job_id AND r.ordinal=c.unit_ordinal
 WHERE c.job_id=$1 AND c.source_ordinal=$2 AND c.unit_ordinal=$3";

fn count(n: i64) -> Result<usize> {
    usize::try_from(n).map_err(|_| conflict("validation_calibration_read_count").into())
}
impl PgValidationSavedInputReader<'_> {
    pub(in crate::infrastructure) async fn read_calibration(
        &self,
        statistics: &ValidationStatisticsRegistration,
        unit: usize,
        reserved: usize,
    ) -> Result<StoredValidationCalibration> {
        let meter = &self.original.snapshot.meter;
        checked(async {
            let _operation = self.operation.lock().await;
            self.check()?;
            let _caller = meter.retain(reserved)?;
            let header = &self.saved.inventory.header;
            if statistics.protocol_id() != header.job_id || unit >= statistics.unit_count() {
                return Err(conflict("validation_calibration_read_scope").into());
            }
            let receipt = statistics.receipts().get(unit)
                .ok_or_else(|| conflict("validation_calibration_missing_receipt"))?;
            let source = header.source_ordinal as i32;
            let ordinal = i32::try_from(unit).map_err(|_| conflict("validation_calibration_read_unit"))?;
            let metadata = {
                let mut tx = self.original.snapshot.tx.lock().await;
                sqlx::query(MEASURE).bind(header.job_id).bind(source).bind(ordinal)
                    .fetch_optional(&mut **tx).await?
                    .ok_or_else(|| conflict("validation_calibration_missing_body"))?
            };
            meter.charge(256,1)?;
            let bytes=count(i64::from(metadata.try_get::<i32,_>("body_bytes")?))?;
            let canonical=count(i64::from(metadata.try_get::<i32,_>("canonical_bytes")?))?;
            let metadata_bytes=count(metadata.try_get("metadata_bytes")?)?;
            let root: String=metadata.try_get("content_hash")?;
            if receipt.ordinal()!=unit || receipt.result_hash()!=root {
                return Err(conflict("validation_calibration_original_receipt").into());
            }
            meter.preflight(bytes,3)?;
            meter.charge(bytes,1)?;
            let text:String={
                let mut tx=self.original.snapshot.tx.lock().await;
                sqlx::query_scalar("SELECT content::text FROM validation_calibration WHERE job_id=$1 AND source_ordinal=$2 AND unit_ordinal=$3")
                    .bind(header.job_id).bind(source).bind(ordinal).fetch_one(&mut **tx).await?
            };
            if text.len()!=bytes { return Err(conflict("validation_calibration_read_length").into()); }
            // Reuse the writer's complete original-input and stored-unit invariants; reads
            // execute no owner/writing functions. Every query uses this same physical RR.
            let (original,existing)={
                let mut tx=self.original.snapshot.tx.lock().await;
                let original=sqlx::query(sql::INPUT).bind(header.job_id).bind(source).bind(&text)
                    .fetch_optional(&mut **tx).await?.ok_or_else(|| conflict("validation_calibration_original_input"))?;
                let existing=sqlx::query(sql::EXISTING).bind(header.job_id).bind(source).bind(ordinal)
                    .bind(&text).bind(canonical as i32).bind(metadata.try_get::<i64,_>("current_generation")?)
                    .fetch_optional(&mut **tx).await?.ok_or_else(|| conflict("validation_calibration_missing_body"))?;
                (original,existing)
            };
            let input_bytes=count(original.try_get("metadata_bytes")?)?;
            meter.charge(metadata_bytes,1)?;
            meter.charge(input_bytes,1)?;
            if original.try_get::<Option<bool>,_>("matches")?!=Some(true)
                || existing.try_get::<Option<bool>,_>("matches")?!=Some(true)
                || existing.try_get::<String,_>("content_hash")?!=root
                || count(existing.try_get("body_bytes")?)?!=bytes
            { return Err(conflict("validation_calibration_physical_binding").into()); }
            let generation:i64=existing.try_get("generation")?;
            let saved_at:DateTime<Utc>=existing.try_get("saved_at")?;
            let committed_at:DateTime<Utc>=existing.try_get("committed_at")?;
            if generation!=receipt.generation() || committed_at!=receipt.committed_at()
                || saved_at>committed_at || committed_at>statistics.read_at()
            { return Err(conflict("validation_calibration_original_clock").into()); }
            let verify=||{self.check()?;meter.charge(0,1)};
            let document=ValidationCalibrationDocument::decode(text,&root,canonical,meter.reserved()+4096,&verify)?;
            let result=StoredValidationCalibration {
                document,
                publication:ValidationCalibrationPublication {
                    protocol_id:header.job_id,source_index:header.source_ordinal,unit_ordinal:unit,
                    content_hash:root,generation,saved_at,committed_at,
                },
            };
            meter.preflight(result.retained_bytes(),1)?;
            self.check()?;
            Ok(result)
        },meter,self.check).await
    }
}
