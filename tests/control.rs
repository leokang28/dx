mod common;
use dx::{
    application::{reading::InputRepository, replay::*, snapshots::build_snapshot},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
#[sqlx::test]
async fn cancellation_serializes_with_commit_and_prevents_later_effects(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let job = common::create_job(&store, "cancel-race").await;
    let lease = store.claim().await.unwrap().unwrap();
    let mut ctx = job.frozen.request.context;
    ctx.as_of = job.frozen.ticks[0];
    let snapshot = build_snapshot(&store.load(ctx).await.unwrap()).unwrap();
    let (cancel, commit) = tokio::join!(
        store.cancel(job.id, lease.generation),
        store.commit_tick(&lease, 0, snapshot.clone())
    );
    assert_eq!(cancel.unwrap().state, "cancelled");
    let persisted = store.job(job.id).await.unwrap();
    assert_eq!(persisted.checkpoint, u32::from(commit.is_ok()));
    assert_eq!(
        store
            .commit_tick(&lease, 0, snapshot)
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(
        store.heartbeat(&lease).await.unwrap_err().code(),
        "ownership_lost"
    );
    assert!(store.claim().await.unwrap().is_none());
}
#[sqlx::test]
async fn release_keeps_checkpoint_and_stale_release_cannot_affect_new_owner(pool: PgPool) {
    let store = PgStore::for_fixtures(pool);
    common::create_job(&store, "release-test").await;
    let a = store.claim().await.unwrap().unwrap();
    assert_eq!(store.release(&a).await.unwrap().state, "retry_wait");
    let b = store.claim().await.unwrap().unwrap();
    assert_eq!(b.generation, a.generation + 1);
    assert_eq!(
        store.release(&a).await.unwrap_err().code(),
        "ownership_lost"
    );
    store.heartbeat(&b).await.unwrap();
}
