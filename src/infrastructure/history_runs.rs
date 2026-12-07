//! Immutable parent registration and bounded reads. Publication uses separate
//! micro-step transactions so a worker never owns a day-long in-memory loop.
use super::facts::PgStore;
use crate::{
    application::{
        error::{AppError, Result},
        history_inputs::{HistorySourceRepository, PreparedHistoryInput, conflict},
        history_runs::*,
        m1_worker::M1JobRepository,
    },
    domain::{
        history_request::HistoryRunRequest,
        history_work::{HistoryChildReceipt, HistoryCursor, HistoryPhase, HistoryWork},
        m1_job::{M1Job, M1Lease},
        policy::content_hash,
        state_inputs::bounded_encoding,
    },
};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::{Row, postgres::PgRow};
use uuid::Uuid;

pub(crate) fn json(value: &impl Serialize) -> Result<serde_json::Value> {
    serde_json::to_value(value).map_err(|_| conflict("history_encoding").into())
}
pub(crate) fn typed<T: DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| conflict("history_encoding").into())
}
pub(crate) fn cursor(row: &PgRow) -> Result<HistoryCursor> {
    let phase = match row.try_get::<String, _>("phase")?.as_str() {
        "episode" => HistoryPhase::Episode,
        "states" => HistoryPhase::States,
        "outcomes" => HistoryPhase::Outcomes,
        "seal" => HistoryPhase::Seal,
        _ => return Err(conflict("history_cursor").into()),
    };
    Ok(HistoryCursor {
        day_index: usize::try_from(row.try_get::<i32, _>("day_index")?)
            .map_err(|_| conflict("history_cursor"))?,
        phase,
        after_key: row.try_get("after_key")?,
        micro_steps: usize::try_from(row.try_get::<i64, _>("micro_steps")?)
            .map_err(|_| conflict("history_cursor"))?,
        trigger_count: usize::try_from(row.try_get::<i64, _>("trigger_count")?)
            .map_err(|_| conflict("history_cursor"))?,
    })
}

pub(crate) fn work_status(row: &PgRow) -> Result<HistoryWorkStatus> {
    let work: HistoryWork = typed(row.try_get("content")?)?;
    if work.content_hash != row.try_get::<String, _>("content_hash")? {
        return Err(conflict("history_work_hash").into());
    }
    let child_id: Option<Uuid> = row.try_get("child_id")?;
    let receipt = row
        .try_get::<Option<String>, _>("result_hash")?
        .map(|result_hash| {
            Ok::<_, AppError>(HistoryChildReceipt {
                child_id: child_id.ok_or_else(|| conflict("history_child_receipt"))?,
                result_hash,
                snapshot_hash: row.try_get("snapshot_hash")?,
                plan_hash: row.try_get("plan_hash")?,
            })
        })
        .transpose()?;
    if let Some(receipt) = &receipt {
        receipt.validate(work.child.kind())?;
    }
    Ok(HistoryWorkStatus {
        work,
        child_id,
        receipt,
    })
}

