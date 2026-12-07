//! Storage-contract transactions only; the production writer is a separate task.
use super::*;
use dx::{
    application::{
        comparison_b0_preparation::prepare_comparison_b0,
        comparison_linear_preparation::prepare_comparison_candidates,
        comparison_model::{ComparisonModelInput, freeze_comparison_model},
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        comparison_statistics_persistence::ComparisonStatisticsRepository,
        comparison_statistics_preparation::prepare_comparison_statistics,
        comparison_statistics_restoration::restore_comparison_training,
        comparison_training::{ComparisonTraining, prepare_comparison_training},
        comparison_tuning_preparation::prepare_comparison_tuning,
    },
    domain::{m1_job::M1Lease, research_capabilities::ResearchBaseline},
};
use serde_json::Value;
fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}
async fn ready(pool: &PgPool) -> (PgStore, ComparisonRegistration, ComparisonTraining, M1Lease) {
    let (store, mut req) = super::comparison_registration::ready(pool).await;
    req.retry.lease_seconds = 300;
    let id = store.create_comparison_job(&req).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    let train = prepare_comparison_training(&store, &reg, &|| Ok(()))
        .await
        .unwrap();
    let batch = prepare_comparison_statistics(&store, &reg, &train, 0, &|| Ok(()))
        .await
        .unwrap();
    let mut lease = store
        .claim_comparison_statistics(id)
        .await
        .unwrap()
        .unwrap();
    lease.job = store
        .commit_comparison_statistics(&lease, &reg, &train, &batch)
        .await
        .unwrap();
    (store, reg, train, lease)
}
async fn insert(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    lease: &M1Lease,
    body: &Value,
) -> Result<(), sqlx::Error> {
    let text = serde_json::to_string(body).unwrap();
    sqlx::query("INSERT INTO comparison_model(job_id,ordinal,baseline,generation,owner_token,registered_samples,header_hash,training_hash,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11::text::jsonb)")
        .bind(lease.job.id).bind(body["unit"]["ordinal"].as_i64().unwrap() as i32).bind(body["baseline"].as_str().unwrap()).bind(lease.job.generation).bind(lease.owner_token)
        .bind(body["registered_samples"].as_i64().unwrap() as i32).bind(body["header_hash"].as_str().unwrap()).bind(body["training_hash"].as_str().unwrap()).bind(body["content_hash"].as_str().unwrap()).bind(text.len() as i32).bind(text).execute(&mut **tx).await?;
    Ok(())
}
async fn advance(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    lease: &M1Lease,
    ordinal: i32,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation) VALUES($1,$2,$3)")
        .bind(lease.job.id)
        .bind(ordinal)
        .bind(lease.job.generation)
        .execute(&mut **tx)
        .await?;
    sqlx::query("UPDATE m1_job SET checkpoint=$2,last_progress_at=clock_timestamp() WHERE id=$1")
        .bind(lease.job.id)
        .bind(ordinal + 1)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
