//! Real saved schema41 rows, same-source faults, and an actual later worker publication.
use super::*;

pub(super) async fn faults(pool: &PgPool, reader: &PgStore, scopes: &ValidationRegistrationScopes) {
    for (name, select, damage, restore) in [
        (
            "full original body",
            "SELECT content FROM validation_holdout_start WHERE job_id=$1",
            "UPDATE validation_holdout_start SET content=content||'{\"unexpected\":true}'::jsonb WHERE job_id=$1",
            "UPDATE validation_holdout_start SET content=$2 WHERE job_id=$1",
        ),
        (
            "source body",
            "SELECT content FROM validation_exposure_source WHERE job_id=$1 AND ordinal=0",
            "UPDATE validation_exposure_source SET content=jsonb_set(content,'{request_hash}',to_jsonb(repeat('f',64))) WHERE job_id=$1 AND ordinal=0",
            "UPDATE validation_exposure_source SET content=$2 WHERE job_id=$1 AND ordinal=0",
        ),
        (
            "use body",
            "SELECT content FROM validation_exposure_use WHERE job_id=$1 AND ordinal=0",
            "UPDATE validation_exposure_use SET content=jsonb_set(content,'{unknown_reason}','\"synthetic_same_root_damage\"'::jsonb) WHERE job_id=$1 AND ordinal=0",
            "UPDATE validation_exposure_use SET content=$2 WHERE job_id=$1 AND ordinal=0",
        ),
        (
            "overlap original source",
            "SELECT to_jsonb(scope_source) FROM validation_exposure_overlap WHERE job_id=$1 AND use_ordinal=0 AND ordinal=0",
            "UPDATE validation_exposure_overlap SET scope_source=999 WHERE job_id=$1 AND use_ordinal=0 AND ordinal=0",
            "UPDATE validation_exposure_overlap SET scope_source=($2::jsonb#>>'{}')::int WHERE job_id=$1 AND use_ordinal=0 AND ordinal=0",
        ),
        (
            "original child intent",
            "SELECT to_jsonb(intent_key) FROM validation_holdout_child WHERE job_id=$1 AND source_ordinal=0 AND kind='research_experiment'",
            "UPDATE validation_holdout_child SET intent_key='synthetic_wrong_child' WHERE job_id=$1 AND source_ordinal=0 AND kind='research_experiment'",
            "UPDATE validation_holdout_child SET intent_key=$2::jsonb#>>'{}' WHERE job_id=$1 AND source_ordinal=0 AND kind='research_experiment'",
        ),
        (
            "use physical receipt",
            "SELECT to_jsonb(evidence_unit) FROM validation_exposure_use WHERE job_id=$1 AND ordinal=1",
            "UPDATE validation_exposure_use SET evidence_unit=999 WHERE job_id=$1 AND ordinal=1",
            "UPDATE validation_exposure_use SET evidence_unit=($2::jsonb#>>'{}')::int WHERE job_id=$1 AND ordinal=1",
        ),
    ] {
        let saved: Value = sqlx::query_scalar(select)
            .bind(scopes.protocol_id())
            .fetch_one(pool)
            .await
            .unwrap();
        mutate(pool, scopes.protocol_id(), damage, None).await;
        let result = reader
            .validation_source_history(query(scopes), &|| Ok(()))
            .await;
        mutate(pool, scopes.protocol_id(), restore, Some(saved)).await;
        assert_eq!(result.expect_err(name).code(), "context_conflict", "{name}");
    }
    let saved: Value =
        sqlx::query_scalar("SELECT content FROM validation_holdout_start WHERE job_id=$1")
            .bind(scopes.protocol_id())
            .fetch_one(pool)
            .await
            .unwrap();
    let mut missing = saved.clone();
    assert!(
        missing["sources"][0]["publications"]
            .as_array()
            .unwrap()
            .len()
            > 1
    );
    missing["sources"][0]["publications"]
        .as_array_mut()
        .unwrap()
        .remove(0);
    missing["content_hash"] = json!("");
    missing["content_hash"] = json!(
        dx::domain::policy::content_hash(&("m4-validation-exposure-history-v1", &missing)).unwrap()
    );
    replace_directory(pool, scopes.protocol_id(), &missing).await;
    let result = reader
        .validation_source_history(query(scopes), &|| Ok(()))
        .await;
    replace_directory(pool, scopes.protocol_id(), &saved).await;
    assert_eq!(
        result.unwrap_err().code(),
        "context_conflict",
        "a matching rehashed body and source row cannot omit an earlier actual receipt"
    );
    println!(
        "recorded ledger: full body, source/use/overlap/child physical faults and self-consistent missing old receipt rejected; original complete rows restored"
    );
}
async fn replace_directory(pool: &PgPool, id: Uuid, body: &Value) {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE validation_holdout_start SET content=$2,content_hash=$3,canonical_bytes=$4 WHERE job_id=$1")
        .bind(id).bind(body).bind(body["content_hash"].as_str().unwrap()).bind(serde_json::to_vec(body).unwrap().len() as i32).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE validation_exposure_source SET content=$2 WHERE job_id=$1 AND ordinal=0")
        .bind(id)
        .bind(&body["sources"][0])
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}
pub(super) async fn concurrent(
    pool: &PgPool,
    one: &PgPool,
    reader: &PgStore,
    scopes: &ValidationRegistrationScopes,
    base: &ValidationSourceHistory,
) {
    let id = scopes.protocol_id();
    let saved: Value = sqlx::query_scalar(
        "SELECT content FROM validation_exposure_use WHERE job_id=$1 AND ordinal=0",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(one)
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE validation_exposure_use IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await
        .unwrap();
    let (finished, read_done) = tokio::sync::oneshot::channel();
    let started = std::time::Instant::now();
    let read = async {
        let result = reader
            .validation_source_history(query(scopes), &|| Ok(()))
            .await;
        let _ = finished.send(());
        result
    };
    let write = async {
        // Earlier full source restoration shares the read's original deadline. A
        // completed or failed read must release this lock instead of waiting forever.
        tokio::select! {
            () = wait_for_relation(pool, pid, "validation_exposure_use") => {}
            _ = read_done => {
                tx.rollback().await.unwrap();
                return false;
            }
        }
        println!(
            "recorded ledger: actual exposure-use lock observed after {:?}",
            started.elapsed()
        );
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE validation_exposure_use SET content=content||'{\"unexpected\":true}'::jsonb WHERE job_id=$1 AND ordinal=0").bind(id).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        true
    };
    let (old, observed) = tokio::join!(read, write);
    assert!(
        observed,
        "reader ended before the actual exposure-use lock: {:?}",
        old.as_ref().err().map(|error| error.code())
    );
    let fresh = reader
        .validation_source_history(query(scopes), &|| Ok(()))
        .await;
    mutate(
        pool,
        id,
        "UPDATE validation_exposure_use SET content=$2 WHERE job_id=$1 AND ordinal=0",
        Some(saved),
    )
    .await;
    let old = old.unwrap();
    assert_eq!(
        serde_json::to_value(old.reservations().reservations()).unwrap(),
        serde_json::to_value(base.reservations().reservations()).unwrap()
    );
    assert_eq!(fresh.unwrap_err().code(), "context_conflict");
    println!(
        "recorded ledger: actual exposure-use lock and later committed same-root corruption stay outside the original RR; next scan rejects"
    );
}
pub(super) async fn later_publication(
    pool: &PgPool,
    reader: &PgStore,
    scopes: &ValidationRegistrationScopes,
    base: &ValidationSourceHistory,
) {
    let old = base
        .reservations()
        .reservations()
        .iter()
        .find(|r| r.job_id() == scopes.protocol_id())
        .unwrap();
    let source = old.recorded_ledger().content()["sources"]
        .as_array()
        .unwrap()
        .last()
        .unwrap();
    let id: Uuid = serde_json::from_value(source["job_id"].clone()).unwrap();
    assert_eq!(source["publications"].as_array().unwrap().len(), 1);
    let store = PgStore::for_fixtures(pool.clone());
    assert_eq!(store.m1_job(id).await.unwrap().state, "queued");
    let original_rows = super::super::holdout::rows(pool, scopes.protocol_id()).await;
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
        .await
        .unwrap();
    assert_eq!(store.m1_job(id).await.unwrap().state, "succeeded");
    let result = reader
        .validation_source_history(query(scopes), &|| Ok(()))
        .await
        .unwrap();
    let restored = result
        .reservations()
        .reservations()
        .iter()
        .find(|r| r.job_id() == scopes.protocol_id())
        .unwrap();
    assert_eq!(
        restored.recorded_ledger().content(),
        old.recorded_ledger().content()
    );
    assert_eq!(restored.clocks().reserved_at(), old.clocks().reserved_at());
    let actual = result
        .research()
        .publications()
        .iter()
        .find(|p| p.view().context.job_id == id)
        .unwrap();
    assert!(actual.receipts().len() > 1);
    let latest: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT max(committed_at) FROM m1_committed_unit WHERE job_id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert!(latest > old.clocks().reserved_at());
    assert_eq!(
        super::super::holdout::rows(pool, scopes.protocol_id()).await,
        original_rows
    );
    println!(
        "recorded ledger: real worker resumed original one-receipt prefix and published its later suffix; complete old ledger and cutoff unchanged, current publications retained separately"
    );
}
