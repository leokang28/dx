//! Necessary actual-write checks reuse one existing full source fixture.
use super::super::super::super::validation_first_record::assessment;
use super::*;
use dx::application::{
    error::AppError,
    validation_first_evaluation::{
        ValidationFirstAction as Action, ValidationFirstEvaluationQuery,
        ValidationFirstEvaluationRepository,
    },
    validation_first_record::{ValidationFirstRecord, ValidationFirstScan},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

#[path = "validation_first_boundaries.rs"]
mod boundaries;
#[path = "validation_first_competition.rs"]
mod competition;
#[path = "validation_first_publisher.rs"]
mod publisher;
use competition::state;

fn query(id: Uuid, action: Action) -> ValidationFirstEvaluationQuery {
    ValidationFirstEvaluationQuery {
        job_id: id,
        action,
        reserved_bytes: 0,
        previous_source_bytes: 0,
        previous_visits: 0,
        timeout_seconds: 300,
    }
}
fn evaluated(
    out: dx::application::validation_first_evaluation::ValidationFirstEvaluation,
) -> ValidationFirstRecord {
    assert_eq!(
        serde_json::to_value(out.assessment()).unwrap(),
        assessment(out.record())
    );
    assert!(out.reference_visits() > out.record().reference_visits());
    out.into_record()
}
async fn start(store: &PgStore, id: Uuid) -> ValidationFirstRecord {
    evaluated(
        store
            .validation_first_evaluation(query(id, Action::Start), &|| Ok(()))
            .await
            .unwrap(),
    )
}

fn scan(record: &ValidationFirstRecord) -> &Value {
    match record.scan() {
        ValidationFirstScan::Recorded { document, .. } => document.content(),
        _ => panic!("new physical first requires its actual scan"),
    }
}
async fn revision(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT revision FROM validation_history_revision WHERE singleton")
        .fetch_one(pool)
        .await
        .unwrap()
}
async fn register(store: &PgStore, request: &ValidationProtocolRequest) -> Uuid {
    store
        .create_validation_job(
            ValidationRegistrationRequest {
                request,
                reserved_bytes: 0,
                previous_source_bytes: 0,
                previous_visits: 0,
            },
            &|| Ok(()),
        )
        .await
        .unwrap()
        .job()
        .id
}
pub(super) async fn exercise(
    pool: &PgPool,
    registered: &ValidationProtocolRequest,
    review: &ValidationProtocolRequest,
) {
    let store = PgStore::for_fixtures(pool.clone());
    println!("first-start phase: absent read/resume and original terminal state");
    let request = super::super::super::writes::renamed(registered, "first-start-new");
    let id = register(&store, &request).await;
    let untouched = state(pool, id).await;
    for action in [Action::Resume, Action::ReadOnly] {
        assert!(matches!(
            store
                .validation_first_evaluation(query(id, action), &|| Ok(()))
                .await,
            Err(AppError::NotFound)
        ));
    }
    assert_eq!(state(pool, id).await, untouched);
    let rev = revision(pool).await;
    sqlx::query("UPDATE m1_job SET state='cancelled',updated_at=clock_timestamp() WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .validation_first_evaluation(query(id, Action::Start), &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(state(pool, id).await, untouched);
    assert_eq!(revision(pool).await, rev);
    // Terminal parents are immutable. Keep this real cancellation and use a new parent
    // for the independent write checks; never reset a terminal fixture to make it reusable.
    let terminal_id = id;
    let request = super::super::super::writes::renamed(registered, "first-start-live");
    let id = register(&store, &request).await;
    assert_eq!(state(pool, id).await, untouched);
    assert_eq!(revision(pool).await, rev);

    println!("first-start phase: failure after all rows and revision change rolls back together");
    sqlx::raw_sql("CREATE TABLE synthetic_first_failure(id uuid PRIMARY KEY); CREATE FUNCTION synthetic_first_failure() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF EXISTS(SELECT 1 FROM synthetic_first_failure WHERE id=NEW.job_id) THEN RAISE EXCEPTION 'synthetic first commit failure' USING ERRCODE='23514'; END IF; RETURN NEW; END; $$; CREATE TRIGGER zz_synthetic_first_failure AFTER INSERT ON validation_holdout_start FOR EACH ROW EXECUTE FUNCTION synthetic_first_failure();")
        .execute(pool).await.unwrap();
    sqlx::query("INSERT INTO synthetic_first_failure VALUES($1)")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    let failure = store
        .validation_first_evaluation(query(id, Action::Start), &|| Ok(()))
        .await
        .unwrap_err();
    assert!(
        matches!(failure, AppError::Storage { ref code, .. } if code=="23514"),
        "{failure:?}"
    );
    assert_eq!(state(pool, id).await, untouched);
    assert_eq!(revision(pool).await, rev);
    sqlx::raw_sql("DROP TRIGGER zz_synthetic_first_failure ON validation_holdout_start; DROP FUNCTION synthetic_first_failure(); DROP TABLE synthetic_first_failure;").execute(pool).await.unwrap();

    println!("first-start phase: two actual same-parent Starts converge");
    let left_store = PgStore::for_fixtures(pool.clone());
    let right_store = PgStore::for_fixtures(pool.clone());
    let left = tokio::spawn(async move { start(&left_store, id).await });
    let right = tokio::spawn(async move { start(&right_store, id).await });
    let left = left.await.unwrap();
    let right = right.await.unwrap();
    let first_assessment = assessment(&left);
    assert_eq!(assessment(&right), first_assessment);
    assert_eq!(left.ledger().content(), right.ledger().content());
    assert_eq!(scan(&left), scan(&right));
    assert_eq!(left.clocks().reserved_at(), right.clocks().reserved_at());
    assert_eq!(revision(pool).await, rev + 1);
    assert!(!left.scopes().all_test().observations().is_empty());
    let saved = state(pool, id).await;
    let scan_at: chrono::DateTime<Utc> =
        serde_json::from_value(scan(&left)["snapshot_read_at"].clone()).unwrap();
    assert!(scan_at <= left.clocks().reserved_at());

    println!(
        "first-start phase: repeated/terminal Start, Resume and readonly preserve all original rows"
    );
    sqlx::query("UPDATE m1_job SET state='cancelled',updated_at=clock_timestamp() WHERE id=$1")
        .bind(id)
        .execute(pool)
        .await
        .unwrap();
    for action in [Action::Start, Action::Resume, Action::ReadOnly] {
        let again = store
            .validation_first_evaluation(query(id, action), &|| Ok(()))
            .await
            .unwrap();
        let again = evaluated(again);
        assert_eq!(again.registration().job().state, "cancelled");
        assert_eq!(assessment(&again), first_assessment);
        assert_eq!(again.ledger().content(), left.ledger().content());
        assert_eq!(scan(&again), scan(&left));
        assert_eq!(again.clocks().reserved_at(), left.clocks().reserved_at());
    }
    assert_eq!(state(pool, id).await, saved);
    assert_eq!(revision(pool).await, rev + 1);

    println!("first-start phase: old empty scope and commit followed by lost response");
    let request = super::super::super::writes::renamed(review, "first-start-old-empty");
    let old_id = register(&store, &request).await;
    let original = store
        .validation_registration(
            ValidationRegistrationQuery {
                job_id: old_id,
                reserved_bytes: 0,
                previous_source_bytes: 0,
                previous_visits: 0,
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let scopes = store
        .validation_registration_scopes(
            ValidationRegistrationScopeQuery {
                registration: &original,
                reserved_bytes: 0,
                previous_source_bytes: original.source_bytes_used(),
                previous_visits: original.reference_visits(),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    assert!(scopes.all_test().observations().is_empty());
    let old_rows = super::super::super::observations::store_for_upgrade(pool, &scopes).await;
    let before = revision(pool).await;
    // Real commit on the actual writer's connection, then cancellation before its response read.
    let cancelled = Arc::new(AtomicBool::new(false));
    let flag = cancelled.clone();
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .after_release(move |connection, _| {
            let flag = flag.clone();
            Box::pin(async move {
                let committed: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM validation_holdout_start WHERE job_id=$1)",
                )
                .bind(old_id)
                .fetch_one(connection)
                .await?;
                if committed {
                    flag.store(true, Ordering::SeqCst);
                }
                Ok(true)
            })
        })
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap();
    let interrupted = PgStore::for_fixtures(one.clone());
    let result = interrupted
        .validation_first_evaluation(query(old_id, Action::Start), &|| {
            if cancelled.load(Ordering::SeqCst) {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .await;
    assert!(matches!(result, Err(AppError::WorkTimeout)), "{result:?}");
    assert!(cancelled.load(Ordering::SeqCst));
    assert_eq!(revision(pool).await, before + 1);
    one.close().await;
    let committed = state(pool, old_id).await;
    assert_eq!(
        &committed[..3],
        old_rows.iter().map(|v| json!(v)).collect::<Vec<_>>()
    );
    let retry = start(&store, old_id).await;
    assessment(&retry);
    assert!(retry.scopes().all_test().observations().is_empty());
    assert_eq!(state(pool, old_id).await, committed);
    assert_eq!(revision(pool).await, before + 1);
    assert_eq!(state(pool, id).await, saved);
    assert_eq!(state(pool, terminal_id).await, untouched);
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT state FROM m1_job WHERE id=$1")
            .bind(terminal_id)
            .fetch_one(pool)
            .await
            .unwrap(),
        "cancelled"
    );
    println!(
        "actual atomic Start: new nonempty and original empty scope, full rollback, concurrent idempotency, terminal preservation, and post-commit response loss passed"
    );
    let protected = left.scopes().all_test().observations().to_vec();
    // All earlier assertions are complete. Release their full first records and
    // JSON copies before the independent concurrency/resource cases read history.
    drop((
        left,
        right,
        retry,
        original,
        scopes,
        saved,
        committed,
        old_rows,
        first_assessment,
    ));
    // Keep the existing fixture's default-stack frame bounded as these cases grow.
    Box::pin(competition::exercise(
        pool,
        super::super::super::writes::renamed(registered, "first-race-left"),
        super::super::super::writes::renamed(registered, "first-race-right"),
        &protected,
    ))
    .await;
    Box::pin(publisher::exercise(
        pool,
        super::super::super::writes::renamed(registered, "first-publisher"),
        &protected,
    ))
    .await;
    Box::pin(boundaries::exercise(
        pool,
        super::super::super::writes::renamed(registered, "first-boundaries"),
        &protected,
    ))
    .await;
}
