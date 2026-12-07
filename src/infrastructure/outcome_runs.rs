//! Immutable intent registration, resumable windows and lease-fenced publication.
use super::facts::PgStore;
use crate::{
    application::{
        error::{AppError, Result},
        m1_worker::M1JobRepository,
        outcome_inputs::{OutcomeSourceRepository, PreparedOutcomeInput},
        outcome_runs::{OutcomeRepository, OutcomeRun},
    },
    domain::{
        m1_job::M1Job, outcome_plan::conflict, outcome_request::OutcomeRunRequest,
        outcome_result::OutcomeResult, policy::content_hash,
    },
};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

fn json(value: &impl Serialize) -> Result<serde_json::Value> {
    serde_json::to_value(value).map_err(|_| conflict("outcome_encoding").into())
}
fn typed<T: DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| conflict("outcome_encoding").into())
}
fn label(value: &impl Serialize) -> Result<String> {
    json(value)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| conflict("outcome_label").into())
}
fn chain_error(error: sqlx::Error) -> AppError {
    if error
        .as_database_error()
        .is_some_and(|error| error.code().as_deref() == Some("23505"))
    {
        conflict("outcome_version_chain").into()
    } else {
        error.into()
    }
}

struct CancelValidation(std::sync::Arc<std::sync::atomic::AtomicBool>);
impl Drop for CancelValidation {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

impl OutcomeRepository for PgStore {
    async fn create_outcome_job(&self, request: &OutcomeRunRequest) -> Result<M1Job> {
        request.validate()?;
        let business_hash = request.business_hash(crate::BUILD_FINGERPRINT)?;
        let request_hash = content_hash(&(&business_hash, &request.retry))?;
        if let Some(row) = sqlx::query("SELECT id,kind,request_hash FROM job WHERE intent_key=$1")
            .bind(&request.intent_key)
            .fetch_optional(&self.pool)
            .await?
        {
            if row.try_get::<String, _>("kind")? != "theme_outcomes"
                || row.try_get::<String, _>("request_hash")? != request_hash
            {
                return Err(conflict("intent_key").into());
            }
            return self.m1_job(row.try_get("id")?).await;
        }
        let input = tokio::time::timeout(
            std::time::Duration::from_secs(300),
            self.freeze_outcome_input(request),
        )
        .await
        .map_err(|_| AppError::WorkTimeout)??;
        let frozen_hash = input.content_hash(request)?;
        let plan = &input.data.input.plan;
        let payload = serde_json::json!({
            "request": request,
            "frozen_input": input,
            "input_hash": frozen_hash,
            "plan_hash": plan.content_hash,
            "sources": input.sources,
        });
        let mut tx = self.pool.begin().await?;
        let chain_taken: bool = if let Some(prev) = &request.previous {
            sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM outcome_run WHERE previous_run_id=$1 AND sealed)",
            )
            .bind(prev.run_id)
            .fetch_one(&mut *tx)
            .await?
        } else {
            sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM outcome_run WHERE plan_hash=$1 AND previous_run_id IS NULL AND sealed)",
            )
            .bind(&plan.content_hash)
            .fetch_one(&mut *tx)
            .await?
        };
        if chain_taken {
            return Err(conflict("outcome_version_chain").into());
        }
        sqlx::query(
            "INSERT INTO job(
                id,kind,intent_key,request_hash,business_hash,request_payload,
                manifest_id,retry,build_fingerprint,total_units,deadline_at
             ) VALUES($1,'theme_outcomes',$2,$3,$4,$5,$6,$7,$8,1,clock_timestamp()+$9::int*interval '1 second')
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
        .bind(request.retry.total_timeout_seconds as i32)
        .execute(&mut *tx)
        .await?;
        let row =
            sqlx::query("SELECT id,kind,request_hash FROM job WHERE intent_key=$1 FOR UPDATE")
                .bind(&request.intent_key)
                .fetch_one(&mut *tx)
                .await?;
        if row.try_get::<String, _>("kind")? != "theme_outcomes"
            || row.try_get::<String, _>("request_hash")? != request_hash
        {
            return Err(conflict("intent_key").into());
        }
        let id: Uuid = row.try_get("id")?;
        tx.commit().await?;
        self.m1_job(id).await
    }
    async fn outcome_request(&self, id: Uuid) -> Result<OutcomeRunRequest> {
        let request: OutcomeRunRequest = typed(
            sqlx::query_scalar(
                "SELECT request_payload->'request' FROM job WHERE id=$1 AND kind='theme_outcomes'",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?,
        )?;
        request.validate()?;
        Ok(request)
    }
    async fn outcome_input(&self, id: Uuid) -> Result<PreparedOutcomeInput> {
        let size: i64 = sqlx::query_scalar(
            "SELECT octet_length((request_payload->'frozen_input')::text)::bigint
             FROM job WHERE id=$1 AND kind='theme_outcomes'",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
        if size > 256 * 1024 * 1024 {
            return Err(conflict("outcome_frozen_size").into());
        }
        let row = sqlx::query(
            "SELECT request_payload->'request' AS payload,
                    request_payload->'frozen_input' AS frozen_input,
                    request_payload->>'input_hash' AS input_hash
             FROM job WHERE id=$1 AND kind='theme_outcomes'",
        )
        .bind(id)
        .fetch_one(&self.pool)
        .await?;
        let request: OutcomeRunRequest = typed(row.try_get("payload")?)?;
        let input: PreparedOutcomeInput = typed(row.try_get("frozen_input")?)?;
        if input.content_hash(&request)? != row.try_get::<String, _>("input_hash")? {
            return Err(conflict("outcome_frozen_input").into());
        }
        Ok(input)
    }
    async fn outcome_run(&self, id: Uuid) -> Result<OutcomeRun> {
        let row = sqlx::query(
            "SELECT id,plan_hash,episode_id,mode,provenance,source_as_of,evaluation_as_of,
                    visible_from,correction_floor,previous_run_id,revision_kind,build_fingerprint,
                    rule_version,rule_hash,input_hash,frozen_input_hash,prepared_hash,
                    expected_windows,content_hash,sealed
             FROM outcome_run WHERE id=$1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
        Ok(OutcomeRun {
            id,
            plan_hash: row.try_get("plan_hash")?,
            episode_id: row.try_get("episode_id")?,
            mode: typed(json(&row.try_get::<String, _>("mode")?)?)?,
            provenance: typed(json(&row.try_get::<String, _>("provenance")?)?)?,
            source_as_of: row.try_get("source_as_of")?,
            evaluation_as_of: row.try_get("evaluation_as_of")?,
            visible_from: row.try_get("visible_from")?,
            correction_floor: row.try_get("correction_floor")?,
            previous_run_id: row.try_get("previous_run_id")?,
            revision_kind: typed(json(&row.try_get::<String, _>("revision_kind")?)?)?,
            build_fingerprint: row.try_get("build_fingerprint")?,
            rule_version: row.try_get("rule_version")?,
            rule_hash: row.try_get("rule_hash")?,
            input_hash: row.try_get("input_hash")?,
            frozen_input_hash: row.try_get("frozen_input_hash")?,
            prepared_hash: row.try_get("prepared_hash")?,
            windows: usize::try_from(row.try_get::<i32, _>("expected_windows")?)
                .map_err(|_| conflict("outcome_windows"))?,
            content_hash: row.try_get("content_hash")?,
            sealed: row.try_get("sealed")?,
        })
    }
    async fn outcome_result(&self, id: Uuid) -> Result<OutcomeResult> {
        let size: Option<i64> = sqlx::query_scalar(
            "SELECT octet_length(result::text)::bigint FROM outcome_run WHERE id=$1 AND sealed",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
        if size.is_none_or(|bytes| bytes > 128 * 1024 * 1024) {
            return Err(conflict("outcome_result_size").into());
        }
        let row = sqlx::query(
            "SELECT result,content_hash,input_hash FROM outcome_run WHERE id=$1 AND sealed",
        )
        .bind(id)
        .fetch_one(&self.pool)
        .await?;
        let output: OutcomeResult = typed(row.try_get("result")?)?;
        if output.content_hash != row.try_get::<String, _>("content_hash")?
            || output.input_hash != row.try_get::<String, _>("input_hash")?
            || output.content_hash != output.fingerprint()?
        {
            return Err(conflict("outcome_result_hash").into());
        }
        Ok(output)
    }
    async fn stage_outcome(
        &self,
        id: Uuid,
        input: &PreparedOutcomeInput,
        output: &OutcomeResult,
    ) -> Result<()> {
        let request = self.outcome_request(id).await?;
        let cancelled = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let _cancel_on_drop = CancelValidation(cancelled.clone());
        let (checked_input, checked_output) = (input.clone(), output.clone());
        let frozen_hash = tokio::task::spawn_blocking(move || {
            let mut check = || {
                if cancelled.load(std::sync::atomic::Ordering::Relaxed) {
                    Err(crate::domain::error::DomainError::new(
                        "cancelled",
                        "outcome_validation",
                        "outcome validation cancelled",
                    ))
                } else {
                    Ok(())
                }
            };
            check()?;
            let hash = checked_input.content_hash(&request)?;
            checked_output.validate_for_cancellable(
                &checked_input.data,
                &checked_input.version,
                &request.rules,
                &mut check,
            )?;
            Ok::<_, crate::domain::error::DomainError>(hash)
        })
        .await
        .map_err(|_| conflict("outcome_validation"))??;
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO outcome_run(
                id,plan_hash,episode_run_id,episode_id,snapshot_id,mode,provenance,
                source_as_of,evaluation_as_of,visible_from,correction_floor,previous_run_id,
                revision_kind,build_fingerprint,rule_version,rule_hash,input_hash,
                frozen_input_hash,prepared_hash,expected_windows,plan,sources
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18,$19,4,$20,$21)
             ON CONFLICT(id) DO NOTHING",
        )
        .bind(id)
        .bind(&output.plan.content_hash)
        .bind(output.plan.candidate.episode_run_id)
        .bind(&output.plan.candidate.episode_id)
        .bind(&output.plan.candidate.snapshot_id)
        .bind(label(&output.plan.candidate.mode)?)
        .bind(label(&output.plan.candidate.provenance)?)
        .bind(input.source_as_of)
        .bind(output.evaluation_as_of)
        .bind(output.version.visible_from)
        .bind(output.version.knowledge_floor())
        .bind(output.version.previous.as_ref().map(|p| p.run_id))
        .bind(label(&output.version.kind)?)
        .bind(&input.build_fingerprint)
        .bind(&output.rule_version)
        .bind(&output.rule_hash)
        .bind(&output.input_hash)
        .bind(&frozen_hash)
        .bind(&output.content_hash)
        .bind(json(&output.plan)?)
        .bind(json(&input.sources)?)
        .execute(&mut *tx)
        .await
        .map_err(chain_error)?;
        let row = sqlx::query(
            "SELECT prepared_hash,frozen_input_hash,sealed FROM outcome_run WHERE id=$1 FOR UPDATE",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        if row.try_get::<String, _>("prepared_hash")? != output.content_hash
            || row.try_get::<String, _>("frozen_input_hash")? != frozen_hash
        {
            return Err(conflict("outcome_staged_run").into());
        }
        let sealed: bool = row.try_get("sealed")?;
        tx.commit().await?;
        if sealed {
            return Ok(());
        }
        for (ordinal, window) in output.returns.windows.iter().enumerate() {
            let hash = content_hash(window)?;
            let maturity = label(&window.clock.status)?;
            let available_at = window
                .excess_return
                .outcome_available_at
                .or(window.total_return.endpoint_return.outcome_available_at)
                .or(window.analysis_price.endpoint_return.outcome_available_at);
            let research_eligible = output.plan.candidate.mode
                != crate::domain::time::Mode::Exploratory
                && window.excess_return.status
                    == crate::domain::outcome_measure::OutcomeStatus::Observed
                && window.excess_return.outcome_available_at.is_some();
            let mut tx = self.pool.begin().await?;
            sqlx::query(
                "INSERT INTO outcome_window(
                    run_id,ordinal,horizon,maturity_status,outcome_available_at,research_eligible,content,content_hash
                 ) VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(ordinal as i32)
            .bind(window.clock.horizon as i32)
            .bind(&maturity)
            .bind(available_at)
            .bind(research_eligible)
            .bind(json(window)?)
            .bind(&hash)
            .execute(&mut *tx)
            .await?;
            let row = sqlx::query(
                "SELECT content,content_hash FROM outcome_window WHERE run_id=$1 AND ordinal=$2",
            )
            .bind(id)
            .bind(ordinal as i32)
            .fetch_one(&mut *tx)
            .await?;
            if row.try_get::<String, _>("content_hash")? != hash
                || row.try_get::<serde_json::Value, _>("content")? != json(window)?
            {
                return Err(conflict("outcome_staged_window").into());
            }
            tx.commit().await?;
        }
        Ok(())
    }
}

pub(super) async fn seal_outcome_tx(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    output: &OutcomeResult,
) -> Result<()> {
    let row = sqlx::query(
        "SELECT prepared_hash,input_hash,sealed FROM outcome_run WHERE id=$1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AppError::NotFound)?;
    if row.try_get::<String, _>("prepared_hash")? != output.content_hash
        || row.try_get::<String, _>("input_hash")? != output.input_hash
        || output.fingerprint()? != output.content_hash
    {
        return Err(conflict("outcome_commit_hash").into());
    }
    let staged: Vec<(i32, String)> = sqlx::query_as(
        "SELECT ordinal,content_hash FROM outcome_window WHERE run_id=$1 ORDER BY ordinal",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    let expected: Vec<(i32, String)> = output
        .returns
        .windows
        .iter()
        .enumerate()
        .map(|(i, w)| Ok((i as i32, content_hash(w)?)))
        .collect::<crate::domain::error::Result<_>>()?;
    if staged != expected {
        return Err(conflict("outcome_incomplete_output").into());
    }
    if !row.try_get::<bool, _>("sealed")? {
        sqlx::query(
            "UPDATE outcome_run SET sealed=true,result=$2,content_hash=$3 WHERE id=$1 AND NOT sealed",
        )
        .bind(id)
        .bind(json(output)?)
        .bind(&output.content_hash)
        .execute(&mut **tx)
        .await
        .map_err(chain_error)?;
    }
    Ok(())
}
