use super::{
    comparison_feature_range::read_range, comparison_registration_encoding::EncodedComparison,
    comparison_registration_reads, facts::PgStore, research_batch_reads::limits,
};
use crate::{
    application::{
        comparison_frozen_inputs::PreparedComparison,
        comparison_request::ComparisonRequest,
        comparison_runs::{ComparisonInputPage, ComparisonRegistration, ComparisonRepository},
        error::{AppError, Result},
        m1_worker::M1JobRepository,
    },
    domain::{m1_job::M1Job, policy::content_hash, state_inputs::conflict},
};
use sqlx::Row;
use std::time::{Duration, Instant};
use uuid::Uuid;

impl ComparisonRepository for PgStore {
    async fn create_comparison_job(&self, request: &ComparisonRequest) -> Result<M1Job> {
        request.validate()?;
        let timeout = Duration::from_secs(request.retry.unit_timeout_seconds.into());
        tokio::time::timeout(timeout, create(self, request, Instant::now() + timeout))
            .await
            .map_err(|_| AppError::WorkTimeout)?
    }
    async fn comparison_registration(&self, id: Uuid) -> Result<ComparisonRegistration> {
        tokio::time::timeout(
            Duration::from_secs(300),
            comparison_registration_reads::registration(self, id),
        )
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
    async fn comparison_input_page(
        &self,
        registration: &ComparisonRegistration,
        ordinal: usize,
    ) -> Result<ComparisonInputPage> {
        self.comparison_input_page_reserved(registration, ordinal, 0)
            .await
    }
    async fn comparison_input_page_reserved(
        &self,
        registration: &ComparisonRegistration,
        ordinal: usize,
        reserved_bytes: usize,
    ) -> Result<ComparisonInputPage> {
        tokio::time::timeout(
            Duration::from_secs(300),
            comparison_registration_reads::page(self, registration, ordinal, reserved_bytes),
        )
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}

async fn create(store: &PgStore, request: &ComparisonRequest, deadline: Instant) -> Result<M1Job> {
    let business_hash = request.business_hash(crate::BUILD_FINGERPRINT)?;
    let request_hash = content_hash(&(&business_hash, &request.retry))?;
    if let Some(row) = sqlx::query("SELECT id,kind,request_hash FROM m1_job WHERE intent_key=$1")
        .bind(&request.intent_key)
        .fetch_optional(&store.pool)
        .await?
    {
        if row.try_get::<String, _>("kind")? != "research_comparison"
            || row.try_get::<String, _>("request_hash")? != request_hash
        {
            return Err(conflict("intent_key").into());
        }
        let id = row.try_get("id")?;
        store.comparison_registration(id).await?;
        return store.m1_job(id).await;
    }
    let (view, range) = read_range(store, request).await?;
    let owned_request = request.clone();
    let encoded = tokio::task::spawn_blocking(move || {
        let check = || {
            if Instant::now() < deadline {
                Ok(())
            } else {
                Err(AppError::WorkTimeout)
            }
        };
        let prepared = PreparedComparison::new(
            &owned_request,
            view,
            range,
            crate::BUILD_FINGERPRINT,
            &check,
        )?;
        EncodedComparison::new(&owned_request, prepared, &check)
    })
    .await
    .map_err(|_| conflict("comparison_preparation_task"))??;
    let mut tx = store.pool.begin().await?;
    limits(&mut tx).await?;
    let inserted: Option<Uuid> = sqlx::query_scalar("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) SELECT $1,'research_comparison',$2,$3,manifest_id,$5::text::jsonb,$6,$7,clock_timestamp()+$8::int*interval '1 second' FROM m1_job WHERE id=$4 ON CONFLICT(intent_key) DO NOTHING RETURNING id")
        .bind(Uuid::new_v4()).bind(&request.intent_key).bind(&request_hash).bind(request.original.job_id)
        .bind(serde_json::to_string(&request.retry).map_err(|_|conflict("comparison_retry"))?)
        .bind(crate::BUILD_FINGERPRINT).bind(encoded.units as i32).bind(request.retry.total_timeout_seconds as i32)
        .fetch_optional(&mut *tx).await?;
    let row = sqlx::query("SELECT id,kind,request_hash FROM m1_job WHERE intent_key=$1 FOR UPDATE")
        .bind(&request.intent_key)
        .fetch_one(&mut *tx)
        .await?;
    if row.try_get::<String, _>("kind")? != "research_comparison"
        || row.try_get::<String, _>("request_hash")? != request_hash
    {
        return Err(conflict("intent_key").into());
    }
    let id: Uuid = row.try_get("id")?;
    if inserted == Some(id) {
        sqlx::query("INSERT INTO comparison_intent(job_id,original_job_id,original_result_hash,business_hash,payload,header,header_hash,header_bytes,frozen_bytes,expected_samples,expected_pages) VALUES($1,$2,$3,$4,$5::text::jsonb,$6::text::jsonb,$7,$8,$9,$10,$11)")
            .bind(id).bind(request.original.job_id).bind(&request.original.result_hash).bind(&business_hash)
            .bind(&encoded.payload).bind(&encoded.header).bind(&encoded.header_hash).bind(encoded.header.len() as i32)
            .bind(encoded.frozen_bytes as i32).bind(encoded.samples as i32).bind(encoded.pages.len() as i32)
            .execute(&mut *tx).await?;
        for chunk in encoded.pages.chunks(8) {
            let mut insert = sqlx::QueryBuilder::<sqlx::Postgres>::new(
                "INSERT INTO comparison_input(job_id,ordinal,original_job_id,first_sample,sample_count,original_page_hash,content_hash,canonical_bytes,content) ",
            );
            insert.push_values(chunk, |mut row, p| {
                row.push_bind(id)
                    .push_bind(p.ordinal as i32)
                    .push_bind(request.original.job_id)
                    .push_bind((p.ordinal * 128) as i32)
                    .push_bind(p.samples as i32)
                    .push_bind(&p.original_hash)
                    .push_bind(&p.hash)
                    .push_bind(p.body.len() as i32)
                    .push_bind(&p.body)
                    .push_unseparated("::text::jsonb");
            });
            insert.build().execute(&mut *tx).await?;
        }
    } else {
        let root: Option<String> =
            sqlx::query_scalar("SELECT header_hash FROM comparison_intent WHERE job_id=$1")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?;
        if root.as_deref() != Some(&encoded.header_hash) {
            return Err(conflict("comparison_registration_root").into());
        }
    }
    tx.commit().await?;
    store.m1_job(id).await
}
