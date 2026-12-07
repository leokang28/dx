//! Synthetic history combinations over actual registrations/receipts and real stored scopes.
//! This proves schema integrity, not that the future history scanner has run.
use super::*;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use dx::application::validation_registration_scope::ValidationRegistrationScopes;
use sqlx::{Postgres, Transaction};

#[path = "validation_holdout_scan_storage.rs"]
pub(super) mod scan;

const TABLES: [&str; 5] = [
    "validation_holdout_start",
    "validation_exposure_source",
    "validation_exposure_use",
    "validation_exposure_overlap",
    "validation_holdout_child",
];
#[derive(Clone, Copy, Debug)]
enum Fault {
    None,
    MissingStart,
    MissingSource,
    MissingUse,
    MissingOverlap,
    MissingChild,
    SourceClock,
    SourcePublications,
    UseClock,
    UseBody,
    MissingUnknownClock,
    DuplicateEvidence,
    BadReceipt,
    BadOverlap,
    DuplicateOverlap,
    ChildClock,
    Scope,
    Inventory,
    BodySources,
    BodyUses,
    Gaps,
    CanonicalBudget,
    StorageBudget,
    Owner,
    OwnerChild,
}
fn shifted(value: &Value) -> Value {
    let at: DateTime<Utc> = serde_json::from_value(value.clone()).unwrap();
    json!((at + Duration::microseconds(1)).to_rfc3339_opts(SecondsFormat::Micros, true))
}
async fn source(pool: &PgPool, id: Uuid, index: usize) -> Value {
    let mut v: Value = sqlx::query_scalar("SELECT jsonb_build_object('source_index',$2::int,'job_id',id,'job_kind',kind,'request_hash',request_hash,'build_fingerprint',build_fingerprint,'registered_at',created_at,'publications',(SELECT coalesce(jsonb_agg(jsonb_build_object('ordinal',ordinal,'generation',generation,'committed_at',committed_at) ORDER BY ordinal),'[]'::jsonb) FROM m1_committed_unit WHERE job_id=$1)) FROM m1_job WHERE id=$1")
        .bind(id).bind(index as i32).fetch_one(pool).await.unwrap();
    // Equivalent UTC strings must remain equal instants, including trailing microseconds.
    let at: DateTime<Utc> = serde_json::from_value(v["registered_at"].clone()).unwrap();
    v["registered_at"] = json!(at.to_rfc3339_opts(SecondsFormat::Micros, true));
    for p in v["publications"].as_array_mut().unwrap() {
        let t: DateTime<Utc> = serde_json::from_value(p["committed_at"].clone()).unwrap();
        p["committed_at"] = json!(t.to_rfc3339_opts(SecondsFormat::Micros, true));
    }
    v
}
async fn history(pool: &PgPool, scopes: &ValidationRegistrationScopes) -> Value {
    let (comparison,research): (Uuid,Uuid) = sqlx::query_as("SELECT i.job_id,i.original_job_id FROM comparison_intent i JOIN comparison_result r ON r.job_id=i.job_id ORDER BY i.job_id LIMIT 1")
        .fetch_one(pool).await.unwrap();
    let mut sources = vec![
        source(pool, research, 0).await,
        source(pool, comparison, 1).await,
    ];
    assert!(
        sources
            .iter()
            .all(|s| !s["publications"].as_array().unwrap().is_empty())
    );
    let keys = serde_json::to_value(scopes.all_test().observations()).unwrap();
    let mut uses = Vec::new();
    for (kind, stage, source_index, publication, missing_clock) in [
        ("visible_label", Some("train"), Some(0), false, false),
        ("model_fit", Some("train"), Some(1), true, false),
        ("parameter_selection", Some("tune"), Some(1), true, false),
        ("published_result", Some("test"), Some(0), true, false),
        ("visible_label", Some("calibration"), Some(0), true, false),
        ("published_result", None, Some(1), true, false),
        ("unknown_use", None, None, false, true),
        ("visible_label", Some("test"), Some(1), true, true),
    ] {
        let receipt = source_index.map(|index| {
            sources[index]["publications"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()
        });
        let at = if missing_clock {
            Value::Null
        } else if publication {
            receipt.unwrap()["committed_at"].clone()
        } else {
            sources[source_index.unwrap()]["registered_at"].clone()
        };
        let hash = dx::domain::policy::content_hash(&(
            scopes.protocol_id(),
            "synthetic-history",
            uses.len(),
        ))
        .unwrap();
        uses.push(json!({"source_index":source_index,"evidence_unit":if publication {receipt.unwrap()["ordinal"].clone()} else {Value::Null},"reservation_job_id":null,
            "facts":{"evidence_hash":hash,"shared_observations":scopes.all_test().observations().len(),"original_stage":stage,"kind":kind,"used_at":at,"owner":null},
            "observations":keys,"unknown_reason":if missing_clock {Some("synthetic_unknown_history_or_clock")} else {None}}));
    }
    let previous: Option<Value> = sqlx::query_scalar("SELECT to_jsonb(s) FROM validation_holdout_start s WHERE job_id<>$1 ORDER BY started_at DESC,job_id LIMIT 1")
        .bind(scopes.protocol_id()).fetch_optional(pool).await.unwrap();
    if let Some(previous) = previous {
        let id: Uuid = serde_json::from_value(previous["job_id"].clone()).unwrap();
        let previous_keys: Value=sqlx::query_scalar("SELECT content#>'{all_test,observations}' FROM validation_observation_inventory WHERE job_id=$1")
            .bind(id).fetch_one(pool).await.unwrap();
        let shared: Vec<_> = keys
            .as_array()
            .unwrap()
            .iter()
            .filter(|k| previous_keys.as_array().unwrap().contains(k))
            .cloned()
            .collect();
        sources.push(source(pool, id, 2).await);
        uses.push(json!({"source_index":2,"evidence_unit":null,"reservation_job_id":id,"facts":{
            "evidence_hash":dx::domain::policy::content_hash(&(scopes.protocol_id(),"synthetic-prior-reservation")).unwrap(),
            "shared_observations":shared.len(),"original_stage":null,"kind":"evaluation_reservation","used_at":previous["reserved_at"],
            "owner":{"identity":{"protocol_id":id,"protocol_hash":previous["protocol_hash"],"scope_hash":previous["scope_hash"]},"child_job_id":null}},
            "observations":shared,"unknown_reason":null}));
    }
    let children: Vec<Value>=sqlx::query_scalar("SELECT jsonb_build_object('source_ordinal',source_ordinal,'kind',kind,'intent_key',intent_key,'original_reserved_at',reserved_at) FROM validation_child_reservation WHERE job_id=$1 ORDER BY source_ordinal,kind COLLATE \"C\"")
        .bind(scopes.protocol_id()).fetch_all(pool).await.unwrap();
    let mut out = json!({"version":"m4-validation-exposure-history-v1","identity":{"protocol_id":scopes.protocol_id(),"protocol_hash":scopes.protocol_hash(),"scope_hash":scopes.all_test().observation_scope_hash()},
        "inventory_hash":scopes.content_hash(),"incomplete_reasons":["synthetic_contract_history_not_scanned","legacy_external_exposure_not_proven"],
        "sources":sources,"uses":uses,"children":children,"content_hash":""});
    out["content_hash"] = json!(
        dx::domain::policy::content_hash(&("m4-validation-exposure-history-v1", &out)).unwrap()
    );
    out
}
async fn insert(
    tx: &mut Transaction<'_, Postgres>,
    scopes: &ValidationRegistrationScopes,
    original: &Value,
    fault: Fault,
) -> Result<(), sqlx::Error> {
    insert_with_scan(tx, scopes, original, fault, None).await
}
async fn insert_with_scan(
    tx: &mut Transaction<'_, Postgres>,
    scopes: &ValidationRegistrationScopes,
    original: &Value,
    fault: Fault,
    scan_hash: Option<&str>,
) -> Result<(), sqlx::Error> {
    let id = scopes.protocol_id();
    let mut body = original.clone();
    for (index, s) in original["sources"].as_array().unwrap().iter().enumerate() {
        if matches!(fault, Fault::MissingSource) && index == 0 {
            continue;
        }
        let mut s = s.clone();
        if matches!(fault, Fault::SourceClock) {
            s["registered_at"] = shifted(&s["registered_at"]);
        }
        if matches!(fault, Fault::SourcePublications) {
            s["publications"].as_array_mut().unwrap().pop();
        }
        sqlx::query("INSERT INTO validation_exposure_source(job_id,ordinal,evidence_job_id,content) VALUES($1,$2,$3,$4)")
            .bind(id).bind(index as i32).bind(serde_json::from_value::<Uuid>(s["job_id"].clone()).unwrap()).bind(s).execute(&mut **tx).await?;
    }
    for (index, u) in original["uses"].as_array().unwrap().iter().enumerate() {
        if matches!(fault, Fault::MissingUse) && index == 0 {
            continue;
        }
        let mut u = u.clone();
        let columns = u["facts"].clone();
        let source = u["source_index"].as_i64().map(|n| n as i32);
        let evidence = source.map(|n| {
            serde_json::from_value::<Uuid>(original["sources"][n as usize]["job_id"].clone())
                .unwrap()
        });
        let mut unit = u["evidence_unit"].as_i64().map(|n| n as i32);
        let mut used =
            serde_json::from_value::<Option<DateTime<Utc>>>(columns["used_at"].clone()).unwrap();
        let mut hash = columns["evidence_hash"].as_str().unwrap().to_owned();
        if matches!(fault, Fault::UseClock) && index == 0 {
            used = used.map(|t| t + Duration::microseconds(1));
            u["facts"]["used_at"] = json!(used);
        }
        if matches!(fault, Fault::UseBody) && index == 0 {
            u["facts"]["kind"] = json!("unknown_use");
        }
        if matches!(fault, Fault::MissingUnknownClock) && index == 6 {
            u["facts"].as_object_mut().unwrap().remove("used_at");
        }
        if matches!(fault, Fault::DuplicateEvidence) && index == 1 {
            hash = original["uses"][0]["facts"]["evidence_hash"]
                .as_str()
                .unwrap()
                .into();
            u["facts"]["evidence_hash"] = json!(hash);
        }
        if matches!(fault, Fault::BadReceipt) && index == 1 {
            unit = Some(999);
            used = None;
            u["evidence_unit"] = json!(999);
            u["facts"]["used_at"] = Value::Null;
            u["unknown_reason"] = json!("synthetic_absent_receipt");
        }
        if matches!(fault, Fault::Owner) && !u["facts"]["owner"].is_null() {
            u["facts"]["owner"]["identity"]["protocol_hash"] = json!("f".repeat(64));
        }
        let reservation =
            serde_json::from_value::<Option<Uuid>>(u["reservation_job_id"].clone()).unwrap();
        let mut owner = if columns["owner"].is_null() {
            None
        } else {
            Some(
                serde_json::from_value::<Uuid>(columns["owner"]["identity"]["protocol_id"].clone())
                    .unwrap(),
            )
        };
        let mut owner_child: Option<Uuid> = None;
        if matches!(fault, Fault::OwnerChild) && index == 0 {
            let previous_owner =
                &original["uses"].as_array().unwrap().last().unwrap()["facts"]["owner"];
            owner = Some(
                serde_json::from_value(previous_owner["identity"]["protocol_id"].clone()).unwrap(),
            );
            owner_child = evidence;
            u["facts"]["owner"] = previous_owner.clone();
            u["facts"]["owner"]["child_job_id"] = json!(owner_child);
        }
        sqlx::query("INSERT INTO validation_exposure_use(job_id,ordinal,source_ordinal,evidence_job_id,evidence_unit,reservation_job_id,owner_job_id,evidence_hash,kind,original_stage,used_at,shared_observations,content,owner_child_id) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14)")
            .bind(id).bind(index as i32).bind(source).bind(evidence).bind(unit).bind(reservation).bind(owner).bind(hash)
            .bind(columns["kind"].as_str().unwrap()).bind(columns["original_stage"].as_str()).bind(used)
            .bind(columns["shared_observations"].as_i64().unwrap() as i32).bind(&u).bind(owner_child).execute(&mut **tx).await?;
        for (ordinal, k) in u["observations"].as_array().unwrap().iter().enumerate() {
            if matches!(fault, Fault::MissingOverlap) && index == 0 && ordinal == 0 {
                continue;
            }
            let mut k = k.clone();
            if matches!(fault, Fault::DuplicateOverlap) && ordinal == 1 {
                k = u["observations"][0].clone();
            }
            let date: chrono::NaiveDate =
                serde_json::from_value(k["session_date"].clone()).unwrap();
            let mut key = k["observation_id"].as_str().unwrap().to_owned();
            let source = scopes
                .sources()
                .iter()
                .find(|s| {
                    s.test()
                        .observations()
                        .iter()
                        .any(|k| k.session_date == date && k.observation_id == key)
                })
                .unwrap()
                .source_index();
            if matches!(fault, Fault::BadOverlap) && ordinal == 0 {
                key = "f".repeat(64);
            }
            sqlx::query("INSERT INTO validation_exposure_overlap(job_id,use_ordinal,ordinal,scope_source,session_date,observation_id) VALUES($1,$2,$3,$4,$5,$6)")
                .bind(id).bind(index as i32).bind(ordinal as i32).bind(source as i32).bind(date).bind(key).execute(&mut **tx).await?;
        }
    }
    for (index, c) in original["children"].as_array().unwrap().iter().enumerate() {
        if matches!(fault, Fault::MissingChild) && index == 0 {
            continue;
        }
        let mut at: DateTime<Utc> =
            serde_json::from_value(c["original_reserved_at"].clone()).unwrap();
        if matches!(fault, Fault::ChildClock) {
            at += Duration::microseconds(1);
        }
        sqlx::query("INSERT INTO validation_holdout_child(job_id,source_ordinal,kind,intent_key,original_reserved_at) VALUES($1,$2,$3,$4,$5)")
            .bind(id).bind(c["source_ordinal"].as_i64().unwrap() as i32).bind(c["kind"].as_str().unwrap()).bind(c["intent_key"].as_str().unwrap()).bind(at).execute(&mut **tx).await?;
    }
    if matches!(fault, Fault::MissingStart) {
        return Ok(());
    }
    if matches!(fault, Fault::BodySources) {
        body["sources"].as_array_mut().unwrap().reverse();
    }
    if matches!(fault, Fault::BodyUses) {
        body["uses"].as_array_mut().unwrap().pop();
    }
    if matches!(fault, Fault::Gaps) {
        body["incomplete_reasons"] = json!([""]);
    }
    let sql = "INSERT INTO validation_holdout_start(job_id,storage_version,protocol_hash,scope_hash,inventory_hash,content_hash,expected_sources,expected_uses,expected_children,canonical_bytes,content,reserved_at,checked_through,started_at,scan_hash) VALUES($1,'m4-validation-holdout-storage-v1',$2,$3,$4,$5,$6,$7,$8,$9,CASE WHEN $12 THEN jsonb_set($10,'{storage_budget_probe}',to_jsonb(repeat('x',146800640))) ELSE $10 END,'1970-01-01T00:00:00Z','1970-01-02T00:00:00Z','1970-01-03T00:00:00Z',$11)";
    let mut query = sqlx::query(if scan_hash.is_some() { sql } else { "INSERT INTO validation_holdout_start(job_id,storage_version,protocol_hash,scope_hash,inventory_hash,content_hash,expected_sources,expected_uses,expected_children,canonical_bytes,content,reserved_at,checked_through,started_at) VALUES($1,'m4-validation-holdout-storage-v1',$2,$3,$4,$5,$6,$7,$8,$9,$10,'1970-01-01T00:00:00Z','1970-01-02T00:00:00Z','1970-01-03T00:00:00Z')" })
        .bind(id).bind(scopes.protocol_hash()).bind(if matches!(fault,Fault::Scope){"f".repeat(64)}else{scopes.all_test().observation_scope_hash().into()})
        .bind(if matches!(fault,Fault::Inventory){"f".repeat(64)}else{scopes.content_hash().into()}).bind(original["content_hash"].as_str().unwrap())
        .bind(original["sources"].as_array().unwrap().len() as i32).bind(original["uses"].as_array().unwrap().len() as i32).bind(original["children"].as_array().unwrap().len() as i32)
        .bind(if matches!(fault,Fault::CanonicalBudget){134217729}else{serde_json::to_vec(&body).unwrap().len() as i32}).bind(body);
    if let Some(hash) = scan_hash {
        query = query.bind(hash).bind(matches!(fault, Fault::StorageBudget));
    }
    query.execute(&mut **tx).await?;
    Ok(())
}
async fn persist(
    pool: &PgPool,
    scopes: &ValidationRegistrationScopes,
    body: &Value,
    fault: Fault,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    if let Err(e) = insert(&mut tx, scopes, body, fault).await {
        tx.rollback().await?;
        return Err(e);
    }
    tx.commit().await
}
pub(crate) async fn rows(pool: &PgPool, id: Uuid) -> Vec<Vec<Value>> {
    let mut out = Vec::new();
    for t in TABLES {
        out.push(sqlx::query_scalar(AssertSqlSafe(format!("SELECT to_jsonb(t) FROM {t} t WHERE job_id=$1 ORDER BY to_jsonb(t)::text COLLATE \"C\""))).bind(id).fetch_all(pool).await.unwrap());
    }
    out
}
pub(crate) async fn store_for_upgrade(
    pool: &PgPool,
    scopes: &ValidationRegistrationScopes,
) -> Vec<Vec<Value>> {
    // Reuse the original frozen research, publish one real unit, then release its lease.
    // The old ledger seals this nonempty prefix before the worker later publishes its suffix.
    use dx::application::{
        research_persistence::ResearchPersistenceRepository, research_runs::ResearchRepository,
    };
    let mut body = history(pool, scopes).await;
    let original: Uuid = serde_json::from_value(body["sources"][0]["job_id"].clone()).unwrap();
    let partial = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    super::history_barrier::copy_research(&mut tx, original, partial, true)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let store = PgStore::for_fixtures(pool.clone());
    let research = store.research_registration(partial).await.unwrap();
    let lease = store.claim_m1(Some(partial)).await.unwrap().unwrap();
    let batch = research.prepared.batch(0, &research.request.rules).unwrap();
    store.commit_research_batch(&lease, &batch).await.unwrap();
    store.end_m1(&lease, None).await.unwrap();
    let index = body["sources"].as_array().unwrap().len();
    let extra = source(pool, partial, index).await;
    assert_eq!(extra["publications"].as_array().unwrap().len(), 1);
    body["sources"].as_array_mut().unwrap().push(extra);
    body["content_hash"] = json!("");
    body["content_hash"] = json!(
        dx::domain::policy::content_hash(&("m4-validation-exposure-history-v1", &body)).unwrap()
    );
    persist(pool, scopes, &body, Fault::None).await.unwrap();
    rows(pool, scopes.protocol_id()).await
}
pub(super) async fn exercise(
    pool: PgPool,
    scopes: ValidationRegistrationScopes,
) -> ValidationRegistrationScopes {
    tokio::spawn(async move {
        exercise_inner(&pool, &scopes).await;
        super::reservation_scopes::exercise(pool, scopes, false).await
    })
    .await
    .unwrap()
}
async fn exercise_inner(pool: &PgPool, scopes: &ValidationRegistrationScopes) {
    let history_revision = super::history_barrier::revision(pool).await;
    let id = scopes.protocol_id();
    let original = super::writes::rows(pool).await;
    let scope_before: Value = sqlx::query_scalar(
        "SELECT to_jsonb(s) FROM validation_observation_inventory s WHERE job_id=$1",
    )
    .bind(id)
    .fetch_one(pool)
    .await
    .unwrap();
    let empty = rows(pool, id).await;
    assert!(empty.iter().all(Vec::is_empty));
    // Actual complete scanner output must satisfy the old relational contract. The
    // transaction is rolled back: encoding is not the runtime first-evaluation writer.
    let store = PgStore::for_fixtures(pool.clone());
    let actual = super::super::validation_history_complete::read(&store, scopes).await;
    let encoded = super::super::validation_holdout_encoding::assert_encoding(&actual, scopes);
    let actual_body: Value = serde_json::from_str(encoded.ledger()).unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM m1_job WHERE id=$1 FOR UPDATE")
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SELECT lock_validation_history($1)")
        .bind(actual.snapshot_revision())
        .execute(&mut *tx)
        .await
        .unwrap();
    insert(&mut tx, scopes, &actual_body, Fault::None)
        .await
        .unwrap();
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *tx)
        .await
        .unwrap();
    let (saved, reserved, cutoff, started): (Value, DateTime<Utc>, DateTime<Utc>, DateTime<Utc>) = sqlx::query_as("SELECT content,reserved_at,checked_through,started_at FROM validation_holdout_start WHERE job_id=$1").bind(id).fetch_one(&mut *tx).await.unwrap();
    assert_eq!(saved, actual_body);
    assert_eq!(reserved, cutoff);
    assert_eq!(cutoff, started);
    assert!(cutoff >= actual.snapshot_read_at());
    tx.rollback().await.unwrap();
    assert_eq!(rows(pool, id).await, empty);
    assert_eq!(
        super::history_barrier::revision(pool).await,
        history_revision
    );
    println!(
        "actual holdout encoding satisfies complete schema41 sources/uses/overlaps/children and real first clock; full rollback retains old rows/revision"
    );
    let body = history(pool, scopes).await;
    let mut faults = vec![
        Fault::MissingStart,
        Fault::MissingSource,
        Fault::MissingUse,
        Fault::SourceClock,
        Fault::SourcePublications,
        Fault::UseClock,
        Fault::UseBody,
        Fault::MissingUnknownClock,
        Fault::DuplicateEvidence,
        Fault::BadReceipt,
        Fault::Scope,
        Fault::Inventory,
        Fault::BodySources,
        Fault::BodyUses,
        Fault::Gaps,
        Fault::CanonicalBudget,
    ];
    if scopes.all_test().observations().len() >= 2 {
        faults.extend([
            Fault::MissingOverlap,
            Fault::BadOverlap,
            Fault::DuplicateOverlap,
        ]);
    }
    if !body["children"].as_array().unwrap().is_empty() {
        faults.extend([Fault::MissingChild, Fault::ChildClock]);
    }
    if body["uses"]
        .as_array()
        .unwrap()
        .iter()
        .any(|u| !u["facts"]["owner"].is_null())
    {
        faults.extend([Fault::Owner, Fault::OwnerChild]);
    }
    for fault in faults {
        let e = persist(pool, scopes, &body, fault).await.unwrap_err();
        let code = e.as_database_error().and_then(|e| e.code()).unwrap();
        let expected: &[&str] = match fault {
            Fault::MissingStart => &["23503", "P0002"],
            Fault::MissingSource | Fault::BadReceipt | Fault::BadOverlap => &["23503"],
            Fault::DuplicateEvidence | Fault::DuplicateOverlap => &["23505"],
            _ => &["23514"],
        };
        assert!(expected.contains(&code.as_ref()), "{fault:?}: {e}");
        assert_eq!(
            rows(pool, id).await,
            empty,
            "partial history after {fault:?}"
        );
    }
    if scopes
        .sources()
        .iter()
        .flat_map(|s| s.purpose_counts())
        .sum::<usize>()
        == 0
    {
        let mut empty_history = body.clone();
        empty_history["sources"] = json!([]);
        empty_history["uses"] = json!([]);
        empty_history["content_hash"] = json!("");
        empty_history["content_hash"] = json!(
            dx::domain::policy::content_hash(&(
                "m4-validation-exposure-history-v1",
                &empty_history
            ))
            .unwrap()
        );
        let mut tx = pool.begin().await.unwrap();
        insert(&mut tx, scopes, &empty_history, Fault::None)
            .await
            .unwrap();
        sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
            .execute(&mut *tx)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, Value>(
                "SELECT content->'incomplete_reasons' FROM validation_holdout_start WHERE job_id=$1"
            )
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .unwrap(),
            body["incomplete_reasons"]
        );
        tx.rollback().await.unwrap();
        assert_eq!(rows(pool, id).await, empty);
        println!(
            "zero-use history retains explicit legacy gaps; complete constraints checked before rollback"
        );
    }
    if scopes
        .sources()
        .iter()
        .flat_map(|s| s.purpose_counts())
        .sum::<usize>()
        == 0
    {
        future_source_clocks(pool, scopes, &body).await;
        assert_eq!(rows(pool, id).await, empty);
    }
    // A stale reader must not append an extra source after another transaction seals.
    let late_source = source(pool, id, body["sources"].as_array().unwrap().len()).await;
    let mut old_snapshot = pool.begin().await.unwrap();
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *old_snapshot)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM validation_holdout_start WHERE job_id=$1"
        )
        .bind(id)
        .fetch_one(&mut *old_snapshot)
        .await
        .unwrap(),
        0
    );
    let before: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(pool)
        .await
        .unwrap();
    persist(pool, scopes, &body, Fault::None).await.unwrap();
    assert_eq!(
        super::history_barrier::revision(pool).await,
        history_revision + 1
    );
    let after: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(pool)
        .await
        .unwrap();
    let actual = rows(pool, id).await;
    let late=sqlx::query("INSERT INTO validation_exposure_source(job_id,ordinal,evidence_job_id,content) VALUES($1,$2,$1,$3)")
        .bind(id).bind(body["sources"].as_array().unwrap().len() as i32).bind(late_source).execute(&mut *old_snapshot).await;
    let error = match late {
        Ok(_) => old_snapshot.commit().await.unwrap_err(),
        Err(error) => {
            old_snapshot.rollback().await.unwrap();
            error
        }
    };
    assert!(
        ["23514", "23503", "40001", "P0002"].contains(
            &error
                .as_database_error()
                .and_then(|e| e.code())
                .unwrap()
                .as_ref()
        ),
        "stale append: {error}"
    );
    assert_eq!(
        rows(pool, id).await,
        actual,
        "stale snapshot appended history"
    );
    assert_eq!(actual[0][0]["content"], body);
    let at: DateTime<Utc> = serde_json::from_value(actual[0][0]["reserved_at"].clone()).unwrap();
    assert!((before..=after).contains(&at));
    assert_eq!(actual[0][0]["reserved_at"], actual[0][0]["checked_through"]);
    assert_eq!(actual[0][0]["reserved_at"], actual[0][0]["started_at"]);
    assert_eq!(actual[1].len(), body["sources"].as_array().unwrap().len());
    assert_eq!(actual[2].len(), body["uses"].as_array().unwrap().len());
    assert_eq!(actual[4].len(), body["children"].as_array().unwrap().len());
    assert_eq!(
        actual[3].len(),
        body["uses"]
            .as_array()
            .unwrap()
            .iter()
            .map(|u| u["observations"].as_array().unwrap().len())
            .sum::<usize>()
    );
    assert!(persist(pool, scopes, &body, Fault::None).await.is_err());
    for (index, t) in TABLES.iter().enumerate() {
        if actual[index].is_empty() {
            continue;
        }
        for sql in [
            format!("UPDATE {t} SET job_id=job_id WHERE job_id=$1"),
            format!("DELETE FROM {t} WHERE job_id=$1"),
        ] {
            assert!(
                sqlx::query(AssertSqlSafe(sql))
                    .bind(id)
                    .execute(pool)
                    .await
                    .is_err()
            );
        }
    }
    assert_eq!(rows(pool, id).await, actual);
    assert_eq!(
        super::history_barrier::revision(pool).await,
        history_revision + 1,
        "failed writes or retries advanced history"
    );
    let stale = sqlx::query("SELECT lock_validation_history($1)")
        .bind(history_revision)
        .execute(pool)
        .await
        .unwrap_err();
    assert_eq!(
        stale.as_database_error().unwrap().code().as_deref(),
        Some("40001")
    );
    assert_eq!(super::writes::rows(pool).await, original);
    assert_eq!(
        sqlx::query_scalar::<_, Value>(
            "SELECT to_jsonb(s) FROM validation_observation_inventory s WHERE job_id=$1"
        )
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap(),
        scope_before
    );
    println!(
        "holdout storage synthetic contract: {} sources, {} uses, {} overlap rows, {} child bindings; all original clocks and gaps preserved",
        actual[1].len(),
        actual[2].len(),
        actual[3].len(),
        actual[4].len()
    );
}