impl HistoryRepository for PgStore {
    async fn history_next_plan(
        &self,
        id: Uuid,
        cursor: &HistoryCursor,
    ) -> Result<(HistoryCursor, HistoryMutation)> {
        super::history_planning::next(self, id, cursor).await
    }
    async fn history_create_child(&self, id: Uuid, work_key: &str) -> Result<M1Job> {
        super::history_children::create(self, id, work_key).await
    }
    async fn history_confirm_child(
        &self,
        id: Uuid,
        status: &HistoryWorkStatus,
    ) -> Result<HistoryMutation> {
        super::history_children::confirm(self, id, status).await
    }
    async fn create_history_job(&self, request: &HistoryRunRequest) -> Result<M1Job> {
        request.validate()?;
        let business_hash = request.business_hash(crate::BUILD_FINGERPRINT)?;
        let request_hash = content_hash(&(&business_hash, &request.retry))?;
        if let Some(row) =
            sqlx::query("SELECT id,kind,request_hash FROM m1_job WHERE intent_key=$1")
                .bind(&request.intent_key)
                .fetch_optional(&self.pool)
                .await?
        {
            if row.try_get::<String, _>("kind")? != "theme_history"
                || row.try_get::<String, _>("request_hash")? != request_hash
            {
                return Err(conflict("intent_key").into());
            }
            return self.m1_job(row.try_get("id")?).await;
        }
        let input = self.freeze_history_input(request).await?;
        let input_hash = input.content_hash(request)?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) VALUES($1,'theme_history',$2,$3,$4,$5,$6,$7,clock_timestamp()+$8::int*interval '1 second') ON CONFLICT(intent_key) DO NOTHING")
            .bind(Uuid::new_v4()).bind(&request.intent_key).bind(&request_hash).bind(input.input_manifest_id)
            .bind(json(&request.retry)?).bind(crate::BUILD_FINGERPRINT).bind(request.sources.len() as i32)
            .bind(request.retry.total_timeout_seconds as i32).execute(&mut *tx).await?;
        let row =
            sqlx::query("SELECT id,kind,request_hash FROM m1_job WHERE intent_key=$1 FOR UPDATE")
                .bind(&request.intent_key)
                .fetch_one(&mut *tx)
                .await?;
        if row.try_get::<String, _>("kind")? != "theme_history"
            || row.try_get::<String, _>("request_hash")? != request_hash
        {
            return Err(conflict("intent_key").into());
        }
        let id: Uuid = row.try_get("id")?;
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM theme_history_intent WHERE job_id=$1)")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if !exists {
            // A concurrent first registration owns its exact freeze clock and
            // relation inventory; retry never replaces either with a new scan.
            sqlx::query("INSERT INTO theme_history_intent(job_id,business_hash,payload,frozen_input,input_hash) VALUES($1,$2,$3,$4,$5)")
                .bind(id).bind(&business_hash).bind(json(request)?).bind(json(&input)?).bind(input_hash).execute(&mut *tx).await?;
            for (ordinal, day) in input.days.iter().enumerate() {
                sqlx::query("INSERT INTO theme_history_source(job_id,ordinal,evidence_run_id,report_id,as_of,content,content_hash) VALUES($1,$2,$3,$4,$5,$6,$7)")
                    .bind(id).bind(ordinal as i32).bind(day.evidence_run_id).bind(day.report_id).bind(day.as_of)
                    .bind(json(day)?).bind(content_hash(day)?).execute(&mut *tx).await?;
            }
            sqlx::query("INSERT INTO theme_history_progress(job_id) VALUES($1)")
                .bind(id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.m1_job(id).await
    }
    async fn history_request(&self, id: Uuid) -> Result<HistoryRunRequest> {
        let request: HistoryRunRequest = typed(
            sqlx::query_scalar("SELECT payload FROM theme_history_intent WHERE job_id=$1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?
                .ok_or(AppError::NotFound)?,
        )?;
        request.validate()?;
        Ok(request)
    }
    async fn history_input(&self, id: Uuid) -> Result<PreparedHistoryInput> {
        let row = sqlx::query(
            "SELECT payload,frozen_input,input_hash FROM theme_history_intent WHERE job_id=$1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
        let request: HistoryRunRequest = typed(row.try_get("payload")?)?;
        let input: PreparedHistoryInput = typed(row.try_get("frozen_input")?)?;
        if input.content_hash(&request)? != row.try_get::<String, _>("input_hash")? {
            return Err(conflict("history_input_hash").into());
        }
        Ok(input)
    }
    async fn history_cursor(&self, id: Uuid) -> Result<HistoryCursor> {
        let row = sqlx::query("SELECT * FROM theme_history_progress WHERE job_id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?;
        let cursor = cursor(&row)?;
        cursor.validate(&self.history_request(id).await?)?;
        Ok(cursor)
    }
    async fn history_progress(&self, id: Uuid) -> Result<HistoryProgress> {
        // A single read snapshot keeps the job, fine cursor and counts coherent.
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let row=sqlx::query("SELECT p.*,j AS job,i.payload,(SELECT count(*) FROM theme_history_work WHERE parent_id=p.job_id) AS registered_work,(SELECT count(*) FROM theme_history_child_result WHERE parent_id=p.job_id) AS completed_work FROM theme_history_progress p JOIN m1_job j ON j.id=p.job_id JOIN theme_history_intent i ON i.job_id=p.job_id WHERE p.job_id=$1")
            .bind(id).fetch_optional(&mut *tx).await?.ok_or(AppError::NotFound)?;
        // Read JSON explicitly: the PostgreSQL composite is not a serde record.
        let job: M1Job = typed(
            sqlx::query_scalar("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?,
        )?;
        let current = cursor(&row)?;
        current.validate(&typed::<HistoryRunRequest>(row.try_get("payload")?)?)?;
        let result = HistoryProgress {
            job,
            cursor: current,
            waiting_child_id: row.try_get("waiting_child_id")?,
            registered_work: row.try_get::<i64, _>("registered_work")? as usize,
            completed_work: row.try_get::<i64, _>("completed_work")? as usize,
        };
        tx.commit().await?;
        Ok(result)
    }
    async fn history_pending_work(
        &self,
        id: Uuid,
        day: usize,
    ) -> Result<Option<HistoryWorkStatus>> {
        let request = self.history_request(id).await?;
        if day >= request.sources.len() {
            return Err(conflict("history_day_index").into());
        }
        let row=sqlx::query("SELECT w.content,w.content_hash,c.child_id,r.result_hash,r.snapshot_hash,r.plan_hash FROM theme_history_work w LEFT JOIN theme_history_child c USING(parent_id,work_key) LEFT JOIN theme_history_child_result r USING(parent_id,work_key) WHERE w.parent_id=$1 AND w.day_index=$2 AND r.child_id IS NULL ORDER BY w.work_key LIMIT 1")
            .bind(id).bind(day as i32).fetch_optional(&self.pool).await?;
        let result = row.as_ref().map(work_status).transpose()?;
        if let Some(result) = &result {
            result.work.validate(&request, id)?;
        }
        Ok(result)
    }
    async fn history_work(&self, id: Uuid, key: &str) -> Result<HistoryWorkStatus> {
        let row=sqlx::query("SELECT w.content,w.content_hash,c.child_id,r.result_hash,r.snapshot_hash,r.plan_hash FROM theme_history_work w LEFT JOIN theme_history_child c USING(parent_id,work_key) LEFT JOIN theme_history_child_result r USING(parent_id,work_key) WHERE w.parent_id=$1 AND w.work_key=$2")
            .bind(id).bind(key).fetch_optional(&self.pool).await?.ok_or(AppError::NotFound)?;
        let result = work_status(&row)?;
        result.work.validate(&self.history_request(id).await?, id)?;
        Ok(result)
    }
    async fn history_day_plan(&self, id: Uuid, day: usize) -> Result<HistoryDayPlan> {
        if day >= self.history_request(id).await?.sources.len() {
            return Err(conflict("history_day_index").into());
        }
        let row=sqlx::query("SELECT content,content_hash FROM theme_history_day_plan WHERE parent_id=$1 AND day_index=$2")
            .bind(id).bind(day as i32).fetch_optional(&self.pool).await?.ok_or(AppError::NotFound)?;
        let result: HistoryDayPlan = typed(row.try_get("content")?)?;
        if result.day_index != day
            || result.content_hash != row.try_get::<String, _>("content_hash")?
        {
            return Err(conflict("history_day_plan").into());
        }
        result.validate()?;
        Ok(result)
    }
    async fn history_day(&self, id: Uuid, day: usize) -> Result<HistoryDayResult> {
        let request = self.history_request(id).await?;
        if day >= request.sources.len() {
            return Err(conflict("history_day_index").into());
        }
        let row=sqlx::query("SELECT content,content_hash FROM theme_history_day WHERE parent_id=$1 AND day_index=$2")
            .bind(id).bind(day as i32).fetch_optional(&self.pool).await?.ok_or(AppError::NotFound)?;
        let result: HistoryDayResult = typed(row.try_get("content")?)?;
        if result.parent_id != id
            || result.day_index != day
            || result.content_hash != row.try_get::<String, _>("content_hash")?
        {
            return Err(conflict("history_day_result").into());
        }
        bounded_encoding(&result, request.rules.maximum_day_output_bytes)?;
        result.validate()?;
        Ok(result)
    }
    async fn commit_history(
        &self,
        lease: &M1Lease,
        before: &HistoryCursor,
        after: &HistoryCursor,
        mutation: &HistoryMutation,
    ) -> Result<M1Job> {
        super::history_commits::commit(self, lease, before, after, mutation).await
    }
    async fn wait_history(
        &self,
        lease: &M1Lease,
        before: &HistoryCursor,
        child: Uuid,
    ) -> Result<M1Job> {
        super::history_commits::wait(self, lease, before, child).await
    }
}
