mod common;
use dx::{application::replay::LeaseRepository, infrastructure::facts::PgStore};
use sqlx::PgPool;
#[sqlx::test]
async fn competing_claims_have_one_durable_owner(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let job = common::create_job(&store, "claim-test").await;
    let (a, b) = tokio::join!(store.claim(), store.claim());
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.is_some(), b.is_some());
    let lease = a.or(b).unwrap();
    assert_eq!(lease.job.id, job.id);
    assert_eq!(lease.generation, 1);
    assert_eq!(lease.job.attempt_count, 1);
    let owner: uuid::Uuid = sqlx::query_scalar("SELECT owner_token FROM replay_job WHERE id=$1")
        .bind(job.id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(owner, lease.owner_token);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM replay_attempt WHERE job_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        1
    );
}

#[sqlx::test]
async fn expired_owner_cannot_renew_before_or_after_takeover(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let job = common::create_job(&store, "takeover-test").await;
    let a = store.claim().await.unwrap().unwrap();
    store.heartbeat(&a).await.unwrap();
    sqlx::query(
        "UPDATE replay_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1",
    )
    .bind(job.id)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        store.heartbeat(&a).await.unwrap_err().code(),
        "ownership_lost"
    );
    let b = store.claim().await.unwrap().unwrap();
    assert_eq!(b.generation, a.generation + 1);
    assert_ne!(b.owner_token, a.owner_token);
    assert_eq!(
        store.heartbeat(&a).await.unwrap_err().code(),
        "ownership_lost"
    );
    store.heartbeat(&b).await.unwrap();
    let old: String =
        sqlx::query_scalar("SELECT outcome FROM replay_attempt WHERE job_id=$1 AND generation=$2")
            .bind(job.id)
            .bind(a.generation)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(old, "lease_expired");
}
