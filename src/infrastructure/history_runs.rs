//! Immutable parent registration and bounded reads on unified `job` + `job_unit_receipt`.
use super::{facts::PgStore, m1_jobs};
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
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sqlx::{Row, postgres::PgRow};
use uuid::Uuid;

pub(crate) fn json(value: &impl Serialize) -> Result<serde_json::Value> {
    serde_json::to_value(value).map_err(|_| conflict("history_encoding").into())
}
pub(crate) fn typed<T: DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| conflict("history_encoding").into())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct HistoryProgressState {
    pub cursor: HistoryCursor,
    pub waiting_child_id: Option<Uuid>,
    pub next_seq: i32,
    #[serde(default)]
    pub active_started_at: Option<chrono::DateTime<chrono::Utc>>,
}

impl Default for HistoryProgressState {
    fn default() -> Self {
        Self {
            cursor: HistoryCursor {
                day_index: 0,
                phase: HistoryPhase::Episode,
                after_key: None,
                micro_steps: 0,
                trigger_count: 0,
            },
            waiting_child_id: None,
            next_seq: 0,
            active_started_at: None,
        }
    }
}

pub(crate) fn decode_progress(value: Option<serde_json::Value>) -> Result<HistoryProgressState> {
    match value {
        Some(v) => typed(v),
        None => Ok(HistoryProgressState::default()),
    }
}

