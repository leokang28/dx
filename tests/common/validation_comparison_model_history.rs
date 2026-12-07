//! Extend the original preparation fixtures; no independent upstream tree.
use super::*;
use dx::application::{
    comparison_runs::ComparisonRepository,
    validation_comparison_model_history::{
        ValidationComparisonModelHistoryQuery as Query, ValidationComparisonModelHistoryRepository,
        ValidationPriorModel,
    },
    validation_registration_scope::ValidationRegistrationScopes,
};
use dx::domain::{research_capabilities::ResearchBaseline, validation_rules::ValidationRules};
fn query(scopes: &ValidationRegistrationScopes) -> Query<'_> {
    Query {
        scopes,
        reserved_bytes: 0,
        previous_source_bytes: scopes.source_bytes_used(),
        previous_visits: scopes.reference_visits(),
        timeout_seconds: 300,
    }
}

pub(super) async fn assert_projection(pool: &PgPool, scopes: &ValidationRegistrationScopes) {
    let one = super::super::comparison_body_queries::readonly(pool).await;
    let store = PgStore::for_fixtures(one.clone());
    let result = store
        .validation_comparison_model_history(query(scopes), &|| Ok(()))
        .await
        .unwrap();
    super::comparison_publications::assert_projection(pool, &result).await;
    let expected: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM m1_job WHERE kind='research_comparison' ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(
        result
            .sources()
            .iter()
            .map(|s| s.context().job_id)
            .collect::<Vec<_>>(),
        expected
    );
    for source in result.sources() {
        let id = source.context().job_id;
        let pages: Vec<Value> = sqlx::query_scalar(
            "SELECT content FROM comparison_input WHERE job_id=$1 ORDER BY ordinal",
        )
        .bind(id)
        .fetch_all(pool)
        .await
        .unwrap();
        let mut masks = Vec::new();
        for page in &pages {
            for (i, cohort) in page["cohorts"].as_array().unwrap().iter().enumerate() {
                let ordinal = page["features"][i]["original"]["ordinal"].as_u64().unwrap() as usize;
                assert_eq!(ordinal, masks.len());
                assert_eq!(
                    source.original().rows()[ordinal].sample_id(),
                    page["features"][i]["original"]["sample_id"]
                        .as_str()
                        .unwrap()
                );
                let mut mask = 0;
                for (bit, b) in ResearchBaseline::ALL.into_iter().enumerate() {
                    let key = serde_json::to_value(b).unwrap();
                    if cohort["selection"]["models"][key.as_str().unwrap()]["label_use_eligible"]
                        .as_bool()
                        .unwrap()
                    {
                        mask |= 1 << bit;
                    }
                }
                masks.push(mask);
            }
        }
        assert_eq!(source.label_eligibility(), masks);
        assert_eq!(source.original().rows().len(), masks.len());
        assert_eq!(source.models().len(), 7);
        for (baseline, evidence) in source.models() {
            let raw: Option<Value> = sqlx::query_scalar(
                "SELECT content FROM comparison_model WHERE job_id=$1 AND baseline=$2",
            )
            .bind(id)
            .bind(format!("{baseline:?}"))
            .fetch_optional(pool)
            .await
            .unwrap();
            match evidence {
                ValidationPriorModel::Unpublished { planned_ordinal } => {
                    assert!(raw.is_none());
                    assert!(
                        source
                            .directory()
                            .iter()
                            .all(|u| u.unit.ordinal != *planned_ordinal)
                    );
                }
                ValidationPriorModel::Published {
                    receipt,
                    content_hash,
                    evidence,
                    ..
                } => {
                    let raw = raw.unwrap();
                    assert_eq!(raw["content_hash"], content_hash.as_str());
                    let at: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
                        "SELECT committed_at FROM comparison_model WHERE job_id=$1 AND baseline=$2",
                    )
                    .bind(id)
                    .bind(format!("{baseline:?}"))
                    .fetch_one(pool)
                    .await
                    .unwrap();
                    assert_eq!(receipt.committed_at(), at);
                    let projected = serde_json::to_value(evidence).unwrap();
                    let model = &raw["model"];
                    assert_eq!(projected["kind"], model["kind"]);
                    if *baseline == ResearchBaseline::B0 {
                        for field in ["training_state", "training_pool", "historical"] {
                            assert_eq!(projected[field], model["prepared"]["model"][field]);
                        }
                    } else {
                        assert_eq!(
                            projected["candidates_hash"],
                            model["candidates"]["content_hash"]
                        );
                        assert_eq!(projected["tuning_hash"], model["tuning"]["content_hash"]);
                        assert_eq!(projected["tuning"], model["tuning"]["result"]);
                        let original = &model["candidates"]["result"];
                        assert_eq!(projected["candidates"]["status"], original["status"]);
                        if original["status"] == "calculated" {
                            assert_eq!(
                                projected["candidates"]["training"],
                                original["candidates"]["training"]
                            );
                            let fits = projected["candidates"]["fits"].as_array().unwrap();
                            let old = original["candidates"]["candidates"].as_array().unwrap();
                            assert_eq!(fits.len(), old.len());
                            for (a, b) in fits.iter().zip(old) {
                                for field in ["penalty", "status", "error"] {
                                    assert_eq!(a[field], b[field]);
                                }
                                assert_eq!(a["parameter_hash"], b["solution"]["parameter_hash"]);
                            }
                        } else {
                            assert_eq!(projected["candidates"]["failure"], original["failure"]);
                        }
                    }
                }
            }
        }
    }
    if let Some(source) = result.sources().iter().find(|s| {
        matches!(
            s.models()[&ResearchBaseline::B0],
            ValidationPriorModel::Published { .. }
        )
    }) {
        let id = source.context().job_id;
        let saved: Value = sqlx::query_scalar(
            "SELECT content FROM comparison_model WHERE job_id=$1 AND baseline='B0'",
        )
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE comparison_model SET content=content||'{\"unexpected\":true}'::jsonb WHERE job_id=$1 AND baseline='B0'").bind(id).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        let damaged = store
            .validation_comparison_model_history(query(scopes), &|| Ok(()))
            .await;
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE comparison_model SET content=$2 WHERE job_id=$1 AND baseline='B0'")
            .bind(id)
            .bind(saved)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(damaged.unwrap_err().code(), "context_conflict");
    }
    eprintln!(
        "actual comparison model history: {} original sources, all original rows/eligibility and published statuses match stored bodies on one readonly connection",
        result.sources().len()
    );
    one.close().await;
}