// Unknown/empty uses must not hide future clocks in the complete source catalogue.
// Only this transaction changes the synthetic original rows; every branch rolls back.
async fn future_source_clocks(pool: &PgPool, scopes: &ValidationRegistrationScopes, body: &Value) {
    let original = super::writes::rows(pool).await;
    for publication in [false, true] {
        let mut tx = pool.begin().await.unwrap();
        let id: Uuid = serde_json::from_value(body["sources"][0]["job_id"].clone()).unwrap();
        let mut future = body.clone();
        future["uses"] = json!([]);
        sqlx::query("SET LOCAL session_replication_role='replica'")
            .execute(&mut *tx)
            .await
            .unwrap();
        let at: DateTime<Utc> = if publication {
            let ordinal = future["sources"][0]["publications"][0]["ordinal"]
                .as_i64()
                .unwrap() as i32;
            sqlx::query_scalar("UPDATE m1_committed_unit SET committed_at=clock_timestamp()+interval '1 day' WHERE job_id=$1 AND ordinal=$2 RETURNING committed_at").bind(id).bind(ordinal).fetch_one(&mut *tx).await.unwrap()
        } else {
            sqlx::query_scalar("UPDATE m1_job SET created_at=clock_timestamp()+interval '1 day' WHERE id=$1 RETURNING created_at").bind(id).fetch_one(&mut *tx).await.unwrap()
        };
        sqlx::query("SET LOCAL session_replication_role='origin'")
            .execute(&mut *tx)
            .await
            .unwrap();
        if publication {
            future["sources"][0]["publications"][0]["committed_at"] = json!(at);
        } else {
            future["sources"][0]["registered_at"] = json!(at);
        }
        future["content_hash"] = json!("");
        future["content_hash"] = json!(
            dx::domain::policy::content_hash(&("m4-validation-exposure-history-v1", &future))
                .unwrap()
        );
        let e = insert(&mut tx, scopes, &future, Fault::None)
            .await
            .unwrap_err();
        assert_eq!(
            e.as_database_error().and_then(|e| e.code()).as_deref(),
            Some("23514"),
            "future source clock: {e}"
        );
        assert!(
            e.as_database_error()
                .unwrap()
                .message()
                .contains("later than first evaluation"),
            "wrong boundary rejected: {e}"
        );
        tx.rollback().await.unwrap();
    }
    assert_eq!(super::writes::rows(pool).await, original);
    println!(
        "future registration and publication clocks refused even with zero uses; original rows restored"
    );
}

pub(crate) async fn assert_empty_scan(pool: &PgPool, scopes: &ValidationRegistrationScopes) {
    scan::empty_history(pool, scopes).await;
}