async fn commit(pool: &PgPool, lease: &M1Lease, body: &Value) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    insert(&mut tx, lease, body).await?;
    advance(
        &mut tx,
        lease,
        body["unit"]["ordinal"].as_i64().unwrap() as i32,
    )
    .await?;
    tx.commit().await
}
async fn facts(pool: &PgPool, id: Uuid) -> Vec<String> {
    let mut v = super::comparison_linear_preparation::facts(pool, id).await;
    v.extend(sqlx::query_scalar::<_,String>("SELECT 'model|'||to_jsonb(m)::text FROM comparison_model m WHERE job_id=$1 ORDER BY ordinal").bind(id).fetch_all(pool).await.unwrap());
    v
}
async fn b0(store: &PgStore, reg: &ComparisonRegistration, train: &ComparisonTraining) -> Value {
    let prepared = prepare_comparison_b0(store, reg, 0, &|| Ok(()))
        .await
        .unwrap();
    value(
        &freeze_comparison_model(
            reg,
            train,
            ComparisonModelInput::B0 {
                prepared: &prepared,
            },
            0,
            &|| Ok(()),
        )
        .unwrap(),
    )
}
async fn linear(
    store: &PgStore,
    reg: &ComparisonRegistration,
    train: &ComparisonTraining,
    baseline: ResearchBaseline,
) -> Value {
    let candidates = prepare_comparison_candidates(store, reg, baseline, 0, &|| Ok(()))
        .await
        .unwrap();
    let tuning = prepare_comparison_tuning(store, reg, &candidates, 0, &|| Ok(()))
        .await
        .unwrap();
    let model = freeze_comparison_model(
        reg,
        train,
        ComparisonModelInput::Linear {
            candidates: &candidates,
            tuning: &tuning,
        },
        0,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        model.registered_samples(),
        reg.header().plan().registered_samples()
    );
    model.validate_context(reg, train).unwrap();
    assert_eq!(
        value(&model),
        value(
            &freeze_comparison_model(
                reg,
                train,
                ComparisonModelInput::Linear {
                    candidates: &candidates,
                    tuning: &tuning
                },
                0,
                &|| Ok(())
            )
            .unwrap()
        )
    );
    value(&model)
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_storage_complete_seven_models_keep_original_bodies_and_prefix(
    pool: PgPool,
) {
    let (store, reg, train, lease) = ready(&pool).await;
    let old = super::research_registration::old_products(&pool).await;
    let training = restore_comparison_training(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    for baseline in ResearchBaseline::ALL {
        let body = if baseline == ResearchBaseline::B0 {
            b0(&store, &reg, &train).await
        } else {
            linear(&store, &reg, &train, baseline).await
        };
        commit(&pool, &lease, &body).await.unwrap();
        let saved: Value = sqlx::query_scalar(
            "SELECT content FROM comparison_model WHERE job_id=$1 AND baseline=$2",
        )
        .bind(reg.job_id())
        .bind(format!("{baseline:?}"))
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(saved, body);
        let current = store.m1_job(reg.job_id()).await.unwrap();
        assert_eq!(
            current.checkpoint,
            body["unit"]["ordinal"].as_u64().unwrap() as usize + 1
        );
        assert_eq!(current.state, "running");
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM comparison_model WHERE job_id=$1")
            .bind(reg.job_id())
            .fetch_one(&pool)
            .await
            .unwrap(),
        7
    );
    assert_eq!(
        value(
            &restore_comparison_training(&store, &reg, 0, &|| Ok(()))
                .await
                .unwrap()
        ),
        value(&training)
    );
    let before = facts(&pool, reg.job_id()).await;
    for statement in [
        "UPDATE comparison_model SET content_hash=repeat('f',64) WHERE job_id=$1",
        "DELETE FROM comparison_model WHERE job_id=$1",
    ] {
        assert_eq!(
            sqlx::query(statement)
                .bind(reg.job_id())
                .execute(&pool)
                .await
                .unwrap_err()
                .as_database_error()
                .unwrap()
                .code()
                .as_deref(),
            Some("55000")
        );
    }
    assert!(
        sqlx::query("UPDATE m1_job SET checkpoint=checkpoint+1 WHERE id=$1")
            .bind(reg.job_id())
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(sqlx::query("UPDATE m1_job SET checkpoint=total_units,state='succeeded',owner_token=NULL,lease_until=NULL WHERE id=$1").bind(reg.job_id()).execute(&pool).await.is_err());
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    assert_eq!(super::research_registration::old_products(&pool).await, old);
    store.cancel_m1(reg.job_id()).await.unwrap();
    assert_eq!(
        value(
            &restore_comparison_training(&store, &reg, 0, &|| Ok(()))
                .await
                .unwrap()
        ),
        value(&training)
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_storage_requires_same_transaction_receipt_and_live_owner(pool: PgPool) {
    let (store, reg, train, lease) = ready(&pool).await;
    let body = b0(&store, &reg, &train).await;
    let ordinal = body["unit"]["ordinal"].as_i64().unwrap() as i32;
    let before = facts(&pool, reg.job_id()).await;
    let mut tx = pool.begin().await.unwrap();
    insert(&mut tx, &lease, &body).await.unwrap();
    assert!(tx.commit().await.is_err());
    let mut tx = pool.begin().await.unwrap();
    advance(&mut tx, &lease, ordinal).await.unwrap();
    assert!(tx.commit().await.is_err());
    let mut tx = pool.begin().await.unwrap();
    insert(&mut tx, &lease, &body).await.unwrap();
    sqlx::query("INSERT INTO m1_committed_unit(job_id,ordinal,generation) VALUES($1,$2,$3)")
        .bind(reg.job_id())
        .bind(ordinal)
        .bind(lease.job.generation)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert!(tx.commit().await.is_err());
    let other = M1Lease {
        job: lease.job.clone(),
        owner_token: Uuid::new_v4(),
    };
    assert!(commit(&pool, &other, &body).await.is_err());
    let skip = linear(&store, &reg, &train, ResearchBaseline::B1).await;
    assert!(commit(&pool, &lease, &skip).await.is_err());
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(reg.job_id())
        .execute(&pool)
        .await
        .unwrap();
    let expired = facts(&pool, reg.job_id()).await;
    assert!(commit(&pool, &lease, &body).await.is_err());
    assert_eq!(facts(&pool, reg.job_id()).await, expired);
    store.cancel_m1(reg.job_id()).await.unwrap();
    let cancelled = facts(&pool, reg.job_id()).await;
    assert!(commit(&pool, &lease, &body).await.is_err());
    assert_eq!(facts(&pool, reg.job_id()).await, cancelled);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_storage_rejects_missing_candidates_changed_sources_and_denominators(
    pool: PgPool,
) {
    let (store, reg, train, lease) = ready(&pool).await;
    let good = b0(&store, &reg, &train).await;
    for path in [
        "version",
        "model.prepared.input_page_hashes",
        "model.prepared.model.target",
        "model.prepared.model.training_pool",
        "model.prepared.model.random_seed",
    ] {
        let mut bad = good.clone();
        remove(&mut bad, path);
        assert!(
            commit(&pool, &lease, &bad).await.is_err(),
            "accepted missing {path}"
        );
    }
    commit(&pool, &lease, &good).await.unwrap();
    let good = linear(&store, &reg, &train, ResearchBaseline::B1).await;
    let before = facts(&pool, reg.job_id()).await;
    for path in [
        "model.candidates.batches",
        "model.candidates.training_publication",
        "model.tuning.input_page_hashes",
        "model.tuning.candidates_hash",
        "model.tuning.result.selection.model_hash",
        "model.candidates.result.candidates.candidates",
        "model.candidates.result.statistics.training.sum_xx",
        "model.candidates.result.candidates.scaler",
        "model.tuning.result.selection.used_samples",
    ] {
        let mut bad = good.clone();
        remove(&mut bad, path);
        assert!(
            commit(&pool, &lease, &bad).await.is_err(),
            "accepted missing {path}"
        );
    }
    for variant in 0..6 {
        let mut bad = good.clone();
        match variant {
            0 => bad["model"]["candidates"]["batches"][0]["publication"]["generation"] = 99.into(),
            1 => bad["model"]["candidates"]["batches"][0]["samples"] = 0.into(),
            2 => {
                bad["model"]["candidates"]["result"]["candidates"]["candidates"][0]["penalty"] =
                    "999".into()
            }
            3 => bad["model"]["tuning"]["result"]["selection"]["used_samples"] = 1.into(),
            4 => bad["model"]["tuning"]["input_page_hashes"][0] = "f".repeat(64).into(),
            _ => {
                bad["model"]["candidates"]["batches"][0]["model"]["statistics_hash"] =
                    "f".repeat(64).into()
            }
        }
        assert!(
            commit(&pool, &lease, &bad).await.is_err(),
            "accepted changed variant {variant}"
        );
    }
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    commit(&pool, &lease, &good).await.unwrap();
}
fn remove(body: &mut Value, path: &str) {
    let mut keys = path.split('.').peekable();
    let mut at = body;
    while let Some(key) = keys.next() {
        if keys.peek().is_none() {
            at.as_object_mut().unwrap().remove(key);
        } else {
            at = at.get_mut(key).unwrap();
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_freeze_rejects_cross_context_budget_and_cancellation(pool: PgPool) {
    use dx::application::error::AppError;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let (store, reg, train, _) = ready(&pool).await;
    let b0 = prepare_comparison_b0(&store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    let candidates =
        prepare_comparison_candidates(&store, &reg, ResearchBaseline::B1, 0, &|| Ok(()))
            .await
            .unwrap();
    let tuning = prepare_comparison_tuning(&store, &reg, &candidates, 0, &|| Ok(()))
        .await
        .unwrap();
    let other_candidates =
        prepare_comparison_candidates(&store, &reg, ResearchBaseline::B2, 0, &|| Ok(()))
            .await
            .unwrap();
    assert_eq!(
        freeze_comparison_model(
            &reg,
            &train,
            ComparisonModelInput::Linear {
                candidates: &other_candidates,
                tuning: &tuning
            },
            0,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
    let before = facts(&pool, reg.job_id()).await;
    for input in [
        ComparisonModelInput::B0 { prepared: &b0 },
        ComparisonModelInput::Linear {
            candidates: &candidates,
            tuning: &tuning,
        },
    ] {
        let a = freeze_comparison_model(&reg, &train, input, 1024, &|| Ok(())).unwrap();
        assert_eq!(
            a.registered_samples(),
            reg.header().plan().registered_samples()
        );
        let calls = AtomicUsize::new(0);
        freeze_comparison_model(&reg, &train, input, 0, &|| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })
        .unwrap();
        let full = calls.load(Ordering::Relaxed);
        for stop in [0, full - 1] {
            calls.store(0, Ordering::Relaxed);
            assert_eq!(
                freeze_comparison_model(&reg, &train, input, 0, &|| {
                    if calls.fetch_add(1, Ordering::Relaxed) >= stop {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err()
                .code(),
                "work_timeout"
            );
        }
        for reserve in [reg.request().rules.maximum_frozen_bytes - 1024, usize::MAX] {
            assert_eq!(
                freeze_comparison_model(&reg, &train, input, reserve, &|| Ok(()))
                    .unwrap_err()
                    .code(),
                "capacity_exceeded"
            );
        }
    }
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    let mut req = reg.request().clone();
    req.intent_key = "synthetic-model-foreign".into();
    let id = store.create_comparison_job(&req).await.unwrap().id;
    let other = store.comparison_registration(id).await.unwrap();
    let other_train = prepare_comparison_training(&store, &other, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        freeze_comparison_model(
            &other,
            &train,
            ComparisonModelInput::B0 { prepared: &b0 },
            0,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
    assert_eq!(
        freeze_comparison_model(
            &reg,
            &other_train,
            ComparisonModelInput::B0 { prepared: &b0 },
            0,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
}

// Explicit schema-level owner setup in the owned test database. The product's
// model claim/writer port has not been implemented by this storage task.
async fn empty_owner(pool: &PgPool, store: &PgStore, id: Uuid) -> M1Lease {
    let owner = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("UPDATE m1_job SET state='running',generation=1,attempt_count=1,owner_token=$2,lease_until=clock_timestamp()+interval '300 seconds',heartbeat_at=clock_timestamp(),last_progress_at=clock_timestamp() WHERE id=$1 AND state='queued' AND generation=0").bind(id).bind(owner).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO m1_attempt(job_id,generation,owner_token) VALUES($1,1,$2)")
        .bind(id)
        .bind(owner)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    M1Lease {
        job: store.m1_job(id).await.unwrap(),
        owner_token: owner,
    }
}
pub(super) async fn assert_empty(
    pool: &PgPool,
    store: &PgStore,
    view: &dx::application::research_queries::ResearchView,
) {
    let mut req = super::comparison_samples::request(view);
    req.intent_key = "synthetic-model-empty-storage".into();
    req.retry.lease_seconds = 300;
    let id = store.create_comparison_job(&req).await.unwrap().id;
    let reg = store.comparison_registration(id).await.unwrap();
    assert_eq!(reg.header().plan().registered_samples(), 0);
    let train = prepare_comparison_training(store, &reg, &|| Ok(()))
        .await
        .unwrap();
    let first = b0(store, &reg, &train).await;
    let lease = empty_owner(pool, store, id).await;
    assert!(
        commit(pool, &lease, &first).await.is_err(),
        "first empty model requires original Train"
    );
    let mut tx = pool.begin().await.unwrap();
    super::comparison_statistics_persistence::insert_training(&mut tx, &lease, &value(&train))
        .await
        .unwrap();
    assert!(
        tx.commit().await.is_err(),
        "empty Train alone has no first model/receipt"
    );
    let mut tx = pool.begin().await.unwrap();
    super::comparison_statistics_persistence::insert_training(&mut tx, &lease, &value(&train))
        .await
        .unwrap();
    insert(&mut tx, &lease, &first).await.unwrap();
    advance(&mut tx, &lease, 0).await.unwrap();
    tx.commit().await.unwrap();
    let original = restore_comparison_training(store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(value(original.training()), value(&train));
    assert_eq!(original.publication().generation(), 1);
    for baseline in ResearchBaseline::ALL[1..].iter().copied() {
        let body = linear(store, &reg, &train, baseline).await;
        assert_eq!(body["registered_samples"], 0);
        assert!(body["model"]["candidates"]["training_publication"].is_null());
        commit(pool, &lease, &body).await.unwrap();
    }
    let counts:(i64,i64,i64,i64,i32)=sqlx::query_as("SELECT (SELECT count(*) FROM comparison_model WHERE job_id=$1),(SELECT count(*) FROM comparison_training WHERE job_id=$1),(SELECT count(*) FROM comparison_statistics_batch WHERE job_id=$1),(SELECT count(*) FROM m1_committed_unit WHERE job_id=$1),(SELECT checkpoint FROM m1_job WHERE id=$1)").bind(id).fetch_one(pool).await.unwrap();
    assert_eq!(counts, (7, 1, 0, 7, 7));
    assert_eq!(
        value(
            &restore_comparison_training(store, &reg, 0, &|| Ok(()))
                .await
                .unwrap()
        ),
        value(&original)
    );
    assert!(
        store
            .claim_comparison_statistics(id)
            .await
            .unwrap()
            .is_none()
    );
    store.cancel_m1(id).await.unwrap();
    assert_eq!(
        value(
            &restore_comparison_training(store, &reg, 0, &|| Ok(()))
                .await
                .unwrap()
        ),
        value(&original)
    );
}

#[sqlx::test(migrations = false)]
async fn comparison_model_storage_upgrade_preserves_full_old_statistics(pool: PgPool) {
    let dir = std::env::temp_dir().join(format!("dx-model-schema32-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    for e in std::fs::read_dir("migrations").unwrap() {
        let e = e.unwrap();
        let name = e.file_name();
        if name.to_str().unwrap()[..4].parse::<usize>().unwrap() <= 32 {
            std::fs::copy(e.path(), dir.join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(dir.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    let (store, reg, train, lease) = ready(&pool).await;
    store.end_m1(&lease, None).await.unwrap();
    let before = super::comparison_linear_preparation::facts(&pool, reg.job_id()).await;
    let registration = value(&reg);
    let old = super::research_registration::old_products(&pool).await;
    assert!(store.ready().await.is_err());
    for _ in 0..2 {
        dx::infrastructure::database::MIGRATOR
            .run(&pool)
            .await
            .unwrap();
    }
    store.ready().await.unwrap();
    assert_eq!(
        super::comparison_linear_preparation::facts(&pool, reg.job_id()).await,
        before
    );
    assert_eq!(
        value(&store.comparison_registration(reg.job_id()).await.unwrap()),
        registration
    );
    assert_eq!(
        value(
            restore_comparison_training(&store, &reg, 0, &|| Ok(()))
                .await
                .unwrap()
                .training()
        ),
        value(&train)
    );
    assert_eq!(super::research_registration::old_products(&pool).await, old);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_model_storage_keeps_explicit_synthetic_source_failure_without_fake_selection(
    pool: PgPool,
) {
    // Storage shape only: these injected failures do not claim the actual pages
    // caused overflow. The public restoration must reject them as computations.
    let (store, reg, training, statistics) =
        super::comparison_statistics_persistence::ready(&pool).await;
    let lease = store
        .claim_comparison_statistics(reg.job_id())
        .await
        .unwrap()
        .unwrap();
    let error = serde_json::json!({"code":"numerical_failure","field":"synthetic","reason":"synthetic storage-contract scaling overflow"});
    let mut train = value(&training);
    train["scales"]["B1"] = serde_json::json!({"status":"numerical_failure","error":error});
    root(&mut train);
    let mut batch = value(&statistics);
    batch["training_hash"] = train["content_hash"].clone();
    batch["models"]["B1"] =
        serde_json::json!({"status":"numerical_failure","stage":"scaling","error":error});
    root(&mut batch);
    let mut tx = pool.begin().await.unwrap();
    super::comparison_statistics_persistence::insert_training(&mut tx, &lease, &train)
        .await
        .unwrap();
    super::comparison_statistics_persistence::insert_batch(&mut tx, &lease, &batch)
        .await
        .unwrap();
    advance(&mut tx, &lease, 0).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        restore_comparison_training(&store, &reg, 0, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let mut first = b0(&store, &reg, &training).await;
    first["training_hash"] = train["content_hash"].clone();
    root(&mut first);
    commit(&pool, &lease, &first).await.unwrap();
    let train_pub:Value=sqlx::query_scalar("SELECT jsonb_build_object('job_id',t.job_id,'ordinal',0,'header_hash',t.header_hash,'content_hash',t.content_hash,'build_fingerprint',j.build_fingerprint,'generation',t.generation,'owner_token',t.owner_token,'committed_at',t.committed_at,'receipt_committed_at',u.committed_at) FROM comparison_training t JOIN m1_job j ON j.id=t.job_id JOIN m1_committed_unit u ON u.job_id=t.job_id AND u.ordinal=0 WHERE t.job_id=$1").bind(reg.job_id()).fetch_one(&pool).await.unwrap();
    let stat_pub:Value=sqlx::query_scalar("SELECT jsonb_build_object('job_id',t.job_id,'ordinal',t.ordinal,'header_hash',t.header_hash,'content_hash',t.content_hash,'build_fingerprint',j.build_fingerprint,'generation',t.generation,'owner_token',t.owner_token,'committed_at',t.committed_at,'receipt_committed_at',u.committed_at) FROM comparison_statistics_batch t JOIN m1_job j ON j.id=t.job_id JOIN m1_committed_unit u ON u.job_id=t.job_id AND u.ordinal=t.ordinal WHERE t.job_id=$1").bind(reg.job_id()).fetch_one(&pool).await.unwrap();
    let unit = &reg.header().plan().units()[2];
    let failure = serde_json::json!({"stage":"scaling","batch":null,"error":error});
    let mut candidates = serde_json::json!({"version":"m4-comparison-linear-preparation-v1","job_id":reg.job_id(),"header_hash":reg.header().content_hash(),"unit":unit,"registered_samples":reg.header().plan().registered_samples(),"training_hash":train["content_hash"],"training_publication":train_pub,"batches":[{"samples":batch["samples"],"publication":stat_pub,"model":batch["models"]["B1"]}],"result":{"status":"numerical_failure","failure":failure},"content_hash":""});
    root(&mut candidates);
    let mut tuning = serde_json::json!({"version":"m4-comparison-tuning-preparation-v1","job_id":reg.job_id(),"header_hash":reg.header().content_hash(),"unit":unit,"registered_samples":reg.header().plan().registered_samples(),"training_hash":train["content_hash"],"candidates_hash":candidates["content_hash"],"input_page_hashes":train["input_page_hashes"],"result":{"status":"candidate_numerical_failure","failure":failure},"content_hash":""});
    root(&mut tuning);
    let mut model = serde_json::json!({"version":"m4-comparison-model-v1","job_id":reg.job_id(),"header_hash":reg.header().content_hash(),"training_hash":train["content_hash"],"unit":unit,"baseline":"B1","registered_samples":reg.header().plan().registered_samples(),"model":{"kind":"linear","candidates":candidates,"tuning":tuning},"content_hash":""});
    root(&mut model);
    let before = facts(&pool, reg.job_id()).await;
    for (stage, index) in [
        ("statistics", serde_json::json!(0)),
        ("aggregation", serde_json::json!(0)),
        ("scaling", serde_json::json!(0)),
    ] {
        let mut bad = model.clone();
        for key in ["candidates", "tuning"] {
            bad["model"][key]["result"]["failure"]["stage"] = stage.into();
            bad["model"][key]["result"]["failure"]["batch"] = index.clone();
        }
        assert!(commit(&pool, &lease, &bad).await.is_err());
    }
    let mut bad = model.clone();
    bad["model"]["tuning"]["result"]["failure"]["error"]["reason"] = "different failure".into();
    assert!(commit(&pool, &lease, &bad).await.is_err());
    assert_eq!(facts(&pool, reg.job_id()).await, before);
    commit(&pool, &lease, &model).await.unwrap();
    let saved: Value = sqlx::query_scalar(
        "SELECT content FROM comparison_model WHERE job_id=$1 AND baseline='B1'",
    )
    .bind(reg.job_id())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(saved, model);
    assert_eq!(saved["registered_samples"], batch["samples"]);
    assert_eq!(
        saved["model"]["tuning"]["result"]["status"],
        "candidate_numerical_failure"
    );
}
fn root(body: &mut Value) {
    body["content_hash"] = "".into();
    body["content_hash"] = dx::domain::policy::content_hash(body).unwrap().into();
}
