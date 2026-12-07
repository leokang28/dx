//! Schema40 storage boundary only: actual scopes, no claimed exposure or first-evaluation rights.
use super::*;
use dx::application::validation_registration_scope::ValidationRegistrationScopes;
use sqlx::{Postgres, Transaction};

const TABLES: [&str; 3] = [
    "validation_observation_inventory",
    "validation_observation_source",
    "validation_observation",
];
#[derive(Clone, Copy, Debug)]
enum Fault {
    None,
    MissingSeal,
    MissingSource,
    MissingKey,
    ExtraKey,
    DuplicateKey,
    WrongKey,
    ReversedKeys,
    MissingAnchor,
    SourceHash,
    Counts,
    NegativeCounts,
    EmptyCounts,
    MatchingFalseCounts,
    Parent,
    Preparation,
    Final,
    Target,
    AllUnion,
    MainUnion,
    ExtraSourceBody,
    CanonicalBudget,
}
async fn insert(
    tx: &mut Transaction<'_, Postgres>,
    scopes: &ValidationRegistrationScopes,
    fault: Fault,
) -> Result<(), sqlx::Error> {
    let id = scopes.protocol_id();
    let mut body = serde_json::to_value(scopes).unwrap();
    for s in scopes.sources() {
        if matches!(fault, Fault::MissingSource) && s.source_index() == 0 {
            continue;
        }
        let mut counts: Vec<i32> = s.purpose_counts().iter().map(|n| *n as i32).collect();
        if matches!(fault, Fault::NegativeCounts) {
            counts[0] = -1;
        }
        if matches!(fault, Fault::EmptyCounts) {
            counts.clear();
        }
        if matches!(fault, Fault::MatchingFalseCounts) {
            counts[0] += 1;
            body["sources"][s.source_index()]["purpose_counts"] = json!(counts);
        }
        if matches!(fault, Fault::Counts) {
            counts[0] += 1;
        }
        let source = if matches!(fault, Fault::MissingAnchor) {
            15
        } else {
            s.source_index() as i32
        };
        sqlx::query("INSERT INTO validation_observation_source(job_id,ordinal,source_index_hash,purpose_counts,observations,scope_hash) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(id).bind(source)
            .bind(if matches!(fault,Fault::SourceHash) {"f".repeat(64)} else {s.source_index_hash().into()})
            .bind(counts).bind(s.test().observations().len() as i32).bind(s.test().observation_scope_hash())
            .execute(&mut **tx).await?;
        let mut keys = s.test().observations().to_vec();
        if matches!(fault, Fault::ReversedKeys) && s.source_index() == 0 {
            keys.reverse();
            body["sources"][0]["test"]["observations"] = json!(keys);
        }
        if matches!(fault, Fault::ExtraKey) {
            keys.push(keys[0].clone());
        }
        if matches!(fault, Fault::DuplicateKey) {
            keys[1] = keys[0].clone();
        }
        if matches!(fault, Fault::WrongKey) {
            keys[0].observation_id = "f".repeat(64);
        }
        for (ordinal, key) in keys.iter().enumerate() {
            if matches!(fault, Fault::MissingKey) && ordinal == 0 {
                continue;
            }
            sqlx::query("INSERT INTO validation_observation(job_id,source_ordinal,ordinal,session_date,observation_id) VALUES($1,$2,$3,$4,$5)")
                .bind(id).bind(source).bind(ordinal as i32).bind(key.session_date).bind(&key.observation_id)
                .execute(&mut **tx).await?;
        }
    }
    if matches!(fault, Fault::MissingSeal) {
        return Ok(());
    }
    match fault {
        Fault::Parent => body["protocol_hash"] = json!("f".repeat(64)),
        Fault::Preparation => body["preparation_hash"] = json!("f".repeat(64)),
        Fault::Final => body["final_source"] = json!(15),
        Fault::Target => body["all_test"]["target"]["horizon"] = json!(999),
        Fault::AllUnion => body["all_test"]["physical_rows"] = json!(999),
        Fault::MainUnion => body["main_test"]["physical_rows"] = json!(999),
        Fault::ExtraSourceBody => {
            body["sources"].as_array_mut().unwrap().push(json!({}));
        }
        _ => {}
    }
    sqlx::query("INSERT INTO validation_observation_inventory(job_id,storage_version,content_hash,canonical_bytes,content,recorded_at) VALUES($1,'m4-validation-observation-storage-v1',$2,$3,$4,'1970-01-01T00:00:00Z')")
        .bind(id).bind(scopes.content_hash())
        .bind(if matches!(fault,Fault::CanonicalBudget) {134217729} else {serde_json::to_vec(scopes).unwrap().len() as i32})
        .bind(body).execute(&mut **tx).await?;
    Ok(())
}
async fn persist(
    pool: &PgPool,
    scopes: &ValidationRegistrationScopes,
    fault: Fault,
) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    if let Err(e) = insert(&mut tx, scopes, fault).await {
        tx.rollback().await?;
        return Err(e);
    }
    tx.commit().await
}
async fn rows(pool: &PgPool, id: Uuid) -> Vec<Vec<Value>> {
    let mut all = Vec::new();
    for t in TABLES {
        all.push(sqlx::query_scalar(AssertSqlSafe(format!("SELECT to_jsonb(t) FROM {t} t WHERE job_id=$1 ORDER BY to_jsonb(t)::text COLLATE \"C\"")))
            .bind(id).fetch_all(pool).await.unwrap());
    }
    all
}
pub(crate) async fn exercise(
    pool: PgPool,
    scopes: ValidationRegistrationScopes,
) -> ValidationRegistrationScopes {
    // Keep the SQL contract fixture's poll frame out of the existing deep zero-source
    // preparation stack. Same runtime/default stack; no production task or stack changes.
    tokio::spawn(async move {
        exercise_inner(&pool, &scopes).await;
        Box::pin(super::research_inputs::assert_projection(&pool, &scopes)).await;
        Box::pin(super::model_history::assert_projection(&pool, &scopes)).await;
        super::holdout::exercise(pool, scopes).await
    })
    .await
    .unwrap()
}
async fn exercise_inner(pool: &PgPool, scopes: &ValidationRegistrationScopes) {
    let id = scopes.protocol_id();
    let old = super::writes::rows(pool).await;
    let empty = rows(pool, id).await;
    assert!(empty.iter().all(Vec::is_empty));
    let mut faults = vec![
        Fault::MissingSeal,
        Fault::MissingSource,
        Fault::MissingAnchor,
        Fault::SourceHash,
        Fault::Counts,
        Fault::NegativeCounts,
        Fault::EmptyCounts,
        Fault::MatchingFalseCounts,
        Fault::Parent,
        Fault::Preparation,
        Fault::Final,
        Fault::Target,
        Fault::AllUnion,
        Fault::MainUnion,
        Fault::ExtraSourceBody,
        Fault::CanonicalBudget,
    ];
    if scopes
        .sources()
        .iter()
        .all(|s| s.test().observations().len() >= 2)
    {
        faults.extend([
            Fault::MissingKey,
            Fault::ExtraKey,
            Fault::DuplicateKey,
            Fault::WrongKey,
            Fault::ReversedKeys,
        ]);
    }
    for fault in faults {
        let e = persist(pool, scopes, fault).await.unwrap_err();
        let expected = match fault {
            Fault::MissingSeal | Fault::MissingAnchor => "23503",
            Fault::DuplicateKey => "23505",
            _ => "23514",
        };
        assert_eq!(
            e.as_database_error().and_then(|e| e.code()).as_deref(),
            Some(expected),
            "{fault:?}: {e}"
        );
        assert_eq!(rows(pool, id).await, empty, "partial rows after {fault:?}");
    }
    let before: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(pool)
        .await
        .unwrap();
    persist(pool, scopes, Fault::None).await.unwrap();
    let after: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(pool)
        .await
        .unwrap();
    let actual = rows(pool, id).await;
    assert_eq!(
        actual[0][0]["content"],
        serde_json::to_value(scopes).unwrap()
    );
    let at: chrono::DateTime<chrono::Utc> =
        serde_json::from_value(actual[0][0]["recorded_at"].clone()).unwrap();
    assert!((before..=after).contains(&at), "caller timestamp accepted");
    assert_eq!(actual[1].len(), scopes.sources().len());
    assert_eq!(
        actual[2].len(),
        scopes
            .sources()
            .iter()
            .map(|s| s.test().observations().len())
            .sum::<usize>()
    );
    for t in TABLES {
        for sql in [
            format!("UPDATE {t} SET job_id=job_id WHERE job_id=$1"),
            format!("DELETE FROM {t} WHERE job_id=$1"),
        ] {
            // Empty observation tables have no row to mutate; zero affected rows is correct.
            if t == "validation_observation" && actual[2].is_empty() {
                continue;
            }
            assert!(
                sqlx::query(AssertSqlSafe(sql))
                    .bind(id)
                    .execute(pool)
                    .await
                    .is_err()
            );
        }
    }
    assert!(
        persist(pool, scopes, Fault::None).await.is_err(),
        "duplicate seal accepted"
    );
    assert!(sqlx::query("INSERT INTO validation_observation(job_id,source_ordinal,ordinal,session_date,observation_id) VALUES($1,0,0,'2020-01-01',$2)")
        .bind(id).bind("a".repeat(64)).execute(pool).await.is_err(),"late append accepted");
    assert_eq!(rows(pool, id).await, actual);
    assert_eq!(
        super::writes::rows(pool).await,
        old,
        "scope persistence changed original registration"
    );
    println!(
        "complete observation storage: {} sources, {} physical Test rows, {} stored source keys; immutable scope only",
        scopes.sources().len(),
        scopes.all_test().physical_rows(),
        actual[2].len()
    );
}

// Reuse the scope writer before the history tables exist during the upgrade test.
pub(crate) async fn store_for_upgrade(
    pool: &PgPool,
    scopes: &ValidationRegistrationScopes,
) -> Vec<Vec<Value>> {
    persist(pool, scopes, Fault::None).await.unwrap();
    rows(pool, scopes.protocol_id()).await
}
pub(crate) async fn upgrade_rows(pool: &PgPool, id: Uuid) -> Vec<Vec<Value>> {
    rows(pool, id).await
}

// Store the original scope together with its first scan in one rollback-only contract check.
pub(super) async fn insert_for_scan(
    tx: &mut Transaction<'_, Postgres>,
    scopes: &ValidationRegistrationScopes,
) -> Result<(), sqlx::Error> {
    insert(tx, scopes, Fault::None).await
}
