use super::{
    direct_inputs::{seal_manifest_tx, seal_unit_tx},
    facts::PgStore,
    history_lifecycle,
};
use crate::{
    application::{
        daily_report::ReportRepository,
        direct_inputs::*,
        error::{AppError, Result},
        m1_worker::*,
    },
    domain::{error::DomainError, m1_job::*, policy::content_hash},
};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

pub(super) fn decode(row: sqlx::postgres::PgRow) -> Result<M1Job> {
    Ok(M1Job {
        id: row.try_get("id")?,
        kind: row.try_get("kind")?,
        manifest_id: row.try_get("manifest_id")?,
        state: row.try_get("state")?,
        checkpoint: row.try_get::<i32, _>("checkpoint")? as usize,
        total_units: row.try_get::<i32, _>("total_units")? as usize,
        generation: row.try_get("generation")?,
        attempt_count: row.try_get("attempt_count")?,
        retry: serde_json::from_value(row.try_get("retry")?)
            .map_err(|_| DomainError::invalid("retry", "invalid frozen retry policy"))?,
        build_fingerprint: row.try_get("build_fingerprint")?,
        deadline_at: row.try_get("deadline_at")?,
        last_error: row.try_get("last_error")?,
    })
}
fn lost() -> AppError {
    DomainError::new(
        "ownership_lost",
        "lease",
        "M1 owner, generation, deadline or lease no longer matches",
    )
    .into()
}
pub(crate) async fn lock_m1_owner(
    tx: &mut Transaction<'_, Postgres>,
    lease: &M1Lease,
) -> Result<M1Job> {
    decode(sqlx::query("SELECT * FROM m1_job WHERE id=$1 AND state='running' AND owner_token=$2 AND generation=$3 AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp() FOR UPDATE").bind(lease.job.id).bind(lease.owner_token).bind(lease.job.generation).fetch_optional(&mut **tx).await?.ok_or_else(lost)?)
}
impl M1JobRepository for PgStore {
    async fn create_capture_job(&self, request: &CaptureJobRequest) -> Result<M1Job> {
        request.retry.validate()?;
        request.plan.validate()?;
        let manifest = self
            .create_manifest(&request.intent_key, &request.plan)
            .await?;
        let hash = content_hash(&("capture_inputs", manifest.id, &request.retry))?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) VALUES($1,'capture_inputs',$2,$3,$4,$5,$6,$7,clock_timestamp()+$8::int*interval '1 second') ON CONFLICT(intent_key) DO NOTHING").bind(Uuid::new_v4()).bind(&request.intent_key).bind(&hash).bind(manifest.id).bind(serde_json::to_value(&request.retry).map_err(|_|DomainError::invalid("retry","cannot encode retry"))?).bind(crate::BUILD_FINGERPRINT).bind((request.plan.units.len()+1) as i32).bind(request.retry.total_timeout_seconds as i32).execute(&mut *tx).await?;
        let row = sqlx::query("SELECT * FROM m1_job WHERE intent_key=$1 FOR UPDATE")
            .bind(&request.intent_key)
            .fetch_one(&mut *tx)
            .await?;
        if row.try_get::<String, _>("request_hash")? != hash {
            return Err(
                DomainError::new("idempotency_conflict", "intent", "job request differs").into(),
            );
        }
        let job = decode(row)?;
        tx.commit().await?;
        Ok(job)
    }
    async fn m1_job(&self, id: Uuid) -> Result<M1Job> {
        decode(
            sqlx::query("SELECT * FROM m1_job WHERE id=$1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?
                .ok_or(AppError::NotFound)?,
        )
    }
    async fn claim_m1(&self, id: Option<Uuid>) -> Result<Option<M1Lease>> {
        self.claim_m1_scope(id, history_lifecycle::ClaimScope::Ordinary)
            .await
    }
    async fn heartbeat_m1(&self, lease: &M1Lease) -> Result<()> {
        let changed=sqlx::query("UPDATE m1_job SET heartbeat_at=clock_timestamp(),lease_until=least(deadline_at,clock_timestamp()+$4::int*interval '1 second'),updated_at=clock_timestamp() WHERE id=$1 AND state='running' AND owner_token=$2 AND generation=$3 AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp()").bind(lease.job.id).bind(lease.owner_token).bind(lease.job.generation).bind(lease.job.retry.lease_seconds as i32).execute(&self.pool).await?.rows_affected();
        if changed != 1 {
            return Err(lost());
        }
        Ok(())
    }
    async fn commit_m1(&self, lease: &M1Lease, commit: M1Commit) -> Result<M1Job> {
        // Hash potentially large immutable configuration before locking ownership.
        let expected = match &commit {
            M1Commit::NewsRun { .. } => Some(
                self.report_request(lease.job.id)
                    .await?
                    .news_request(lease.job.id)
                    .identity_hash()?,
            ),
            M1Commit::MarketRun { .. } => Some(
                self.report_request(lease.job.id)
                    .await?
                    .market_request(lease.job.id)
                    .identity_hash()?,
            ),
            _ => None,
        };
        let mut tx = self.pool.begin().await?;
        let job = lock_m1_owner(&mut tx, lease).await?;
        if job.checkpoint != lease.job.checkpoint {
            return Err(lost());
        }
        let mut input_unit = None;
        let mut news_run = None;
        let mut market_run = None;
        let mut report = None;
        let mut theme_run = None;
        let mut member_run = None;
        let mut episode_run = None;
        let mut state_run = None;
        let mut outcome_run = None;
        match commit {
            M1Commit::OutcomeRun { id, output } => {
                if job.kind != "theme_outcomes"
                    || job.checkpoint != 0
                    || job.total_units != 1
                    || id != job.id
                {
                    return Err(DomainError::invalid(
                        "checkpoint",
                        "outcome output does not match job",
                    )
                    .into());
                }
                super::outcome_runs::seal_outcome_tx(&mut tx, id, &output).await?;
                outcome_run = Some(id);
            }
            M1Commit::StateRun { id, output } => {
                if job.kind != "theme_states"
                    || job.checkpoint != 0
                    || job.total_units != 1
                    || id != job.id
                {
                    return Err(DomainError::invalid(
                        "checkpoint",
                        "state output does not match job",
                    )
                    .into());
                }
                super::state_runs::seal_state_tx(&mut tx, id, &output).await?;
                state_run = Some(id);
            }
            M1Commit::EpisodeRun { id, output } => {
                if job.kind != "theme_episodes"
                    || job.checkpoint != 0
                    || job.total_units != 1
                    || id != job.id
                {
                    return Err(DomainError::invalid(
                        "checkpoint",
                        "episode output does not match job",
                    )
                    .into());
                }
                super::episode_runs::seal_episode_tx(&mut tx, id, &output).await?;
                episode_run = Some(id);
            }
            M1Commit::InputUnit(unit) => {
                let matches:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM direct_input_unit WHERE id=$1 AND manifest_id=$2 AND ordinal=$3)").bind(unit).bind(job.manifest_id).bind(job.checkpoint as i32).fetch_one(&mut *tx).await?;
                if job.kind != "capture_inputs" || !matches || job.checkpoint + 1 >= job.total_units
                {
                    return Err(DomainError::invalid(
                        "unit",
                        "input unit does not match job checkpoint",
                    )
                    .into());
                }
                seal_unit_tx(&mut tx, unit).await?;
                input_unit = Some(unit);
            }
            M1Commit::InputManifest => {
                if job.kind != "capture_inputs" || job.checkpoint + 1 != job.total_units {
                    return Err(DomainError::invalid(
                        "checkpoint",
                        "manifest cannot finish before its units",
                    )
                    .into());
                }
                seal_manifest_tx(&mut tx, job.manifest_id).await?;
            }
            M1Commit::NewsRun { id, similarities } => {
                require_report_step(&job, 0)?;
                let matches:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM news_discovery_run WHERE id=$1 AND input_manifest_id=$2 AND request_hash=$3 AND intent_key=$4)").bind(id).bind(job.manifest_id).bind(expected).bind(format!("report:{}:news",job.id)).fetch_one(&mut *tx).await?;
                if !matches {
                    return Err(DomainError::invalid(
                        "news",
                        "component does not match report request",
                    )
                    .into());
                }
                super::news_discovery::seal_news_run_tx(&mut tx, id, &similarities).await?;
                news_run = Some(id);
            }
            M1Commit::MarketRun { id, output } => {
                require_report_step(&job, 1)?;
                let matches:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM market_discovery_run WHERE id=$1 AND input_manifest_id=$2 AND request_hash=$3 AND intent_key=$4)").bind(id).bind(job.manifest_id).bind(expected).bind(format!("report:{}:market",job.id)).fetch_one(&mut *tx).await?;
                if !matches {
                    return Err(DomainError::invalid(
                        "market",
                        "component does not match report request",
                    )
                    .into());
                }
                super::market_discovery::seal_market_run_tx(&mut tx, id, &output).await?;
                market_run = Some(id);
            }
            M1Commit::Report { id, summary } => {
                require_report_step(&job, 2)?;
                let matches:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM candidate_report r JOIN m1_committed_unit n ON n.job_id=r.id AND n.ordinal=0 AND n.news_run_id=r.news_run_id JOIN m1_committed_unit m ON m.job_id=r.id AND m.ordinal=1 AND m.market_run_id=r.market_run_id WHERE r.id=$1)").bind(job.id).fetch_one(&mut *tx).await?;
                if id != job.id || !matches {
                    return Err(DomainError::invalid(
                        "report",
                        "report does not match committed components",
                    )
                    .into());
                }
                super::daily_report::seal_report_tx(&mut tx, id, &summary).await?;
                report = Some(id);
            }
            M1Commit::ThemeRun { id, output } => {
                if job.kind != "theme_evidence"
                    || job.checkpoint != 0
                    || job.total_units != 1
                    || id != job.id
                {
                    return Err(DomainError::invalid(
                        "checkpoint",
                        "theme output does not match job",
                    )
                    .into());
                }
                super::theme_evidence::seal_theme_run_tx(&mut tx, id, &output).await?;
                theme_run = Some(id);
            }
            M1Commit::MemberRun { id, output } => {
                if job.kind != "theme_members"
                    || job.checkpoint != 0
                    || job.total_units != 1
                    || id != job.id
                {
                    return Err(DomainError::invalid(
                        "checkpoint",
                        "member output does not match job",
                    )
                    .into());
                }
                super::member_runs::seal_member_run_tx(&mut tx, id, &output).await?;
                member_run = Some(id);
            }
        }
        let row=sqlx::query("UPDATE m1_job SET checkpoint=checkpoint+1,state=CASE WHEN checkpoint+1=total_units THEN 'succeeded' ELSE 'running' END,owner_token=CASE WHEN checkpoint+1=total_units THEN NULL ELSE owner_token END,lease_until=CASE WHEN checkpoint+1=total_units THEN NULL ELSE lease_until END,last_progress_at=clock_timestamp(),updated_at=clock_timestamp() WHERE id=$1 AND state='running' AND owner_token=$2 AND generation=$3 AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp() RETURNING *").bind(job.id).bind(lease.owner_token).bind(job.generation).fetch_optional(&mut *tx).await?.ok_or_else(lost)?;
        if let Some(outcome) = outcome_run {
            sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation,outcome_run_id) VALUES($1,$2,$3,$4)").bind(job.id).bind(job.checkpoint as i32).bind(job.generation).bind(outcome).execute(&mut *tx).await?;
        } else if let Some(state) = state_run {
            sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation,state_run_id) VALUES($1,$2,$3,$4)").bind(job.id).bind(job.checkpoint as i32).bind(job.generation).bind(state).execute(&mut *tx).await?;
        } else if let Some(episode) = episode_run {
            sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation,episode_run_id) VALUES($1,$2,$3,$4)").bind(job.id).bind(job.checkpoint as i32).bind(job.generation).bind(episode).execute(&mut *tx).await?;
        } else if let Some(member) = member_run {
            sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation,member_run_id) VALUES($1,$2,$3,$4)").bind(job.id).bind(job.checkpoint as i32).bind(job.generation).bind(member).execute(&mut *tx).await?;
        } else if let Some(theme) = theme_run {
            sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation,theme_run_id) VALUES($1,$2,$3,$4)").bind(job.id).bind(job.checkpoint as i32).bind(job.generation).bind(theme).execute(&mut *tx).await?;
        } else {
            // Existing M1 receipt writes retain their original schema contract.
            sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation,input_unit_id,news_run_id,market_run_id,report_id) VALUES($1,$2,$3,$4,$5,$6,$7)").bind(job.id).bind(job.checkpoint as i32).bind(job.generation).bind(input_unit).bind(news_run).bind(market_run).bind(report).execute(&mut *tx).await?;
        }
        let next = decode(row)?;
        if next.state == "succeeded" {
            sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='succeeded' WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL").bind(job.id).bind(job.generation).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(next)
    }
    async fn end_m1(&self, lease: &M1Lease, error: Option<(&str, bool)>) -> Result<M1Job> {
        let mut tx = self.pool.begin().await?;
        let job = lock_m1_owner(&mut tx, lease).await?;
        let (state, outcome, code, delay) = match error {
            None => ("queued", "released", None, 0),
            Some((code, true)) if job.attempt_count < (job.retry.max_attempts as i32) => (
                "retry_wait",
                "retry_wait",
                Some(code),
                retry_delay(&job.retry, job.id, job.attempt_count),
            ),
            Some((code, _)) => ("failed", "failed", Some(code), 0),
        };
        let next=decode(sqlx::query("UPDATE m1_job SET state=$4,last_error=$5,next_run_at=clock_timestamp()+$6::int*interval '1 second',owner_token=NULL,lease_until=NULL,updated_at=clock_timestamp() WHERE id=$1 AND state='running' AND owner_token=$2 AND generation=$3 AND lease_until>clock_timestamp() AND deadline_at>clock_timestamp() RETURNING *").bind(job.id).bind(lease.owner_token).bind(job.generation).bind(state).bind(code).bind(delay as i32).fetch_optional(&mut *tx).await?.ok_or_else(lost)?)?;
        sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome=$3,error_code=$4 WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL").bind(job.id).bind(job.generation).bind(outcome).bind(code).execute(&mut *tx).await?;
        if job.kind == "theme_history" && state == "failed" {
            history_lifecycle::cancel_children(&mut tx, job.id, code.unwrap_or("history_failed"))
                .await?;
        }
        tx.commit().await?;
        Ok(next)
    }
    async fn cancel_m1(&self, id: Uuid) -> Result<M1Job> {
        let mut tx = self.pool.begin().await?;
        let job = decode(
            sqlx::query("SELECT * FROM m1_job WHERE id=$1 FOR UPDATE")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(AppError::NotFound)?,
        )?;
        if ["succeeded", "failed", "cancelled"].contains(&job.state.as_str()) {
            tx.commit().await?;
            return Ok(job);
        }
        let cancelled=decode(sqlx::query("UPDATE m1_job SET state='cancelled',owner_token=NULL,lease_until=NULL,updated_at=clock_timestamp() WHERE id=$1 RETURNING *").bind(id).fetch_one(&mut *tx).await?)?;
        sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='cancelled' WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL").bind(id).bind(job.generation).execute(&mut *tx).await?;
        if job.kind == "theme_history" {
            history_lifecycle::cancel_children(&mut tx, id, "history_cancelled").await?;
        }
        tx.commit().await?;
        Ok(cancelled)
    }
}
fn require_report_step(job: &M1Job, checkpoint: usize) -> Result<()> {
    if job.kind != "candidate_report" || job.total_units != 3 || job.checkpoint != checkpoint {
        return Err(DomainError::invalid(
            "checkpoint",
            "report component does not match checkpoint",
        )
        .into());
    }
    Ok(())
}