pub(crate) fn work_status(row: &PgRow) -> Result<HistoryWorkStatus> {
    let work: HistoryWork = typed(row.try_get("content")?)?;
    if work.content_hash != row.try_get::<String, _>("content_hash")? {
        return Err(conflict("history_work_hash").into());
    }
    let child_id: Option<Uuid> = row.try_get("child_id")?;
    let receipt: Option<HistoryChildReceipt> = row
        .try_get::<Option<serde_json::Value>, _>("receipt_content")?
        .map(typed)
        .transpose()?;
    if let Some(receipt) = &receipt {
        if child_id != Some(receipt.child_id) {
            return Err(conflict("history_child_receipt").into());
        }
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
        if let Some(row) = sqlx::query("SELECT id,kind,request_hash FROM job WHERE intent_key=$1")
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
        let source_hashes: Vec<String> = input
            .days
            .iter()
            .map(content_hash)
            .collect::<crate::domain::error::Result<_>>()?;
        let payload = serde_json::json!({
            "request": request,
            "frozen_input": input,
            "input_hash": input_hash,
            "source_hashes": source_hashes,
        });
        let progress = HistoryProgressState::default();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO job(
                id,kind,intent_key,request_hash,business_hash,request_payload,
                manifest_id,retry,build_fingerprint,total_units,progress_state,deadline_at
             ) VALUES($1,'theme_history',$2,$3,$4,$5,$6,$7,$8,$9,$10,clock_timestamp()+$11::int*interval '1 second')
             ON CONFLICT(intent_key) DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(&request.intent_key)
        .bind(&request_hash)
        .bind(&business_hash)
        .bind(&payload)
        .bind(input.input_manifest_id)
        .bind(json(&request.retry)?)
        .bind(crate::BUILD_FINGERPRINT)
        .bind(request.sources.len() as i32)
        .bind(json(&progress)?)
        .bind(request.retry.total_timeout_seconds as i32)
        .execute(&mut *tx)
        .await?;
        let row =
            sqlx::query("SELECT id,kind,request_hash FROM job WHERE intent_key=$1 FOR UPDATE")
                .bind(&request.intent_key)
                .fetch_one(&mut *tx)
                .await?;
        if row.try_get::<String, _>("kind")? != "theme_history"
            || row.try_get::<String, _>("request_hash")? != request_hash
        {
            return Err(conflict("intent_key").into());
        }
        let id: Uuid = row.try_get("id")?;
        tx.commit().await?;
        self.m1_job(id).await
    }
    async fn history_request(&self, id: Uuid) -> Result<HistoryRunRequest> {
        let request: HistoryRunRequest = typed(
            sqlx::query_scalar(
                "SELECT request_payload->'request' FROM job WHERE id=$1 AND kind='theme_history'",
            )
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
            "SELECT request_payload->'request' AS payload,
                    request_payload->'frozen_input' AS frozen_input,
                    request_payload->>'input_hash' AS input_hash
             FROM job WHERE id=$1 AND kind='theme_history'",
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
        let state: Option<serde_json::Value> = sqlx::query_scalar(
            "SELECT progress_state FROM job WHERE id=$1 AND kind='theme_history'",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
        let progress = decode_progress(state)?;
        progress.cursor.validate(&self.history_request(id).await?)?;
        Ok(progress.cursor)
    }
    async fn history_progress(&self, id: Uuid) -> Result<HistoryProgress> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let row = sqlx::query(
            "SELECT j.*,
                    (SELECT count(*) FROM job_unit_receipt WHERE job_id=j.id AND unit_kind='history_work') AS registered_work,
                    (SELECT count(*) FROM job_unit_receipt WHERE job_id=j.id AND unit_kind='history_result') AS completed_work
             FROM job j WHERE j.id=$1 AND j.kind='theme_history'",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
        let payload: serde_json::Value = row.try_get("request_payload")?;
        let progress = decode_progress(row.try_get("progress_state")?)?;
        let registered_work = row.try_get::<i64, _>("registered_work")? as usize;
        let completed_work = row.try_get::<i64, _>("completed_work")? as usize;
        let job = m1_jobs::decode(row)?;
        let req: HistoryRunRequest = typed(payload["request"].clone())?;
        progress.cursor.validate(&req)?;
        tx.commit().await?;
        Ok(HistoryProgress {
            job,
            cursor: progress.cursor,
            waiting_child_id: progress.waiting_child_id,
            registered_work,
            completed_work,
        })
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
        let row = sqlx::query(
            "SELECT w.content,w.content_hash,c.child_job_id AS child_id,r.content AS receipt_content
             FROM job_unit_receipt w
             LEFT JOIN job_unit_receipt c
               ON c.job_id=w.job_id AND c.unit_kind='history_child' AND c.step_key=w.step_key
             LEFT JOIN job_unit_receipt r
               ON r.job_id=w.job_id AND r.unit_kind='history_result' AND r.step_key=w.step_key
             WHERE w.job_id=$1 AND w.unit_kind='history_work'
               AND (w.content->>'day_index')::int=$2 AND r.step_key IS NULL
             ORDER BY w.step_key LIMIT 1",
        )
        .bind(id)
        .bind(day as i32)
        .fetch_optional(&self.pool)
        .await?;
        let result = row.as_ref().map(work_status).transpose()?;
        if let Some(result) = &result {
            result.work.validate(&request, id)?;
        }
        Ok(result)
    }
    async fn history_work(&self, id: Uuid, key: &str) -> Result<HistoryWorkStatus> {
        let row = sqlx::query(
            "SELECT w.content,w.content_hash,c.child_job_id AS child_id,r.content AS receipt_content
             FROM job_unit_receipt w
             LEFT JOIN job_unit_receipt c
               ON c.job_id=w.job_id AND c.unit_kind='history_child' AND c.step_key=w.step_key
             LEFT JOIN job_unit_receipt r
               ON r.job_id=w.job_id AND r.unit_kind='history_result' AND r.step_key=w.step_key
             WHERE w.job_id=$1 AND w.unit_kind='history_work' AND w.step_key=$2",
        )
        .bind(id)
        .bind(key)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
        let result = work_status(&row)?;
        result.work.validate(&self.history_request(id).await?, id)?;
        Ok(result)
    }
    async fn history_day_plan(&self, id: Uuid, day: usize) -> Result<HistoryDayPlan> {
        if day >= self.history_request(id).await?.sources.len() {
            return Err(conflict("history_day_index").into());
        }
        let row = sqlx::query(
            "SELECT content,content_hash FROM job_unit_receipt
             WHERE job_id=$1 AND unit_kind='history_day_plan' AND ordinal=$2",
        )
        .bind(id)
        .bind(day as i32)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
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
        let row = sqlx::query(
            "SELECT content,content_hash FROM job_unit_receipt
             WHERE job_id=$1 AND unit_kind='history_day' AND ordinal=$2",
        )
        .bind(id)
        .bind(day as i32)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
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
