//! Unified M1-M3 job lifecycle reaping, claimability, and parent/child cancellation.
use crate::{application::error::Result, domain::m1_job::M1Job};
use sqlx::{Postgres, Row, Transaction, postgres::PgRow};
use uuid::Uuid;

const EXPIRED: &str =
    "j.kind<>'replay' AND j.state IN ('queued','retry_wait','running','waiting') AND (
    j.deadline_at<=clock_timestamp()
    OR (j.state='running'
        AND greatest(
                j.last_progress_at,
                coalesce((j.progress_state->>'active_started_at')::timestamptz, j.last_progress_at)
            )
            +((j.retry->>'progress_timeout_seconds')::int)*interval '1 second'
            <=clock_timestamp())
    OR (j.state<>'waiting'
        AND j.attempt_count>=(j.retry->>'max_attempts')::int
        AND (j.state<>'running' OR j.lease_until<=clock_timestamp()))
)";

pub(crate) async fn reap(tx: &mut Transaction<'_, Postgres>) -> Result<()> {
    let candidates = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT j.id FROM job j
         JOIN job claim_owner ON claim_owner.id=coalesce(j.parent_job_id,j.id)
         WHERE {EXPIRED} ORDER BY j.created_at,j.id
         FOR UPDATE OF claim_owner SKIP LOCKED LIMIT 64"
    )))
    .fetch_all(&mut **tx)
    .await?;
    // Check progress_timeout before attempts_exhausted when running so final-attempt
    // stuck jobs report 'progress_timeout' accurately.
    let claim_expired = format!(
        "WITH expired AS (
            SELECT j.id FROM job j
            WHERE j.id=$1 AND {EXPIRED} FOR UPDATE OF j SKIP LOCKED
         )
         UPDATE job SET state='failed',
             last_error=CASE
                 WHEN deadline_at<=clock_timestamp() THEN 'deadline_exceeded'
                 WHEN state='running' AND greatest(last_progress_at, coalesce((progress_state->>'active_started_at')::timestamptz, last_progress_at))+((retry->>'progress_timeout_seconds')::int)*interval '1 second'<=clock_timestamp() THEN 'progress_timeout'
                 WHEN attempt_count>=(retry->>'max_attempts')::int THEN 'attempts_exhausted'
                 ELSE 'progress_timeout' END,
             owner_token=NULL,lease_until=NULL,updated_at=clock_timestamp()
         WHERE id IN (SELECT id FROM expired)
         RETURNING id,kind,generation,last_error"
    );
    for candidate in candidates {
        let Some(row) = sqlx::query(sqlx::AssertSqlSafe(claim_expired.clone()))
            .bind(candidate.try_get::<Uuid, _>("id")?)
            .fetch_optional(&mut **tx)
            .await?
        else {
            continue;
        };
        let id: Uuid = row.try_get("id")?;
        let code: String = row.try_get("last_error")?;
        sqlx::query(
            "UPDATE job_attempt SET ended_at=clock_timestamp(),outcome='failed',error_code=$3
             WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL",
        )
        .bind(id)
        .bind(row.try_get::<i64, _>("generation")?)
        .bind(&code)
        .execute(&mut **tx)
        .await?;
        if row.try_get::<String, _>("kind")? == "theme_history" {
            cancel_children(tx, id, &code).await?;
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) enum ClaimScope {
    Ordinary,
}

pub(super) async fn claimable(
    tx: &mut Transaction<'_, Postgres>,
    scope: Option<Uuid>,
    kind: ClaimScope,
) -> Result<Option<PgRow>> {
    let parent_expired = EXPIRED.replace("j.", "parent.");
    let kind_scope = match kind {
        ClaimScope::Ordinary => {
            "j.kind IN ('capture_inputs','candidate_report','theme_evidence','theme_members','theme_episodes','theme_states','theme_outcomes','theme_history')"
        }
    };
    Ok(sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT j.* FROM job j
         WHERE ({kind_scope})
           AND ($1::uuid IS NULL OR j.id=$1 OR (
                j.parent_job_id=$1 AND EXISTS (
                    SELECT 1 FROM job parent
                    WHERE parent.id=$1 AND parent.kind='theme_history'
                      AND parent.state NOT IN ('succeeded','failed','cancelled')
                      AND parent.deadline_at>clock_timestamp()
                )
           ))
           AND (
                (j.state IN ('queued','retry_wait') AND j.next_run_at<=clock_timestamp())
                OR (j.state='running' AND j.lease_until<=clock_timestamp())
                OR (j.kind='theme_history' AND j.state='waiting' AND EXISTS (
                    SELECT 1 FROM job child
                    WHERE child.id = (j.progress_state->>'waiting_child_id')::uuid
                      AND child.state IN ('succeeded','failed','cancelled')
                ))
           )
           AND j.deadline_at>clock_timestamp()
           AND NOT ({EXPIRED})
           AND NOT EXISTS (
                SELECT 1 FROM job parent
                WHERE parent.id=j.parent_job_id
                  AND (parent.state IN ('succeeded','failed','cancelled')
                       OR ({parent_expired}))
           )
         ORDER BY j.next_run_at,j.created_at,j.id
         FOR UPDATE OF j SKIP LOCKED LIMIT 1",
    )))
    .bind(scope)
    .fetch_optional(&mut **tx)
    .await?)
}

pub(crate) async fn resume_wait(tx: &mut Transaction<'_, Postgres>, job: &M1Job) -> Result<()> {
    if job.kind == "theme_history" && job.state == "waiting" {
        sqlx::query(
            "UPDATE job SET progress_state=coalesce(progress_state,'{}'::jsonb)||jsonb_build_object('active_started_at',clock_timestamp()) WHERE id=$1",
        )
        .bind(job.id)
        .execute(&mut **tx)
        .await?;
    }
    Ok(())
}

pub(crate) async fn cancel_children(
    tx: &mut Transaction<'_, Postgres>,
    parent_id: Uuid,
    reason: &str,
) -> Result<()> {
    sqlx::query(
        "WITH children AS (
            SELECT child.id FROM job child
            WHERE child.parent_job_id=$1 AND child.state NOT IN ('succeeded','failed','cancelled')
            ORDER BY child.created_at,child.id FOR UPDATE OF child
         ), cancelled AS (
            UPDATE job SET state='cancelled',last_error=$2,
                owner_token=NULL,lease_until=NULL,updated_at=clock_timestamp()
            WHERE id IN (SELECT id FROM children)
              AND state NOT IN ('succeeded','failed','cancelled')
            RETURNING id,generation
         )
         UPDATE job_attempt a SET ended_at=clock_timestamp(),outcome='cancelled',error_code=$2
         FROM cancelled c WHERE a.job_id=c.id AND a.generation=c.generation AND a.ended_at IS NULL",
    )
    .bind(parent_id)
    .bind(reason)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
