use crate::{
    application::error::Result,
    domain::{error::DomainError, snapshot::Snapshot},
};
use sqlx::{Postgres, Transaction};
use uuid::Uuid;

/// Transaction-local primitive. Worker ownership and atomic checkpoint are the
/// caller's responsibility; this is deliberately not a public write interface.
pub(crate) async fn insert(
    tx: &mut Transaction<'_, Postgres>,
    run_id: Uuid,
    ordinal: i32,
    generation: i64,
    snapshot: &Snapshot,
) -> Result<()> {
    snapshot.validate()?;
    sqlx::query(
        "INSERT INTO job_unit_receipt(job_id,unit_kind,ordinal,generation,as_of,content_hash,content)
         VALUES($1,'input_snapshot',$2,$3,$4,$5,$6)
         ON CONFLICT(job_id,unit_kind,ordinal) DO NOTHING",
    )
    .bind(run_id)
    .bind(ordinal)
    .bind(generation)
    .bind(snapshot.content.read_context.as_of)
    .bind(&snapshot.content_hash)
    .bind(serde_json::to_value(&snapshot.content).unwrap())
    .execute(&mut **tx)
    .await?;
    let hash: String = sqlx::query_scalar(
        "SELECT content_hash FROM job_unit_receipt
         WHERE job_id=$1 AND unit_kind='input_snapshot' AND as_of=$2",
    )
    .bind(run_id)
    .bind(snapshot.content.read_context.as_of)
    .fetch_one(&mut **tx)
    .await?;
    if hash != snapshot.content_hash {
        return Err(DomainError::new(
            "invariant_violation",
            "snapshot",
            "same run and tick produced different immutable content",
        )
        .into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../tests/common/mod.rs"]
mod common;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        application::{
            datasets::*, ingestion::ingest_one, reading::InputRepository, replay::JobRepository,
            snapshots::build_snapshot,
        },
        domain::{policy::*, record::Provenance, replay::*},
        infrastructure::facts::PgStore,
    };
    use std::collections::BTreeSet;
    #[sqlx::test]
    async fn deterministic_content_and_conflicting_same_tick_are_immutable(pool: sqlx::PgPool) {
        let store = PgStore::for_fixtures(pool.clone());
        let calendar = ingest_one(&store, common::calendar("2026-01-05"))
            .await
            .unwrap();
        let mut policies = common::policies();
        policies.calendar = Frozen::new(
            "c1".into(),
            CalendarPolicy {
                revision_ids: BTreeSet::from([calendar.revision_id]),
            },
        )
        .unwrap();
        let dataset = store
            .seal(SealRequest {
                policies,
                provenance: Provenance::Synthetic,
                expected_members: None,
            })
            .await
            .unwrap();
        let job = store
            .create_job(JobRequest {
                idempotency_key: "snapshot-test".into(),
                context: common::context(dataset.id, "2026-01-05T01:00:00Z"),
                range_start: "2026-01-05T01:00:00Z".parse().unwrap(),
                range_end: "2026-01-05T08:00:00Z".parse().unwrap(),
                retry: RetryPolicy::default(),
                expected_build: None,
            })
            .await
            .unwrap();
        let ctx = common::context(dataset.id, "2026-01-05T07:00:00Z");
        let first = build_snapshot(&store.load(ctx.clone()).await.unwrap()).unwrap();
        let mut tx = pool.begin().await.unwrap();
        insert(&mut tx, job.id, 0, 1, &first).await.unwrap();
        tx.commit().await.unwrap();
        ingest_one(&store, common::news("1")).await.unwrap();
        let repeated = build_snapshot(&store.load(ctx).await.unwrap()).unwrap();
        assert_eq!(repeated.content_hash, first.content_hash);
        let mut tx = pool.begin().await.unwrap();
        insert(&mut tx, job.id, 0, 1, &repeated).await.unwrap();
        tx.commit().await.unwrap();
        let mut bad = first.content.clone();
        bad.selected_revision_ids.push(Uuid::new_v4());
        let bad = Snapshot::new(bad).unwrap();
        let mut tx = pool.begin().await.unwrap();
        assert_eq!(
            insert(&mut tx, job.id, 0, 1, &bad)
                .await
                .unwrap_err()
                .code(),
            "invariant_violation"
        );
        tx.rollback().await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT content_hash FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='input_snapshot'"
            )
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap(),
            first.content_hash
        );
        assert!(
            sqlx::query("DELETE FROM job_unit_receipt")
                .execute(&pool)
                .await
                .is_err()
        );
    }
}
