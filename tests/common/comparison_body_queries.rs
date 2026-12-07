//! Full fixed-context bodies from actual synthetic PostgreSQL publications.
use super::*;
use dx::{
    application::{
        comparison_body_queries::{read_comparison_model, read_comparison_summary},
        comparison_model::freeze_comparison_model,
        comparison_model_persistence::ComparisonModelRepository,
        comparison_queries::{ComparisonQueryRepository, ComparisonView, ComparisonViewRequest},
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        comparison_summary_preparation::prepare_comparison_summary,
        comparison_summary_publication::ComparisonSummaryReadRepository,
    },
    domain::research_capabilities::ResearchBaseline,
};
use serde_json::Value;

fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}
pub(super) async fn view(store: &PgStore, id: Uuid) -> ComparisonView {
    store
        .comparison_view(&ComparisonViewRequest {
            job_id: id,
            read_as_of: chrono::DateTime::from_timestamp_micros(
                chrono::Utc::now().timestamp_micros(),
            )
            .unwrap(),
            through_units: None,
        })
        .await
        .unwrap()
}
pub(super) async fn ready(pool: &PgPool) -> (PgStore, ComparisonRegistration, ComparisonView) {
    let pool = pool.clone();
    tokio::spawn(async move {
        let (store, req) = super::comparison_registration::ready(&pool).await;
        let id = store.create_comparison_job(&req).await.unwrap().id;
        let (_send, stop) = watch::channel(false);
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
            .await
            .unwrap();
        assert_eq!(store.m1_job(id).await.unwrap().state, "succeeded");
        let reg = store.comparison_registration(id).await.unwrap();
        let view = view(&store, id).await;
        (store, reg, view)
    })
    .await
    .unwrap()
}
async fn stored(pool: &PgPool, table: &str, id: Uuid, extra: &str) -> Value {
    sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT content FROM {table} WHERE job_id=$1 {extra}"
    )))
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap()
}
pub(super) async fn readonly(pool: &PgPool) -> PgPool {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap()
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_body_query_seven_models_and_summary_preserve_complete_bodies(pool: PgPool) {
    let (store, reg, view) = ready(&pool).await;
    let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let old = super::research_registration::old_products(&pool).await;
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    let train = stored(&pool, "comparison_training", reg.job_id(), "").await;
    for baseline in ResearchBaseline::ALL {
        let expected = stored(
            &pool,
            "comparison_model",
            reg.job_id(),
            &format!("AND baseline='{baseline:?}'"),
        )
        .await;
        let actual = read_comparison_model(&store, &view.context, baseline, &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(value(actual.training.training()), train);
        assert_eq!(value(&actual.model.model()), expected["model"]);
        assert_eq!(
            actual.index.content_hash,
            expected["content_hash"].as_str().unwrap()
        );
        assert_eq!(value(&actual.index.unit), expected["unit"]);
        assert_eq!(actual.context, view.context);
        let repeated = read_comparison_model(&store, &view.context, baseline, &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(
            serde_json::to_vec(&actual).unwrap(),
            serde_json::to_vec(&repeated).unwrap()
        );
    }
    let expected = stored(&pool, "comparison_result", reg.job_id(), "").await;
    let mut actual = read_comparison_summary(&store, &view.context, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(value(&actual.summary), expected);
    assert_eq!(
        actual.summary.detection().declared_sample_count(),
        view.original.counts.registered
    );
    assert_eq!(actual.summary.detection().detectors().len(), 8);
    assert!(!actual.summary.detection().research_eligible());
    super::validation_discovery::assert_summary(&pool, &view, &mut actual).await;
    super::validation_comparison_original::assert_complete(&pool, &actual).await;
    let single = readonly(&pool).await;
    let repeated =
        read_comparison_summary(&PgStore::new(single.clone()), &view.context, &|| Ok(()))
            .await
            .unwrap();
    assert_eq!(
        serde_json::to_vec(&actual).unwrap(),
        serde_json::to_vec(&repeated).unwrap()
    );
    single.close().await;
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        facts
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_body_query_partial_models_stay_hidden_after_later_commit_and_cancel(
    pool: PgPool,
) {
    let p = pool.clone();
    let (store, reg, train) =
        tokio::spawn(async move { super::comparison_model_persistence::ready(&p).await })
            .await
            .unwrap();
    let stats = view(&store, reg.job_id()).await;
    assert_eq!(
        read_comparison_model(&store, &stats.context, ResearchBaseline::B0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    let mut lease = store
        .claim_comparison_model(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    let mut original = None;
    for baseline in [ResearchBaseline::B0, ResearchBaseline::B1] {
        let prepared = super::comparison_model_persistence::prepare(&store, &reg, baseline).await;
        let frozen =
            freeze_comparison_model(&reg, &train, prepared.input(), 0, &|| Ok(())).unwrap();
        lease.job = store
            .commit_comparison_model(&lease, &reg, &train, &frozen, 0)
            .await
            .unwrap();
        let current = view(&store, reg.job_id()).await;
        let actual = read_comparison_model(&store, &current.context, baseline, &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(value(&actual.model.model()), value(&frozen.model()));
        assert_eq!(
            read_comparison_summary(&store, &current.context, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "not_found"
        );
        if baseline == ResearchBaseline::B0 {
            original = Some((current, serde_json::to_vec(&actual).unwrap()));
        }
    }
    let (first, body) = original.unwrap();
    assert_eq!(
        read_comparison_model(&store, &first.context, ResearchBaseline::B1, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    store.cancel_m1(reg.job_id()).await.unwrap();
    let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let single = readonly(&pool).await;
    let actual = read_comparison_model(
        &PgStore::new(single.clone()),
        &first.context,
        ResearchBaseline::B0,
        &|| Ok(()),
    )
    .await
    .unwrap();
    assert_eq!(body, serde_json::to_vec(&actual).unwrap());
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        facts
    );
    single.close().await;
    Box::pin(super::validation_input_reads::assert_cancelled_partial(
        &pool, &store, &first,
    ))
    .await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_body_query_empty_keeps_all_models_and_zero_summary(pool: PgPool) {
    let p = pool.clone();
    let (store, id) = tokio::spawn(async move {
        let (store, original) = super::comparison_model_persistence::empty_source(&p).await;
        let id = store
            .create_comparison_job(&super::comparison_samples::request(&original))
            .await
            .unwrap()
            .id;
        let (_send, stop) = watch::channel(false);
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
            .await
            .unwrap();
        (store, id)
    })
    .await
    .unwrap();
    let view = view(&store, id).await;
    assert_eq!(view.units.len(), 8);
    for baseline in ResearchBaseline::ALL {
        let model = read_comparison_model(&store, &view.context, baseline, &|| Ok(()))
            .await
            .unwrap();
        assert_eq!(model.training.training().registered_samples(), 0);
        assert_eq!(
            value(&model.model.model()),
            stored(
                &pool,
                "comparison_model",
                id,
                &format!("AND baseline='{baseline:?}'")
            )
            .await["model"]
        );
    }
    let mut result = read_comparison_summary(&store, &view.context, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        value(&result.summary),
        stored(&pool, "comparison_result", id, "").await
    );
    assert_eq!(result.summary.detection().declared_sample_count(), 0);
    assert_eq!(result.summary.detection().detectors().len(), 8);
    super::validation_discovery::assert_summary(&pool, &view, &mut result).await;
    super::validation_comparison_original::assert_complete(&pool, &result).await;
    super::validation_retrospective_sources::assert_empty(&pool, &view).await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_body_query_exact_result_boundary_context_and_cancellation(pool: PgPool) {
    let (store, reg, full) = ready(&pool).await;
    let mut request = full.context.request().unwrap();
    request.through_units = None;
    request.read_as_of =
        full.units.last().unwrap().available_at - chrono::Duration::microseconds(1);
    let earlier = store.comparison_view(&request).await.unwrap();
    assert!(earlier.partial);
    assert_eq!(
        read_comparison_summary(&store, &earlier.context, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "not_found"
    );
    request.read_as_of += chrono::Duration::microseconds(1);
    let exact = store.comparison_view(&request).await.unwrap();
    assert_eq!(
        value(
            &read_comparison_summary(&store, &exact.context, &|| Ok(()))
                .await
                .unwrap()
                .summary
        ),
        stored(&pool, "comparison_result", reg.job_id(), "").await
    );
    let mut mixed = full.context.clone();
    mixed.header_hash = "0".repeat(64);
    assert_eq!(
        read_comparison_model(&store, &mixed, ResearchBaseline::B0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        read_comparison_summary(&store, &mixed, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
    let stop = || Err(dx::application::error::AppError::WorkTimeout);
    assert_eq!(
        read_comparison_model(&store, &full.context, ResearchBaseline::B0, &stop)
            .await
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    assert_eq!(
        read_comparison_summary(&store, &full.context, &stop)
            .await
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    assert_eq!(
        super::comparison_worker::facts(&pool, reg.job_id()).await,
        facts
    );
}

pub(super) async fn damage(
    pool: &PgPool,
    id: Uuid,
    table: &str,
    condition: &str,
    set: &str,
) -> Value {
    let original: Value = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "SELECT to_jsonb(x) FROM {table} x WHERE job_id=$1 {condition}"
    )))
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    let sql = if set.is_empty() {
        format!("DELETE FROM {table} WHERE job_id=$1 {condition}")
    } else {
        format!("UPDATE {table} SET {set} WHERE job_id=$1 {condition}")
    };
    assert_eq!(
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
    tx.commit().await.unwrap();
    original
}
pub(super) async fn repair(pool: &PgPool, id: Uuid, table: &str, condition: &str, original: Value) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "DELETE FROM {table} WHERE job_id=$1 {condition}"
    )))
    .bind(id)
    .execute(&mut *tx)
    .await
    .unwrap();
    let columns:String=sqlx::query_scalar("SELECT string_agg(quote_ident(attname),',' ORDER BY attnum) FROM pg_attribute WHERE attrelid=$1::text::regclass AND attnum>0 AND NOT attisdropped AND attgenerated=''").bind(table).fetch_one(&mut *tx).await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("INSERT INTO {table}({columns}) SELECT {columns} FROM jsonb_populate_record(NULL::{table},$1)"))).bind(original).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_body_query_model_same_root_and_original_sources_are_rechecked(pool: PgPool) {
    let (store, reg, view) = ready(&pool).await;
    for (table, condition, set, baseline) in [
        (
            "comparison_model",
            "AND baseline='B0'",
            "content=jsonb_set(content,'{model,prepared,model,random_seed}',to_jsonb('ffffffffffffffff'::text))",
            ResearchBaseline::B0,
        ),
        (
            "comparison_training",
            "",
            "content=content||'{\"unexpected\":true}'::jsonb",
            ResearchBaseline::B0,
        ),
        (
            "comparison_statistics_batch",
            "AND ordinal=0",
            "content=content||'{\"unexpected\":true}'::jsonb",
            ResearchBaseline::B1,
        ),
        (
            "comparison_model",
            "AND baseline='B1'",
            "canonical_bytes=canonical_bytes+1",
            ResearchBaseline::B1,
        ),
    ] {
        let original = damage(&pool, reg.job_id(), table, condition, set).await;
        assert_eq!(
            store.comparison_fixed_view(&view.context).await.unwrap(),
            view,
            "directory must not pretend to check complete numeric bodies"
        );
        let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
        assert_eq!(
            read_comparison_model(&store, &view.context, baseline, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict",
            "{table}"
        );
        assert_eq!(
            super::comparison_worker::facts(&pool, reg.job_id()).await,
            facts
        );
        repair(&pool, reg.job_id(), table, condition, original).await;
        read_comparison_model(&store, &view.context, baseline, &|| Ok(()))
            .await
            .unwrap();
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_body_query_summary_same_root_and_actual_references_are_rechecked(pool: PgPool) {
    let (store, reg, view) = ready(&pool).await;
    for (table, condition, set) in [
        (
            "comparison_result",
            "",
            "content=jsonb_set(content,'{detection,detectors,0,total,all,registered}',to_jsonb(registered_samples+1))",
        ),
        ("comparison_result", "", "canonical_bytes=canonical_bytes+1"),
        (
            "comparison_result",
            "",
            "content=jsonb_set(content,'{model_publications}','null'::jsonb)",
        ),
        (
            "comparison_result_model",
            "AND baseline='B0'",
            "model_ordinal=999",
        ),
        (
            "comparison_result_prediction",
            "AND input_page=0",
            "prediction_ordinal=999",
        ),
        ("comparison_result_model", "AND baseline='B0'", ""),
        ("comparison_result_prediction", "AND input_page=0", ""),
    ] {
        let original = damage(&pool, reg.job_id(), table, condition, set).await;
        let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
        assert_eq!(
            read_comparison_summary(&store, &view.context, &|| Ok(()))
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
        repair(&pool, reg.job_id(), table, condition, original).await;
    }
    assert_eq!(
        value(
            &read_comparison_summary(&store, &view.context, &|| Ok(()))
                .await
                .unwrap()
                .summary
        ),
        stored(&pool, "comparison_result", reg.job_id(), "").await
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_body_query_summary_full_statistic_model_and_prediction_bodies_are_rechecked(
    pool: PgPool,
) {
    let (store, reg, view) = ready(&pool).await;
    for (table, condition) in [
        ("comparison_statistics_batch", "AND ordinal=0"),
        ("comparison_model", "AND baseline='B6'"),
        ("comparison_prediction_batch", "AND input_page=0"),
    ] {
        let original = damage(
            &pool,
            reg.job_id(),
            table,
            condition,
            "content=content||'{\"unexpected\":true}'::jsonb",
        )
        .await;
        assert_eq!(
            store.comparison_fixed_view(&view.context).await.unwrap(),
            view
        );
        let facts = super::comparison_worker::facts(&pool, reg.job_id()).await;
        assert_eq!(
            read_comparison_summary(&store, &view.context, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict",
            "{table}"
        );
        assert_eq!(
            super::comparison_worker::facts(&pool, reg.job_id()).await,
            facts
        );
        super::validation_comparison_original::assert_corrupt(&store, &view.context).await;
        repair(&pool, reg.job_id(), table, condition, original).await;
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_body_query_summary_publication_budget_and_missing_publication(pool: PgPool) {
    let (store, reg, view) = ready(&pool).await;
    let summary = prepare_comparison_summary(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    for reserved in [reg.request().rules.maximum_frozen_bytes, usize::MAX] {
        assert_eq!(
            store
                .comparison_summary_publication(&reg, &summary, reserved)
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let original = damage(&pool, reg.job_id(), "comparison_result", "", "").await;
    assert_eq!(
        store
            .comparison_summary_publication(&reg, &summary, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    repair(&pool, reg.job_id(), "comparison_result", "", original).await;
    let publication = store
        .comparison_summary_publication(&reg, &summary, 0)
        .await
        .unwrap();
    assert_eq!(
        value(&publication)["content_hash"],
        Value::String(view.units.last().unwrap().content_hash.clone())
    );
    assert_eq!(
        value(&publication)["receipt_committed_at"],
        value(&view.units.last().unwrap().available_at)
    );
}
