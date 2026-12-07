//! Immutable state intents, resumable staging and publication fenced by the job lease.
use super::facts::PgStore;
use crate::{
    application::{
        error::{AppError, Result},
        m1_worker::M1JobRepository,
        state_inputs::{PreparedStateInput, StateSourceRepository},
        state_runs::{StateRepository, StateRun},
    },
    domain::{
        m1_job::M1Job, policy::content_hash, state_inputs::conflict,
        state_request::StateRunRequest, state_tracking::StateResult,
    },
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

fn json(value: &impl Serialize) -> Result<serde_json::Value> {
    serde_json::to_value(value).map_err(|_| conflict("state_encoding").into())
}
fn typed<T: DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| conflict("state_encoding").into())
}
fn label(value: &impl Serialize) -> Result<String> {
    json(value)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| conflict("state_label").into())
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StoredStateSource {
    pub ordinal: usize,
    pub episode_run_id: Uuid,
    pub report_id: Uuid,
    pub member_run_id: Option<Uuid>,
    pub as_of: DateTime<Utc>,
    pub episode_hash: String,
    pub report_hash: String,
    pub member_hash: Option<String>,
}

impl StateRepository for PgStore {
    async fn create_state_job(&self, request: &StateRunRequest) -> Result<M1Job> {
        request.validate()?;
        let business_hash = request.business_hash(crate::BUILD_FINGERPRINT)?;
        let request_hash = content_hash(&(&business_hash, &request.retry))?;
        if let Some(row) = sqlx::query("SELECT id,kind,request_hash FROM job WHERE intent_key=$1")
            .bind(&request.intent_key)
            .fetch_optional(&self.pool)
            .await?
        {
            if row.try_get::<String, _>("kind")? != "theme_states"
                || row.try_get::<String, _>("request_hash")? != request_hash
            {
                return Err(conflict("intent_key").into());
            }
            return self.m1_job(row.try_get("id")?).await;
        }
        let input = tokio::time::timeout(
            std::time::Duration::from_secs(300),
            self.freeze_state_input(request),
        )
        .await
        .map_err(|_| AppError::WorkTimeout)??;
        let input_hash = input.content_hash(request)?;
        let sources: Vec<StoredStateSource> = input
            .input
            .days
            .iter()
            .zip(&request.sources)
            .enumerate()
            .map(|(ordinal, (day, source))| StoredStateSource {
                ordinal,
                episode_run_id: day.episode_run_id,
                report_id: day.report_id,
                member_run_id: source.member_run_id,
                as_of: day.as_of,
                episode_hash: day.episode_run_hash.clone(),
                report_hash: day.report_hash.clone(),
                member_hash: day.confirmation_source_hash.clone(),
            })
            .collect();
        let payload = serde_json::json!({
            "request": request,
            "frozen_input": input,
            "input_hash": input_hash,
            "sources": sources,
        });
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO job(
                id,kind,intent_key,request_hash,business_hash,request_payload,
                manifest_id,retry,build_fingerprint,total_units,deadline_at
             ) VALUES($1,'theme_states',$2,$3,$4,$5,$6,$7,$8,1,clock_timestamp()+$9::int*interval '1 second')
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
        if row.try_get::<String, _>("kind")? != "theme_states"
            || row.try_get::<String, _>("request_hash")? != request_hash
        {
            return Err(conflict("intent_key").into());
        }
        let id: Uuid = row.try_get("id")?;
        tx.commit().await?;
        self.m1_job(id).await
    }
    async fn state_request(&self, id: Uuid) -> Result<StateRunRequest> {
        let request: StateRunRequest = typed(
            sqlx::query_scalar(
                "SELECT request_payload->'request' FROM job WHERE id=$1 AND kind='theme_states'",
            )
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?,
        )?;
        request.validate()?;
        Ok(request)
    }
    async fn state_input(&self, id: Uuid) -> Result<PreparedStateInput> {
        let row = sqlx::query(
            "SELECT request_payload->'request' AS payload,
                    request_payload->'frozen_input' AS frozen_input,
                    request_payload->>'input_hash' AS input_hash
             FROM job WHERE id=$1 AND kind='theme_states'",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
        let request: StateRunRequest = typed(row.try_get("payload")?)?;
        let input: PreparedStateInput = typed(row.try_get("frozen_input")?)?;
        if input.content_hash(&request)? != row.try_get::<String, _>("input_hash")? {
            return Err(conflict("state_frozen_input").into());
        }
        Ok(input)
    }
    async fn state_run(&self, id: Uuid) -> Result<StateRun> {
        let r = sqlx::query(
            "SELECT id,episode_id,mode,provenance,first_as_of,last_as_of,policy_hash,
                    build_fingerprint,rule_version,rule_hash,input_hash,frozen_input_hash,
                    prepared_hash,sealed,content_hash,expected_snapshots
             FROM theme_state_run WHERE id=$1",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
        Ok(StateRun {
            id,
            episode_id: r.try_get("episode_id")?,
            mode: typed(json(&r.try_get::<String, _>("mode")?)?)?,
            provenance: typed(json(&r.try_get::<String, _>("provenance")?)?)?,
            first_as_of: r.try_get("first_as_of")?,
            last_as_of: r.try_get("last_as_of")?,
            policy_hash: r.try_get("policy_hash")?,
            build_fingerprint: r.try_get("build_fingerprint")?,
            rule_version: r.try_get("rule_version")?,
            rule_hash: r.try_get("rule_hash")?,
            input_hash: r.try_get("input_hash")?,
            frozen_input_hash: r.try_get("frozen_input_hash")?,
            prepared_hash: r.try_get("prepared_hash")?,
            sealed: r.try_get("sealed")?,
            content_hash: r.try_get("content_hash")?,
            snapshots: r.try_get::<i32, _>("expected_snapshots")? as usize,
            limitations: vec![
                "exploratory_only".into(),
                "unvalidated_research_parameters".into(),
                "state_is_not_future_outcome_or_prediction".into(),
                "analysis_price_change_not_executable_total_return".into(),
                "frozen_pool_does_not_include_later_discovery".into(),
            ],
        })
    }
    async fn state_result(&self, id: Uuid) -> Result<StateResult> {
        let row =
            sqlx::query("SELECT result,content_hash FROM theme_state_run WHERE id=$1 AND sealed")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?
                .ok_or(AppError::NotFound)?;
        let output: StateResult = typed(row.try_get("result")?)?;
        let request = self.state_request(id).await?;
        let input = self.state_input(id).await?;
        output.validate_for(&input.input, &request.rules, input.previous.as_ref())?;
        if output.content_hash != row.try_get::<String, _>("content_hash")? {
            return Err(conflict("state_sealed_result").into());
        }
        Ok(output)
    }
    async fn stage_state(
        &self,
        id: Uuid,
        input: &PreparedStateInput,
        output: &StateResult,
    ) -> Result<()> {
        let request = self.state_request(id).await?;
        let frozen_hash = input.content_hash(&request)?;
        if frozen_hash != self.state_input(id).await?.content_hash(&request)? {
            return Err(conflict("state_staged_input").into());
        }
        output.validate_for(&input.input, &request.rules, input.previous.as_ref())?;
        let first = &input.input.days[0];
        let last = input.input.days.last().expect("validated nonempty");
        let sources_val: serde_json::Value = sqlx::query_scalar(
            "SELECT request_payload->'sources' FROM job WHERE id=$1 AND kind='theme_states'",
        )
        .bind(id)
        .fetch_one(&self.pool)
        .await?;
        sqlx::query(
            "INSERT INTO theme_state_run(
                id,episode_id,previous_run_id,previous_as_of,prior_member_run_id,
                mode,provenance,first_as_of,last_as_of,policy_hash,build_fingerprint,
                rule_version,rule_hash,input_hash,frozen_input_hash,prepared_hash,
                expected_snapshots,sources
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,$18)
             ON CONFLICT DO NOTHING",
        )
        .bind(id)
        .bind(&input.input.episode_id)
        .bind(request.previous.as_ref().map(|p| p.run_id))
        .bind(request.previous.as_ref().map(|p| p.snapshot_as_of))
        .bind(request.prior_member_run_id)
        .bind(label(&input.input.mode)?)
        .bind(label(&input.input.provenance)?)
        .bind(first.as_of)
        .bind(last.as_of)
        .bind(&input.input.policy_hash)
        .bind(&input.build_fingerprint)
        .bind(&output.rule_version)
        .bind(&output.rule_hash)
        .bind(&output.input_hash)
        .bind(&frozen_hash)
        .bind(&output.content_hash)
        .bind(output.snapshots.len() as i32)
        .bind(&sources_val)
        .execute(&self.pool)
        .await?;
        let run = self.state_run(id).await?;
        if run.prepared_hash != output.content_hash || run.frozen_input_hash != frozen_hash {
            return Err(conflict("state_prepared_output").into());
        }
        if run.sealed {
            return Ok(());
        }
        for (ordinal, (snapshot, day)) in output.snapshots.iter().zip(&input.input.days).enumerate()
        {
            let mut tx = self.pool.begin().await?;
            let sealed: bool =
                sqlx::query_scalar("SELECT sealed FROM theme_state_run WHERE id=$1 FOR UPDATE")
                    .bind(id)
                    .fetch_one(&mut *tx)
                    .await?;
            if sealed {
                tx.commit().await?;
                return Ok(());
            }
            sqlx::query(
                "INSERT INTO theme_state_snapshot(
                    run_id,ordinal,as_of,source_episode_run_id,episode_id,
                    state,state_status,changed_at,content,content_hash
                 ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(ordinal as i32)
            .bind(day.as_of)
            .bind(day.episode_run_id)
            .bind(&snapshot.episode_id)
            .bind(label(&snapshot.state)?)
            .bind(label(&snapshot.state_status)?)
            .bind(snapshot.changed_at)
            .bind(json(snapshot)?)
            .bind(&snapshot.content_hash)
            .execute(&mut *tx)
            .await?;
            let row = sqlx::query(
                "SELECT content,content_hash FROM theme_state_snapshot WHERE run_id=$1 AND ordinal=$2",
            )
            .bind(id)
            .bind(ordinal as i32)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or_else(|| conflict("state_staged_snapshot"))?;
            if row.try_get::<String, _>("content_hash")? != snapshot.content_hash
                || row.try_get::<serde_json::Value, _>("content")? != json(snapshot)?
            {
                return Err(conflict("state_staged_snapshot").into());
            }
            tx.commit().await?;
        }
        Ok(())
    }
}

pub(crate) async fn seal_state_tx(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    output: &StateResult,
) -> Result<()> {
    let row = sqlx::query(
        "SELECT r.input_hash,r.frozen_input_hash,r.prepared_hash,r.sealed,
                j.request_payload->'request' AS payload,
                j.request_payload->'frozen_input' AS frozen_input,
                j.request_payload->>'input_hash' AS intent_hash
         FROM theme_state_run r JOIN job j ON j.id=r.id WHERE r.id=$1 FOR UPDATE OF r",
    )
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AppError::NotFound)?;
    let request: StateRunRequest = typed(row.try_get("payload")?)?;
    let input: PreparedStateInput = typed(row.try_get("frozen_input")?)?;
    let frozen_hash = input.content_hash(&request)?;
    output.validate_for(&input.input, &request.rules, input.previous.as_ref())?;
    if row.try_get::<String, _>("input_hash")? != output.input_hash
        || row.try_get::<String, _>("intent_hash")? != frozen_hash
        || row.try_get::<String, _>("frozen_input_hash")? != frozen_hash
        || row.try_get::<String, _>("prepared_hash")? != output.content_hash
    {
        return Err(conflict("state_prepared_output").into());
    }
    let staged: Vec<(i32, String)> = sqlx::query_as(
        "SELECT ordinal,content_hash FROM theme_state_snapshot WHERE run_id=$1 ORDER BY ordinal",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    let expected: Vec<(i32, String)> = output
        .snapshots
        .iter()
        .enumerate()
        .map(|(i, s)| (i as i32, s.content_hash.clone()))
        .collect();
    if staged != expected {
        return Err(conflict("state_incomplete_output").into());
    }
    if !row.try_get::<bool, _>("sealed")? {
        sqlx::query("UPDATE theme_state_run SET result=$2,content_hash=$3,sealed=true WHERE id=$1")
            .bind(id)
            .bind(json(output)?)
            .bind(&output.content_hash)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}
