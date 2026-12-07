//! Synthetic actual publications; queries preserve clocks, full populations and fixed prefixes.
use super::*;
use chrono::Duration;
use dx::application::{
    comparison_queries::{ComparisonQueryRepository, ComparisonReadContext, ComparisonViewRequest},
    comparison_runs::{ComparisonRegistration, ComparisonRepository},
};
use serde_json::Value;

async fn registered(pool: &PgPool) -> (PgStore, ComparisonRegistration) {
    // GDB located overflow in comparison creation before the first query. Keep
    // the actual multi-stage fixture on its own executor frame, as research queries do.
    let pool = pool.clone();
    tokio::spawn(async move {
        let (store, req) = super::comparison_registration::ready(&pool).await;
        let id = store.create_comparison_job(&req).await.unwrap().id;
        let reg = store.comparison_registration(id).await.unwrap();
        (store, reg)
    })
    .await
    .unwrap()
}
fn request(reg: &ComparisonRegistration) -> ComparisonViewRequest {
    ComparisonViewRequest {
        job_id: reg.job_id(),
        read_as_of: reg.registered_at() + Duration::days(1),
        through_units: None,
    }
}
async fn complete(store: &PgStore, id: Uuid) {
    let (_send, stop) = watch::channel(false);
    run_m1_worker(store, &FrozenEvidenceOnly, stop, true, Some(id))
        .await
        .unwrap();
    assert_eq!(store.m1_job(id).await.unwrap().state, "succeeded");
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_query_view_exact_clocks_fixed_prefix_and_original_label_cutoffs(pool: PgPool) {
    let (store, reg) = registered(&pool).await;
    let mut req = request(&reg);
    let empty = store.comparison_view(&req).await.unwrap();
    assert!(empty.partial && empty.units.is_empty());
    assert_eq!(empty.published_prediction_samples, 0);
    assert!(empty.original.counts.registered > 0);
    req.read_as_of = reg.registered_at() - Duration::microseconds(1);
    assert_eq!(
        store.comparison_view(&req).await.unwrap_err().code(),
        "context_conflict"
    );
    req.read_as_of = reg.registered_at();
    assert!(store.comparison_view(&req).await.unwrap().units.is_empty());
    req = request(&reg);
    complete(&store, reg.job_id()).await;
    let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let full = store.comparison_view(&req).await.unwrap();
    full.validate().unwrap();
    assert!(!full.partial);
    assert_eq!(full.units.len(), reg.header().plan().units().len());
    assert_eq!(
        full.published_prediction_samples,
        full.original.counts.registered
    );
    assert_eq!(full.original, *reg.header().original());
    for (i, unit) in full.units.iter().enumerate() {
        req.read_as_of = unit.available_at;
        assert_eq!(
            store.comparison_view(&req).await.unwrap().units.len(),
            i + 1
        );
        req.read_as_of -= Duration::microseconds(1);
        assert_eq!(store.comparison_view(&req).await.unwrap().units.len(), i);
    }
    for n in [0, 1, full.units.len() - 1, full.units.len()] {
        let mut prefix = request(&reg);
        prefix.through_units = Some(n);
        let selected = store.comparison_view(&prefix).await.unwrap();
        assert_eq!(selected.units, full.units[..n]);
        assert_eq!(selected.partial, n < full.units.len());
        assert_eq!(
            store
                .comparison_fixed_view(&selected.context)
                .await
                .unwrap(),
            selected
        );
    }
    assert_eq!(
        store.comparison_fixed_view(&empty.context).await.unwrap(),
        empty
    );
    let mut later = request(&reg);
    later.read_as_of += Duration::days(365);
    let later = store.comparison_view(&later).await.unwrap();
    assert_eq!(later.original, full.original);
    assert_eq!(later.cohorts, full.cohorts);
    assert_eq!(later.configuration, full.configuration);
    assert_eq!(later.units, full.units);
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        facts
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_query_view_empty_population_still_has_seven_models_and_summary(pool: PgPool) {
    let (store, original) = super::comparison_model_persistence::empty_source(&pool).await;
    let id = store
        .create_comparison_job(&super::comparison_samples::request(&original))
        .await
        .unwrap()
        .id;
    let reg = store.comparison_registration(id).await.unwrap();
    let empty = store.comparison_view(&request(&reg)).await.unwrap();
    assert!(empty.partial);
    assert_eq!(empty.plan.units().len(), 8);
    complete(&store, id).await;
    let full = store.comparison_view(&request(&reg)).await.unwrap();
    assert!(!full.partial);
    assert_eq!(full.original.counts.registered, 0);
    assert_eq!(full.published_prediction_samples, 0);
    assert_eq!(full.units.len(), 8);
    assert_eq!(
        store.comparison_fixed_view(&empty.context).await.unwrap(),
        empty
    );
    assert_eq!(
        store.comparison_fixed_view(&full.context).await.unwrap(),
        full
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_query_view_cancelled_prefix_on_single_read_only_connection(pool: PgPool) {
    let (store, reg, _) = super::comparison_model_persistence::ready(&pool).await;
    let view = store.comparison_view(&request(&reg)).await.unwrap();
    assert_eq!(view.units.len(), 1);
    assert!(view.partial);
    store.cancel_m1(reg.job_id()).await.unwrap();
    let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(single.clone());
    assert_eq!(
        reader.comparison_fixed_view(&view.context).await.unwrap(),
        view
    );
    assert_eq!(
        reader.m1_job(reg.job_id()).await.unwrap().state,
        "cancelled"
    );
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        facts
    );
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_query_view_rejects_forged_context_and_unavailable_prefix(pool: PgPool) {
    let (store, reg) = registered(&pool).await;
    let req = request(&reg);
    let view = store.comparison_view(&req).await.unwrap();
    for key in [
        "build_fingerprint",
        "business_hash",
        "header_hash",
        "rule_hash",
        "view_hash",
    ] {
        let mut json = serde_json::to_value(&view.context).unwrap();
        json[key] = Value::String("0".repeat(64));
        let context: ComparisonReadContext = serde_json::from_value(json).unwrap();
        assert_eq!(
            store
                .comparison_fixed_view(&context)
                .await
                .unwrap_err()
                .code(),
            "context_conflict",
            "{key}"
        );
    }
    for n in [1, 776, 777, usize::MAX] {
        let mut prefix = req.clone();
        prefix.through_units = Some(n);
        assert_eq!(
            store.comparison_view(&prefix).await.unwrap_err().code(),
            "context_conflict"
        );
    }
    for key in ["label_read_as_of", "partitions", "target"] {
        let mut json = serde_json::to_value(&req).unwrap();
        json[key] = Value::Null;
        assert!(serde_json::from_value::<ComparisonViewRequest>(json).is_err());
    }
    let mut context = view.context.clone();
    context.read_as_of += Duration::seconds(1);
    assert_eq!(
        store
            .comparison_fixed_view(&context)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    context = view.context.clone();
    context.registered_at -= Duration::microseconds(1);
    assert_eq!(
        store
            .comparison_fixed_view(&context)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    // A future query clock cannot legitimize a physically future registration,
    // even before the first publication exists.
    fault(
        &pool,
        "UPDATE m1_job SET created_at=clock_timestamp()+interval '1 hour' WHERE id=$1",
        reg.job_id(),
    )
    .await;
    assert_eq!(
        store.comparison_view(&req).await.unwrap_err().code(),
        "context_conflict"
    );
    fault(
        &pool,
        &format!(
            "UPDATE m1_job SET created_at='{}' WHERE id=$1",
            reg.registered_at().to_rfc3339()
        ),
        reg.job_id(),
    )
    .await;
    assert_eq!(
        store.comparison_fixed_view(&view.context).await.unwrap(),
        view
    );
}

async fn fault(pool: &PgPool, sql: &str, id: Uuid) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}
async fn snapshot(pool: &PgPool, table: &str, id: Uuid) -> Vec<Value> {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT to_jsonb(x) FROM {table} x WHERE job_id=$1"
    )))
    .bind(id)
    .fetch_all(pool)
    .await
    .unwrap()
}
async fn restore(pool: &PgPool, table: &str, id: Uuid, original: &[Value]) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DELETE FROM {table} WHERE job_id=$1"
    )))
    .bind(id)
    .execute(&mut *tx)
    .await
    .unwrap();
    for row in original {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO {table} SELECT * FROM jsonb_populate_record(NULL::{table},$1)"
        )))
        .bind(row)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_query_view_missing_later_publications_cannot_hide_behind_zero_prefix(
    pool: PgPool,
) {
    let (store, reg) = registered(&pool).await;
    complete(&store, reg.job_id()).await;
    let mut req = request(&reg);
    req.through_units = Some(0);
    let view = store.comparison_view(&req).await.unwrap();
    for table in [
        "comparison_model",
        "comparison_result",
        "comparison_result_model",
        "comparison_prediction_batch",
        "comparison_prediction_model",
        "m1_committed_unit",
        "m1_attempt",
        "comparison_training",
    ] {
        let original = snapshot(&pool, table, reg.job_id()).await;
        assert!(!original.is_empty(), "{table}");
        fault(
            &pool,
            &format!("DELETE FROM {table} WHERE job_id=$1"),
            reg.job_id(),
        )
        .await;
        assert_eq!(
            store
                .comparison_fixed_view(&view.context)
                .await
                .unwrap_err()
                .code(),
            "context_conflict",
            "{table}"
        );
        restore(&pool, table, reg.job_id(), &original).await;
        assert_eq!(
            store.comparison_fixed_view(&view.context).await.unwrap(),
            view
        );
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_query_view_rejects_publication_clock_owner_and_training_clock_damage(
    pool: PgPool,
) {
    let (store, reg) = registered(&pool).await;
    complete(&store, reg.job_id()).await;
    let view = store.comparison_view(&request(&reg)).await.unwrap();
    for (table, set) in [
        (
            "comparison_model",
            "content=jsonb_set(content,'{unit,content_hash}',to_jsonb(repeat('a',64)))",
        ),
        (
            "comparison_model",
            "owner_token='00000000-0000-0000-0000-000000000001'",
        ),
        (
            "comparison_model",
            "committed_at=clock_timestamp()+interval '1 day'",
        ),
        (
            "comparison_model",
            "committed_at=committed_at-interval '1 day'",
        ),
        (
            "m1_committed_unit",
            "committed_at=clock_timestamp()+interval '1 day'",
        ),
        (
            "comparison_training",
            "committed_at=clock_timestamp()+interval '1 day'",
        ),
        (
            "comparison_training",
            "committed_at=committed_at-interval '1 day'",
        ),
    ] {
        let original = snapshot(&pool, table, reg.job_id()).await;
        fault(
            &pool,
            &format!("UPDATE {table} SET {set} WHERE job_id=$1"),
            reg.job_id(),
        )
        .await;
        let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
        assert_eq!(
            store
                .comparison_fixed_view(&view.context)
                .await
                .unwrap_err()
                .code(),
            "context_conflict",
            "{table}: {set}"
        );
        assert_eq!(
            super::comparison_worker::facts(&pool, reg.job_id()).await,
            facts
        );
        restore(&pool, table, reg.job_id(), &original).await;
        assert_eq!(
            store.comparison_fixed_view(&view.context).await.unwrap(),
            view
        );
    }
}
