//! History-specific M1 dependencies; callers keep the parent row locked until commit.
use crate::{
    application::error::Result,
    domain::{error::DomainError, m1_job::M1Job},
};
use sqlx::{Postgres, Row, Transaction, postgres::PgRow};
use uuid::Uuid;

// Keep the same retry/deadline rules for existing kinds. Only dependency waits
// and the history execution-window clock have distinct treatment.
const EXPIRED: &str = "j.state IN ('queued','retry_wait','running','waiting') AND (
    j.deadline_at<=clock_timestamp()
    OR (j.state='running'
        AND (CASE WHEN j.kind='theme_history'
             THEN greatest(j.last_progress_at,h.active_started_at)
             ELSE j.last_progress_at END)
            +((j.retry->>'progress_timeout_seconds')::int)*interval '1 second'
            <=clock_timestamp())
    OR (j.state<>'waiting'
        AND j.attempt_count>=(j.retry->>'max_attempts')::int
        AND (j.state<>'running' OR j.lease_until<=clock_timestamp()))
)";

/// Reap at most the existing M1 batch size. Waiting consumes only the global deadline.
pub(crate) async fn reap(tx: &mut Transaction<'_, Postgres>) -> Result<()> {
    // Lock each ordinary job or a history child's parent before applying the
    // limit. Locked rows cannot hide a later expired job behind the first batch,
    // and a child's own lock is still acquired only after its parent's lock.
    // Only the compile-time EXPIRED predicate is interpolated; all input is bound.
    let candidates = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT j.id FROM m1_job j
         LEFT JOIN theme_history_progress h ON h.job_id=j.id AND j.kind='theme_history'
         LEFT JOIN theme_history_work w ON w.child_intent_key=j.intent_key
         JOIN m1_job claim_owner ON claim_owner.id=coalesce(w.parent_id,j.id)
         WHERE {EXPIRED} ORDER BY j.created_at,j.id
         FOR UPDATE OF claim_owner SKIP LOCKED LIMIT 64"
    )))
    .fetch_all(&mut **tx)
    .await?;
    let claim_expired = format!(
        "WITH expired AS (
            SELECT j.id FROM m1_job j
            LEFT JOIN theme_history_progress h ON h.job_id=j.id AND j.kind='theme_history'
            WHERE j.id=$1 AND {EXPIRED} FOR UPDATE OF j SKIP LOCKED
         )
         UPDATE m1_job SET state='failed',
             last_error=CASE WHEN deadline_at<=clock_timestamp() THEN 'deadline_exceeded'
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
        sqlx::query("UPDATE m1_attempt SET ended_at=clock_timestamp(),outcome='failed',error_code=$3 WHERE job_id=$1 AND generation=$2 AND ended_at IS NULL")
            .bind(id).bind(row.try_get::<i64, _>("generation")?).bind(&code)
            .execute(&mut **tx).await?;
        if row.try_get::<String, _>("kind")? == "theme_history" {
            cancel_children(tx, id, &code).await?;
        }
    }
    Ok(())
}

/// A scoped history worker may run only its parent or explicitly owned children.
/// Child lookup uses the immutable intent key even before the child receipt exists.
#[derive(Clone, Copy)]
pub(super) enum ClaimScope {
    Ordinary,
    ComparisonStatistics,
    ComparisonModel,
    ComparisonPrediction,
    ComparisonSummary,
}

