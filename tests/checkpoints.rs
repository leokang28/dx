mod common;
use dx::{
    application::{reading::InputRepository, replay::*, snapshots::build_snapshot},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
#[sqlx::test]
async fn snapshot_and_checkpoint_rollback_together_then_retry_is_idempotent(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let job = common::create_job(&store, "atomic-test").await;
    let a = store.claim().await.unwrap().unwrap();
    sqlx::raw_sql("CREATE FUNCTION fail_checkpoint_test() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.checkpoint>OLD.checkpoint THEN RAISE EXCEPTION 'test failure before checkpoint'; END IF; RETURN NEW; END; $$; CREATE TRIGGER fail_checkpoint_test BEFORE UPDATE ON job FOR EACH ROW EXECUTE FUNCTION fail_checkpoint_test();").execute(&pool).await.unwrap();
    assert!(process_tick(&store, &a).await.is_err());
    assert_eq!(store.job(job.id).await.unwrap().checkpoint, 0);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM job_unit_receipt WHERE unit_kind='input_snapshot'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        0
    );
    sqlx::query("DROP TRIGGER fail_checkpoint_test ON job")
        .execute(&pool)
        .await
        .unwrap();
    let completed = process_tick(&store, &a).await.unwrap();
    assert_eq!(completed.checkpoint, 1);
    assert_eq!(process_tick(&store, &a).await.unwrap().checkpoint, 1);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM job_unit_receipt WHERE unit_kind='input_snapshot'"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        1
    );
    sqlx::query("UPDATE job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let b = store.claim().await.unwrap().unwrap();
    let mut ctx = job.frozen.request.context;
    ctx.as_of = job.frozen.ticks[0];
    let snapshot = build_snapshot(&store.load(ctx).await.unwrap()).unwrap();
    assert_eq!(
        store
            .commit_tick(&a, 0, snapshot.clone())
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert_eq!(
        store.commit_tick(&b, 0, snapshot).await.unwrap().checkpoint,
        1
    );
}
