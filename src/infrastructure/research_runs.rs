//! First-writer registration over fully verified immutable M1-M3 inputs.
use super::facts::PgStore;
use crate::{
    application::{
        error::{AppError, Result},
        m1_worker::M1JobRepository,
        research_inputs::ResearchSourceRepository,
        research_runs::{ResearchRegistration, ResearchRepository},
        research_samples::prepare_samples,
    },
    domain::{
        m1_job::M1Job, policy::content_hash, research_request::ResearchRunRequest,
        state_inputs::conflict,
    },
};
use serde::Serialize;
use sqlx::Row;
use uuid::Uuid;

fn json(value: &impl Serialize) -> Result<serde_json::Value> {
    serde_json::to_value(value).map_err(|_| conflict("research_encoding").into())
}

impl ResearchRepository for PgStore {
    async fn create_research_job(&self, request: &ResearchRunRequest) -> Result<M1Job> {
        request.validate()?;
        let business_hash = request.business_hash(crate::BUILD_FINGERPRINT)?;
        let request_hash = content_hash(&(&business_hash, &request.retry))?;
        if let Some(row) =
            sqlx::query("SELECT id,kind,request_hash FROM m1_job WHERE intent_key=$1")
                .bind(&request.intent_key)
                .fetch_optional(&self.pool)
                .await?
        {
            if row.try_get::<String, _>("kind")? != "research_experiment"
                || row.try_get::<String, _>("request_hash")? != request_hash
            {
                return Err(conflict("intent_key").into());
            }
            return self.m1_job(row.try_get("id")?).await;
        }
        // Source I/O is independently bounded at 120 seconds. Preparation is
        // complete before obtaining write locks; no source calls inside the write.
        let input = tokio::time::timeout(std::time::Duration::from_secs(300), async {
            let source = self.research_source_index(request).await?;
            let request = request.clone();
            tokio::task::spawn_blocking(move || {
                prepare_samples(&request, source, crate::BUILD_FINGERPRINT)
            })
            .await
            .map_err(|_| conflict("research_preparation_task"))?
        })
        .await
        .map_err(|_| AppError::WorkTimeout)??;
        // Serialize outside the transaction as well: frozen bodies may be large.
        let payload = json(request)?;
        let frozen = json(&input)?;
        let history = &input.source.capabilities.history;
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET LOCAL lock_timeout='3s'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout='5s'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) VALUES($1,'research_experiment',$2,$3,$4,$5,$6,$7,clock_timestamp()+$8::int*interval '1 second') ON CONFLICT(intent_key) DO NOTHING")
            .bind(Uuid::new_v4()).bind(&request.intent_key).bind(&request_hash)
            .bind(input.source.day_sources[0].input_manifest_id).bind(json(&request.retry)?)
            .bind(crate::BUILD_FINGERPRINT).bind((input.preparation.batches.len()+1) as i32)
            .bind(request.retry.total_timeout_seconds as i32).execute(&mut *tx).await?;
        let row =
            sqlx::query("SELECT id,kind,request_hash FROM m1_job WHERE intent_key=$1 FOR UPDATE")
                .bind(&request.intent_key)
                .fetch_one(&mut *tx)
                .await?;
        if row.try_get::<String, _>("kind")? != "research_experiment"
            || row.try_get::<String, _>("request_hash")? != request_hash
        {
            return Err(conflict("intent_key").into());
        }
        let id: Uuid = row.try_get("id")?;
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM research_intent WHERE job_id=$1)")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if !exists {
            // A concurrent winner owns its original input and registration time.
            sqlx::query("INSERT INTO research_intent(job_id,business_hash,payload,frozen_input,input_hash,expected_sources,expected_samples,expected_batches) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
                .bind(id).bind(&business_hash).bind(payload).bind(frozen).bind(&input.content_hash)
                .bind(history.days.len() as i32).bind(input.preparation.samples.len() as i32)
                .bind(input.preparation.batches.len() as i32).execute(&mut *tx).await?;
            // At most 252 compact references. One bounded SQL batch avoids per-day trips.
            let mut insert = sqlx::QueryBuilder::<sqlx::Postgres>::new(
                "INSERT INTO research_source(job_id,ordinal,history_parent_id,history_day,report_id,episode_run_id,as_of,source_hash,day_hash,candidate_hash) ",
            );
            insert.push_values(history.days.iter(), |mut row, day| {
                let candidate = &input.source.candidates[day.ordinal];
                row.push_bind(id)
                    .push_bind(day.ordinal as i32)
                    .push_bind(history.sources[day.history_ordinal].context.parent_id)
                    .push_bind(day.day.day_index as i32)
                    .push_bind(candidate.source.report_id)
                    .push_bind(candidate.source.episode_run_id)
                    .push_bind(day.day.as_of)
                    .push_bind(&day.day.source_hash)
                    .push_bind(&day.day.content_hash)
                    .push_bind(&candidate.original_content_hash);
            });
            insert.build().execute(&mut *tx).await?;
        }
        tx.commit().await?;
        self.m1_job(id).await
    }

    async fn research_registration(&self, id: Uuid) -> Result<ResearchRegistration> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let registration = super::research_registration_reads::read(
            &mut tx,
            id,
            self.comparison_read_meter.as_deref(),
        )
        .await?;
        tx.commit().await?;
        Ok(registration)
    }
}