pub(super) async fn claimable(
    tx: &mut Transaction<'_, Postgres>,
    scope: Option<Uuid>,
    kind: ClaimScope,
) -> Result<Option<PgRow>> {
    // Reaping is deliberately bounded. Eligibility must enforce the budgets
    // independently, including a child's parent outside this reaping batch.
    let parent_expired = EXPIRED.replace("j.", "parent.").replace("h.", "ph.");
    // Keep ordinary claims usable while migrating older schemas. Specialized
    // comparison claims remain restricted to their original current unit.
    let kind_scope = match kind {
        ClaimScope::ComparisonStatistics => "j.id=$1 AND j.kind='research_comparison' AND EXISTS (
            SELECT 1 FROM comparison_intent ci WHERE ci.job_id=j.id
             AND ci.header#>'{plan,units}'->j.checkpoint#>>'{work,kind}'='statistics')",
        ClaimScope::ComparisonModel => "j.id=$1 AND j.kind='research_comparison' AND EXISTS (
            SELECT 1 FROM comparison_intent ci WHERE ci.job_id=j.id
             AND ci.header#>'{plan,units}'->j.checkpoint#>>'{work,kind}'='model')",
        ClaimScope::ComparisonPrediction => "j.id=$1 AND j.kind='research_comparison' AND EXISTS (
            SELECT 1 FROM comparison_intent ci WHERE ci.job_id=j.id
             AND ci.header#>'{plan,units}'->j.checkpoint#>>'{work,kind}'='prediction')",
        ClaimScope::ComparisonSummary => "j.id=$1 AND j.kind='research_comparison' AND j.checkpoint+1=j.total_units AND EXISTS (
            SELECT 1 FROM comparison_intent ci WHERE ci.job_id=j.id
             AND ci.header#>'{plan,units}'->j.checkpoint#>>'{work,kind}'='summary')",
        ClaimScope::Ordinary => "j.kind IN ('capture_inputs','candidate_report','theme_evidence','theme_members',
                    'theme_episodes','theme_states','theme_outcomes','theme_history','research_experiment','research_comparison')",
    };
    Ok(sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT j.* FROM m1_job j
         LEFT JOIN theme_history_progress h ON h.job_id=j.id AND j.kind='theme_history'
         WHERE ({kind_scope})
           AND ($1::uuid IS NULL OR j.id=$1 OR EXISTS (
                SELECT 1 FROM theme_history_work w
                JOIN m1_job parent ON parent.id=w.parent_id
                WHERE parent.id=$1 AND parent.kind='theme_history'
                  AND w.child_intent_key=j.intent_key
                  AND parent.state NOT IN ('succeeded','failed','cancelled')
                  AND parent.deadline_at>clock_timestamp()
           ))
           AND (
                (j.state IN ('queued','retry_wait') AND j.next_run_at<=clock_timestamp())
                OR (j.state='running' AND j.lease_until<=clock_timestamp())
                OR (j.kind='theme_history' AND j.state='waiting' AND EXISTS (
                    SELECT 1 FROM theme_history_progress h
                    JOIN m1_job child ON child.id=h.waiting_child_id
                    JOIN theme_history_work w ON w.parent_id=h.job_id
                                               AND w.child_intent_key=child.intent_key
                    WHERE h.job_id=j.id AND child.state IN ('succeeded','failed','cancelled')
                ))
           )
           AND j.deadline_at>clock_timestamp()
           AND NOT ({EXPIRED})
           AND NOT EXISTS (
                SELECT 1 FROM theme_history_work w
                JOIN m1_job parent ON parent.id=w.parent_id
                LEFT JOIN theme_history_progress ph ON ph.job_id=parent.id
                WHERE w.child_intent_key=j.intent_key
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

/// Start a fresh active execution window only after a dependency wait, not takeover.
/// This deliberately leaves the real business-progress timestamp and cursor unchanged.
pub(crate) async fn resume_wait(tx: &mut Transaction<'_, Postgres>, job: &M1Job) -> Result<()> {
    if job.kind == "theme_history" && job.state == "waiting" {
        let changed = sqlx::query(
            "UPDATE theme_history_progress SET active_started_at=clock_timestamp() WHERE job_id=$1",
        )
        .bind(job.id)
        .execute(&mut **tx)
        .await?
        .rows_affected();
        if changed != 1 {
            return Err(DomainError::new(
                "context_conflict",
                "history_progress",
                "waiting history task has no persistent progress row",
            )
            .into());
        }
    }
    Ok(())
}

/// The caller has locked and terminated the parent. The registration trigger uses
/// that same parent lock, so a child cannot appear after this cancellation commits.
pub(crate) async fn cancel_children(
    tx: &mut Transaction<'_, Postgres>,
    parent_id: Uuid,
    reason: &str,
) -> Result<()> {
    sqlx::query(
        "WITH children AS (
            SELECT child.id FROM theme_history_work w
            JOIN m1_job child ON child.intent_key=w.child_intent_key
            WHERE w.parent_id=$1 AND child.state NOT IN ('succeeded','failed','cancelled')
            ORDER BY child.created_at,child.id FOR UPDATE OF child
         ), cancelled AS (
            UPDATE m1_job SET state='cancelled',last_error=$2,
                owner_token=NULL,lease_until=NULL,updated_at=clock_timestamp()
            WHERE id IN (SELECT id FROM children)
              AND state NOT IN ('succeeded','failed','cancelled')
            RETURNING id,generation
         )
         UPDATE m1_attempt a SET ended_at=clock_timestamp(),outcome='cancelled',error_code=$2
         FROM cancelled c WHERE a.job_id=c.id AND a.generation=c.generation AND a.ended_at IS NULL",
    )
    .bind(parent_id)
    .bind(reason)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