pub(super) async fn advanced(
    pool: PgPool,
    scopes: ValidationRegistrationScopes,
) -> ValidationRegistrationScopes {
    // The original source-building future needs its own poll stack; keep the runtime's default stack.
    tokio::spawn(async move {
        Box::pin(advanced_inner(&pool, &scopes)).await;
        scopes
    })
    .await
    .unwrap()
}
async fn advanced_inner(pool: &PgPool, scopes: &ValidationRegistrationScopes) {
    use dx::application::{
        comparison_b0_preparation::prepare_comparison_b0,
        comparison_model::{ComparisonModelInput, freeze_comparison_model},
        comparison_model_persistence::ComparisonModelRepository,
        comparison_training::prepare_comparison_training,
    };
    let store = PgStore::for_fixtures(pool.clone());
    let original: Uuid =
        sqlx::query_scalar("SELECT job_id FROM comparison_intent ORDER BY job_id LIMIT 1")
            .fetch_one(pool)
            .await
            .unwrap();
    let reg = store.comparison_registration(original).await.unwrap();
    // Catalogue pagination needs distinct immutable registrations, not 65 repeated source rebuilds.
    assert_eq!(reg.header().plan().registered_samples(), 0);
    let mut ids = Vec::new();
    let mut copies = pool.begin().await.unwrap();
    for _ in 0..65 {
        let id = Uuid::new_v4();
        sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) SELECT $2,kind,$2::text,request_hash,manifest_id,retry,build_fingerprint,total_units,clock_timestamp()+interval '1 hour' FROM m1_job WHERE id=$1")
            .bind(original).bind(id).execute(&mut *copies).await.unwrap();
        sqlx::query("INSERT INTO comparison_intent(job_id,original_job_id,original_result_hash,business_hash,payload,header,header_hash,header_bytes,frozen_bytes,expected_samples,expected_pages) SELECT $2,original_job_id,original_result_hash,business_hash,jsonb_set(payload,'{intent_key}',to_jsonb($2::text)),header,header_hash,header_bytes,frozen_bytes,expected_samples,expected_pages FROM comparison_intent WHERE job_id=$1 AND expected_samples=0 AND expected_pages=0")
            .bind(original).bind(id).execute(&mut *copies).await.unwrap();
        ids.push(id);
    }
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *copies)
        .await
        .unwrap();
    copies.commit().await.unwrap();
    let partial = store.comparison_registration(ids[0]).await.unwrap();
    let train = prepare_comparison_training(&store, &partial, &|| Ok(()))
        .await
        .unwrap();
    let b0 = prepare_comparison_b0(&store, &partial, 0, &|| Ok(()))
        .await
        .unwrap();
    let frozen = freeze_comparison_model(
        &partial,
        &train,
        ComparisonModelInput::B0 { prepared: &b0 },
        0,
        &|| Ok(()),
    )
    .unwrap();
    let lease = store.claim_comparison_model(ids[0]).await.unwrap().unwrap();
    store
        .commit_comparison_model(&lease, &partial, &train, &frozen, 0)
        .await
        .unwrap();
    store.end_m1(&lease, None).await.unwrap();
    store.cancel_m1(ids[0]).await.unwrap();
    sqlx::query("UPDATE m1_job SET state='failed' WHERE id=$1")
        .bind(ids[1])
        .execute(pool)
        .await
        .unwrap();
    let one = super::super::comparison_body_queries::readonly(pool).await;
    let reader = PgStore::for_fixtures(one.clone());
    let base = reader
        .validation_comparison_model_history(query(scopes), &|| Ok(()))
        .await
        .unwrap();
    assert!(base.sources().len() > 64);
    let partial = base
        .sources()
        .iter()
        .find(|s| s.context().job_id == ids[0])
        .unwrap();
    assert_eq!(partial.state_at_snapshot(), "cancelled");
    assert_eq!(partial.directory().len(), 1);
    assert!(matches!(
        partial.models()[&ResearchBaseline::B0],
        ValidationPriorModel::Published { .. }
    ));
    assert!(ResearchBaseline::ALL[1..].iter().all(|b| matches!(
        partial.models()[b],
        ValidationPriorModel::Unpublished { .. }
    )));
    let failed = base
        .sources()
        .iter()
        .find(|s| s.context().job_id == ids[1])
        .unwrap();
    assert_eq!(failed.state_at_snapshot(), "failed");
    assert!(
        failed
            .models()
            .values()
            .all(|m| matches!(m, ValidationPriorModel::Unpublished { .. }))
    );
    let r = ValidationRules::baseline();
    let mut exact = query(scopes);
    exact.previous_source_bytes += r.maximum_source_bytes - base.source_bytes_used();
    exact.previous_visits += r.maximum_visits - base.reference_visits();
    let repeat = reader
        .validation_comparison_model_history(exact, &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(repeat.source_bytes_used(), r.maximum_source_bytes);
    assert_eq!(repeat.reference_visits(), r.maximum_visits);
    assert_eq!(base.sources().len(), repeat.sources().len());
    for (a, b) in base.sources().iter().zip(repeat.sources()) {
        assert_eq!(a.context().job_id, b.context().job_id);
        assert_eq!(a.context().read_as_of, base.snapshot_read_at());
        assert_eq!(b.context().read_as_of, repeat.snapshot_read_at());
        assert_eq!(a.directory(), b.directory());
        assert_eq!(a.label_eligibility(), b.label_eligibility());
        assert_eq!(
            serde_json::to_value(a.models()).unwrap(),
            serde_json::to_value(b.models()).unwrap()
        );
        assert_eq!(
            serde_json::to_value(a.original()).unwrap(),
            serde_json::to_value(b.original()).unwrap()
        );
    }
    for bytes in [true, false] {
        let mut q = query(scopes);
        if bytes {
            q.previous_source_bytes += r.maximum_source_bytes - base.source_bytes_used() + 1;
        } else {
            q.previous_visits += r.maximum_visits - base.reference_visits() + 1;
        }
        assert_eq!(
            reader
                .validation_comparison_model_history(q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    for bytes in [true, false] {
        let mut q = query(scopes);
        if bytes {
            q.previous_source_bytes -= 1;
        } else {
            q.previous_visits -= 1;
        }
        assert_eq!(
            reader
                .validation_comparison_model_history(q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    let mut full = query(scopes);
    full.reserved_bytes = r.maximum_frozen_bytes;
    assert_eq!(
        reader
            .validation_comparison_model_history(full, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    for timeout_seconds in [0, 301] {
        let mut q = query(scopes);
        q.timeout_seconds = timeout_seconds;
        assert_eq!(
            reader
                .validation_comparison_model_history(q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    // Cancellation and deadline while this scanner is actually waiting for SQL, not just before entry.
    use std::sync::atomic::{AtomicBool, Ordering};
    let backend: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&one)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE comparison_intent IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let stop = AtomicBool::new(false);
    let check = || {
        if stop.load(Ordering::SeqCst) {
            Err(dx::domain::error::DomainError::new("cancelled", "synthetic", "cancelled").into())
        } else {
            Ok(())
        }
    };
    let cancel = async {
        wait_lock(pool, backend).await;
        stop.store(true, Ordering::SeqCst);
    };
    let (cancelled, ()) = tokio::join!(
        reader.validation_comparison_model_history(query(scopes), &check),
        cancel
    );
    assert_eq!(cancelled.unwrap_err().code(), "cancelled");
    let mut timed = query(scopes);
    timed.timeout_seconds = 1;
    assert_eq!(
        reader
            .validation_comparison_model_history(timed, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    lock.rollback().await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i32>("SELECT 1")
            .fetch_one(&one)
            .await
            .unwrap(),
        1
    );
    // A zero-publication source must still restore and reject a damaged original header.
    let saved: Value = sqlx::query_scalar("SELECT header FROM comparison_intent WHERE job_id=$1")
        .bind(ids[1])
        .fetch_one(pool)
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_intent SET header=header||'{\"unexpected\":true}'::jsonb WHERE job_id=$1").bind(ids[1]).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let damaged = reader
        .validation_comparison_model_history(query(scopes), &|| Ok(()))
        .await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE comparison_intent SET header=$2 WHERE job_id=$1")
        .bind(ids[1])
        .bind(saved)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(damaged.unwrap_err().code(), "context_conflict");
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE comparison_intent IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let mut new_request = reg.request().clone();
    new_request.intent_key = format!("synthetic-concurrent-history-{}", Uuid::new_v4());
    let writer = async {
        wait_lock(pool, backend).await;
        lock.commit().await.unwrap();
        store.create_comparison_job(&new_request).await.unwrap().id
    };
    let (snapshot, new_id) = tokio::join!(
        reader.validation_comparison_model_history(query(scopes), &|| Ok(())),
        writer
    );
    let snapshot = snapshot.unwrap();
    assert_eq!(snapshot.sources().len(), base.sources().len());
    assert!(
        snapshot
            .sources()
            .iter()
            .all(|s| s.context().job_id != new_id)
    );
    let revision: i64 =
        sqlx::query_scalar("SELECT revision FROM validation_history_revision WHERE singleton")
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(revision > snapshot.snapshot_revision());
    let mut tx = pool.begin().await.unwrap();
    let e = sqlx::query("SELECT lock_validation_history($1)")
        .bind(snapshot.snapshot_revision())
        .execute(&mut *tx)
        .await
        .unwrap_err();
    assert_eq!(
        e.as_database_error().unwrap().code().as_deref(),
        Some("40001")
    );
    tx.rollback().await.unwrap();
    assert_projection(pool, scopes).await;
    eprintln!(
        "comparison model history: cross64 catalogue, failed/partial cancelled and unpublished remain; exact cumulative bounds and same-root damage refusal verified"
    );
    one.close().await;
}

async fn wait_lock(pool: &PgPool, backend: i32) {
    tokio::time::timeout(std::time::Duration::from_secs(2),async {loop {
        let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND wait_event_type='Lock')").bind(backend).fetch_one(pool).await.unwrap();
        if waiting {break;}tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }}).await.expect("model history never reached SQL lock");
}