impl PgStore {
    pub(super) async fn claim_m1_scope(
        &self,
        id: Option<Uuid>,
        kind: history_lifecycle::ClaimScope,
    ) -> Result<Option<M1Lease>> {
        let mut tx = self.pool.begin().await?;
        // Bounded reaping also runs when there is no claimable work.
        history_lifecycle::reap(&mut tx).await?;
        let row = history_lifecycle::claimable(&mut tx, id, kind).await?;
        let Some(row) = row else {
            tx.commit().await?;
            return Ok(None);
        };
        let job = decode(row)?;
        if job.build_fingerprint != crate::BUILD_FINGERPRINT {
            sqlx::query("UPDATE m1_job SET state='failed',last_error='build_mismatch',owner_token=NULL,lease_until=NULL WHERE id=$1").bind(job.id).execute(&mut *tx).await?;
            sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='failed',error_code='build_mismatch' WHERE job_id=$1 AND ended_at IS NULL").bind(job.id).execute(&mut *tx).await?;
            if job.kind == "theme_history" {
                history_lifecycle::cancel_children(&mut tx, job.id, "build_mismatch").await?;
            }
            tx.commit().await?;
            return Ok(None);
        }
        if job.state == "running" {
            sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='lease_expired',error_code='lease_expired' WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL").bind(job.id).bind(job.generation).execute(&mut *tx).await?;
        }
        history_lifecycle::resume_wait(&mut tx, &job).await?;
        let owner = Uuid::new_v4();
        // Dependency waits continue the same retry budget; ordinary queued releases
        // (including shutdown) and expired leases retain their existing accounting.
        let job=decode(sqlx::query("UPDATE m1_job SET state='running',generation=generation+1,attempt_count=attempt_count+CASE WHEN kind='theme_history' AND state='waiting' THEN 0 ELSE 1 END,owner_token=$2,lease_until=least(deadline_at,clock_timestamp()+$3::int*interval '1 second'),heartbeat_at=clock_timestamp(),last_progress_at=CASE WHEN attempt_count=0 THEN clock_timestamp() ELSE last_progress_at END,updated_at=clock_timestamp() WHERE id=$1 RETURNING *").bind(job.id).bind(owner).bind(job.retry.lease_seconds as i32).fetch_one(&mut *tx).await?)?;
        sqlx::query("INSERT INTO m1_attempt(job_id,generation,owner_token) VALUES($1,$2,$3)")
            .bind(job.id)
            .bind(job.generation)
            .bind(owner)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(Some(M1Lease {
            job,
            owner_token: owner,
        }))
    }
}
