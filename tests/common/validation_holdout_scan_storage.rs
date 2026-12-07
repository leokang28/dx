//! Real scan/first-start storage contracts over the existing actual source fixture.
use super::*;
use dx::application::{
    validation_holdout_encoding::ValidationHoldoutEncoding,
    validation_protocol::ValidationProtocolRequest,
    validation_registration::{
        ValidationRegistrationQuery, ValidationRegistrationRepository,
        ValidationRegistrationRequest,
    },
    validation_registration_scope::{
        ValidationRegistrationScopeQuery, ValidationRegistrationScopeRepository,
    },
};

#[path = "validation_first_evaluation.rs"]
mod first_evaluation;

fn seal(body: &mut Value) {
    body["content_hash"] = json!("");
    body["content_hash"] = json!(
        dx::domain::policy::content_hash(&(body["version"].as_str().unwrap(), &*body)).unwrap()
    );
}
async fn proof(
    tx: &mut Transaction<'_, Postgres>,
    body: &Value,
    oversized: bool,
) -> Result<(), sqlx::Error> {
    sqlx::query("WITH input AS (SELECT $1::jsonb b), sized AS (SELECT CASE WHEN $2 THEN jsonb_set(b,'{storage_budget_probe}',to_jsonb(repeat('x',146800640))) ELSE b END b FROM input) INSERT INTO validation_holdout_scan(job_id,storage_version,content_hash,protocol_hash,scope_hash,inventory_hash,ledger_hash,producer_version,producer_build_fingerprint,snapshot_revision,snapshot_read_at,canonical_bytes,content,recorded_at) SELECT (b#>>'{identity,protocol_id}')::uuid,'m4-validation-history-scan-storage-v1',b->>'content_hash',b#>>'{identity,protocol_hash}',b#>>'{identity,scope_hash}',b->>'inventory_hash',b->>'ledger_hash',b->>'producer_version',b->>'producer_build_fingerprint',(b->>'snapshot_revision')::bigint,(b->>'snapshot_read_at')::timestamptz,$3,b,'1970-01-01T00:00:00Z' FROM sized")
        .bind(body).bind(oversized).bind(serde_json::to_vec(body).unwrap().len() as i32).execute(&mut **tx).await?;
    Ok(())
}
async fn stored(pool: &PgPool, id: Uuid) -> Vec<Value> {
    sqlx::query_scalar("SELECT to_jsonb(s) FROM validation_holdout_scan s WHERE job_id=$1")
        .bind(id)
        .fetch_all(pool)
        .await
        .unwrap()
}
fn rejected(e: &sqlx::Error, name: &str) {
    let code = e.as_database_error().and_then(|e| e.code());
    assert!(
        matches!(
            code.as_deref(),
            Some("23514" | "23503" | "23505" | "40001" | "P0002")
        ),
        "{name}: {e}"
    );
}
pub(super) async fn exercise_before(
    pool: &PgPool,
    scopes: &ValidationRegistrationScopes,
    encoded: &ValidationHoldoutEncoding,
) {
    let id = scopes.protocol_id();
    let ledger: Value = serde_json::from_str(encoded.ledger()).unwrap();
    let original: Value = serde_json::from_str(encoded.scan()).unwrap();
    let before = rows(pool, id).await;
    let revision = super::super::history_barrier::revision(pool).await;
    assert!(stored(pool, id).await.is_empty());
    // Check the complete, real nonempty/empty document before testing single faults.
    let mut tx = pool.begin().await.unwrap();
    // A source may legitimately become terminal after the snapshot without publishing.
    let changing: Option<(Uuid, i32)> = sqlx::query_as("SELECT j.id,s.ordinal::int FROM jsonb_array_elements($1::jsonb) WITH ORDINALITY s(v,ordinal) JOIN m1_job j ON j.id=(s.v->>'job_id')::uuid WHERE j.state='queued' ORDER BY s.ordinal LIMIT 1").bind(&ledger["sources"]).fetch_optional(&mut *tx).await.unwrap();
    if let Some((source_id, index)) = changing {
        sqlx::query("UPDATE m1_job SET state='cancelled',updated_at=clock_timestamp() WHERE id=$1")
            .bind(source_id)
            .execute(&mut *tx)
            .await
            .unwrap();
        assert_eq!(original["source_states"][(index - 1) as usize], "queued");
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT revision FROM validation_history_revision WHERE singleton"
            )
            .fetch_one(&mut *tx)
            .await
            .unwrap(),
            revision
        );
    }
    proof(&mut tx, &original, false).await.unwrap();
    insert_with_scan(
        &mut tx,
        scopes,
        &ledger,
        Fault::None,
        Some(encoded.scan_hash()),
    )
    .await
    .unwrap();
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *tx)
        .await
        .unwrap();
    let (body,at,first):(Value,DateTime<Utc>,DateTime<Utc>)=sqlx::query_as("SELECT s.content,s.recorded_at,h.reserved_at FROM validation_holdout_scan s JOIN validation_holdout_start h USING(job_id) WHERE s.job_id=$1").bind(id).fetch_one(&mut *tx).await.unwrap();
    assert_eq!(body, original);
    assert!(encoded.snapshot_read_at() <= at && at <= first);
    if changing.is_some() {
        println!(
            "original scan source state remains queued while its real current state is cancelled; unchanged revision and complete store accepted before rollback"
        );
    }
    tx.rollback().await.unwrap();
    // Direct SQL may lie about canonical_bytes. Two individually legal 140MiB documents
    // must still fail the shared physical allowance, independently of application admission.
    if scopes.all_test().physical_rows() == 0
        && original["children"]["reservations"]
            .as_array()
            .unwrap()
            .is_empty()
    {
        let mut tx = pool.begin().await.unwrap();
        proof(&mut tx, &original, true).await.unwrap();
        insert_with_scan(
            &mut tx,
            scopes,
            &ledger,
            Fault::StorageBudget,
            Some(encoded.scan_hash()),
        )
        .await
        .unwrap();
        let e = sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
            .execute(&mut *tx)
            .await
            .unwrap_err();
        assert!(
            e.as_database_error()
                .unwrap()
                .message()
                .contains("scan and complete original holdout exceed shared storage budget"),
            "{e}"
        );
        tx.rollback().await.unwrap();
        assert_eq!(rows(pool, id).await, before);
        assert!(stored(pool, id).await.is_empty());
        println!(
            "two individually bounded physical documents exceed the original shared 256MiB allowance and roll back"
        );
    }
    let mut faults = vec![
        "missing_start",
        "missing_scan",
        "wrong_root",
        "wrong_ledger",
        "missing_record",
        "wrong_record",
        "missing_diagnostic",
        "negative_count",
        "source_count",
        "source_state",
        "future_clock",
        "past_clock",
        "old_revision",
        "own_revision_advance",
        "producer",
        "child_declaration",
    ];
    if !original["children"]["reservations"]
        .as_array()
        .unwrap()
        .is_empty()
    {
        faults.push("child_reservation");
    }
    if !original["child_relations"].as_array().unwrap().is_empty() {
        faults.push("child_relation");
    }
    if !original["prior_ledgers"].as_array().unwrap().is_empty() {
        faults.push("prior_ledger");
    }
    if !original["prior_scans"].as_array().unwrap().is_empty() {
        faults.extend([
            "missing_reference",
            "wrong_reference_root",
            "wrong_reference_clock",
            "forged_reference_scan",
        ]);
        if original["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["origin"]["origin"]["kind"] == "unverified_recorded_use")
        {
            faults.extend(["omit_legacy_claim", "rewrite_legacy_reason"]);
        }
    }
    for fault in &faults {
        let mut body = original.clone();
        let mut ledger = ledger.clone();
        match *fault {
            "wrong_ledger" => body["ledger_hash"] = json!("f".repeat(64)),
            "missing_record" => {
                body["records"].as_array_mut().unwrap().pop();
            }
            "wrong_record" => body["records"][0]["facts"]["evidence_hash"] = json!("f".repeat(64)),
            "missing_diagnostic" => {
                body["records"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("used_rows");
            }
            "negative_count" => body["records"][0]["physical_rows"] = json!(-1),
            "source_count" => body["source_counts"][0] = json!(0),
            "source_state" => body["source_states"][0] = json!("fabricated"),
            "future_clock" => body["snapshot_read_at"] = json!(Utc::now() + Duration::days(1)),
            "past_clock" => body["snapshot_read_at"] = json!("1970-01-01T00:00:00Z"),
            "old_revision" => body["snapshot_revision"] = json!(revision + 1),
            "producer" => body["producer_version"] = json!("different"),
            "child_declaration" => {
                body["children"]["declarations"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
            }
            "child_reservation" => {
                body["children"]["reservations"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
            }
            "child_relation" => {
                body["child_relations"].as_array_mut().unwrap().pop();
            }
            "missing_reference" => {
                body["prior_scans"].as_array_mut().unwrap().pop();
            }
            "wrong_reference_root" => body["prior_scans"][0]["ledger_hash"] = json!("f".repeat(64)),
            "wrong_reference_clock" => {
                body["prior_scans"][0]["first_evaluation_at"] = json!("1970-01-01T00:00:00Z")
            }
            "forged_reference_scan" => {
                body["prior_scans"][0]["scan"] = json!({"content_hash":"f".repeat(64),"producer_version":"m4-validation-holdout-encoding-v1","producer_build_fingerprint":"e".repeat(64),"snapshot_revision":0,"snapshot_read_at":"1970-01-01T00:00:00Z","recorded_at":"1970-01-01T00:00:00Z"})
            }
            "omit_legacy_claim" | "rewrite_legacy_reason" => {
                let n = body["records"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .position(|r| r["origin"]["origin"]["kind"] == "unverified_recorded_use")
                    .unwrap();
                if *fault == "omit_legacy_claim" {
                    body["records"].as_array_mut().unwrap().remove(n);
                    ledger["uses"].as_array_mut().unwrap().remove(n);
                    body["use_counts"][3] = json!(body["use_counts"][3].as_u64().unwrap() - 1);
                } else {
                    body["records"][n]["unknown_reason"] = json!("rewritten_unknown");
                    ledger["uses"][n]["unknown_reason"] = json!("rewritten_unknown");
                }
                ledger["content_hash"] = json!("");
                ledger["content_hash"] = json!(
                    dx::domain::policy::content_hash(&(
                        "m4-validation-exposure-history-v1",
                        &ledger
                    ))
                    .unwrap()
                );
                body["ledger_hash"] = ledger["content_hash"].clone();
            }
            "prior_ledger" => {
                body["prior_ledgers"].as_array_mut().unwrap().pop();
            }
            _ => {}
        }
        seal(&mut body);
        let mut tx = pool.begin().await.unwrap();
        let result = async {
            if *fault != "missing_scan" {
                proof(&mut tx, &body, false).await?;
            }
            if *fault == "own_revision_advance" {
                let changed = sqlx::query(
                    "UPDATE validation_history_revision SET revision=revision+1 WHERE singleton",
                )
                .execute(&mut *tx)
                .await?;
                assert_eq!(changed.rows_affected(), 1);
            }
            if *fault != "missing_start" {
                insert_with_scan(
                    &mut tx,
                    scopes,
                    &ledger,
                    Fault::None,
                    Some(if *fault == "wrong_root" {
                        "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
                    } else {
                        body["content_hash"].as_str().unwrap()
                    }),
                )
                .await?;
            }
            sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
                .execute(&mut *tx)
                .await?;
            Ok::<(), sqlx::Error>(())
        }
        .await;
        let error = result.unwrap_err();
        if *fault == "own_revision_advance" {
            assert_eq!(
                error.as_database_error().unwrap().code().as_deref(),
                Some("40001")
            );
        }
        rejected(&error, fault);
        tx.rollback().await.unwrap();
        assert_eq!(rows(pool, id).await, before, "{fault}");
        assert!(stored(pool, id).await.is_empty());
        assert_eq!(
            super::super::history_barrier::revision(pool).await,
            revision
        );
    }
    println!(
        "actual scan storage complete: {} original sources/{} uses, {} rejection cases; all rows/revision roll back",
        encoded.counts()[0],
        encoded.counts()[1],
        faults.len()
    );
}

pub(in super::super) async fn exercise_committed(
    pool: &PgPool,
    template: &ValidationProtocolRequest,
) {
    let store = PgStore::for_fixtures(pool.clone());
    let request = super::super::writes::renamed(template, "scan-commit");
    let registered = store
        .create_validation_job(
            ValidationRegistrationRequest {
                request: &request,
                reserved_bytes: 0,
                previous_source_bytes: 0,
                previous_visits: 0,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let scopes = store
        .validation_registration_scopes(
            ValidationRegistrationScopeQuery {
                registration: &registered,
                reserved_bytes: 0,
                previous_source_bytes: registered.source_bytes_used(),
                previous_visits: registered.reference_visits(),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    super::super::observations::store_for_upgrade(pool, &scopes).await;
    let children =
        super::super::super::validation_history_children::declarations(&registered, &scopes);
    super::super::super::validation_first_record::prepare_prefix(&store, &children).await;
    let history = super::super::super::validation_history_complete::read(&store, &scopes).await;
    let encoded =
        super::super::super::validation_holdout_encoding::assert_encoding(&history, &scopes);
    let id = scopes.protocol_id();
    let ledger: Value = serde_json::from_str(encoded.ledger()).unwrap();
    let body: Value = serde_json::from_str(encoded.scan()).unwrap();
    let original_registration = super::super::writes::rows(pool).await;
    // Neither half can be independently committed.
    for missing_scan in [false, true] {
        let mut tx = pool.begin().await.unwrap();
        if missing_scan {
            insert_with_scan(
                &mut tx,
                &scopes,
                &ledger,
                Fault::None,
                Some(encoded.scan_hash()),
            )
            .await
            .unwrap();
        } else {
            proof(&mut tx, &body, false).await.unwrap();
        }
        rejected(&tx.commit().await.unwrap_err(), "partial commit");
        assert!(stored(pool, id).await.is_empty());
        assert!(rows(pool, id).await.iter().all(Vec::is_empty));
    }
    // Separate transactions: an old RR view is established before the actual complete commit.
    let mut stale = pool.begin().await.unwrap();
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *stale)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM validation_holdout_start WHERE job_id=$1"
        )
        .bind(id)
        .fetch_one(&mut *stale)
        .await
        .unwrap(),
        0
    );
    let mut tx = pool.begin().await.unwrap();
    proof(&mut tx, &body, false).await.unwrap();
    insert_with_scan(
        &mut tx,
        &scopes,
        &ledger,
        Fault::None,
        Some(encoded.scan_hash()),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let saved = stored(pool, id).await;
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0]["content"], body);
    let start = rows(pool, id).await;
    assert_eq!(start[0][0]["scan_hash"], encoded.scan_hash());
    let late = proof(&mut stale, &body, false).await;
    let e = match late {
        Ok(()) => stale.commit().await.unwrap_err(),
        Err(e) => {
            stale.rollback().await.unwrap();
            e
        }
    };
    rejected(&e, "stale late proof");
    let mut tx = pool.begin().await.unwrap();
    rejected(
        &proof(&mut tx, &body, false).await.unwrap_err(),
        "duplicate proof",
    );
    tx.rollback().await.unwrap();
    for sql in [
        "UPDATE validation_holdout_scan SET content=content WHERE job_id=$1",
        "DELETE FROM validation_holdout_scan WHERE job_id=$1",
        "UPDATE validation_holdout_start SET scan_hash=NULL WHERE job_id=$1",
    ] {
        let e = sqlx::query(sql).bind(id).execute(pool).await.unwrap_err();
        assert_eq!(
            e.as_database_error().unwrap().code().as_deref(),
            Some("55000")
        );
    }
    assert_eq!(stored(pool, id).await, saved);
    assert_eq!(rows(pool, id).await, start);
    assert_eq!(
        super::super::history_barrier::revision(pool).await,
        encoded.snapshot_revision() + 1
    );
    assert_eq!(
        super::super::writes::rows(pool).await,
        original_registration
    );
    let read = store
        .validation_registration(
            ValidationRegistrationQuery {
                job_id: id,
                reserved_bytes: 0,
                previous_source_bytes: 0,
                previous_visits: 0,
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    assert_eq!(read.document().content(), registered.document().content());
    println!(
        "actual scan committed atomically: complete original body/root/first clock immutable, missing halves and stale/duplicate proof rejected; original registration preserved"
    );
    super::super::super::validation_scan_document::assert_stored(pool, &scopes).await;
    // Keep the complete restoration/fault suite off the already deep upstream fixture
    // poll stack. The runtime and test threads still use their default stack size.
    let read_pool = pool.clone();
    tokio::spawn(async move {
        super::super::super::validation_first_record::exercise(&read_pool, &scopes).await;
    })
    .await
    .unwrap();
}

pub(super) async fn old_snapshot(pool: &PgPool, id: Uuid) -> Transaction<'_, Postgres> {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM validation_holdout_start WHERE job_id=$1"
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .unwrap(),
        0
    );
    tx
}
pub(super) async fn reject_legacy(
    pool: &PgPool,
    id: Uuid,
    encoded: &ValidationHoldoutEncoding,
    mut old: Transaction<'_, Postgres>,
) {
    let mut body: Value = serde_json::from_str(encoded.scan()).unwrap();
    let result = proof(&mut old, &body, false).await;
    let e = match result {
        Ok(()) => old.commit().await.unwrap_err(),
        Err(e) => {
            old.rollback().await.unwrap();
            e
        }
    };
    rejected(&e, "old RR cannot add scan to legacy first start");
    // Even refreshing the token cannot convert an old NULL marker into a certified start.
    body["snapshot_revision"] = json!(super::super::history_barrier::revision(pool).await);
    seal(&mut body);
    let mut tx = pool.begin().await.unwrap();
    rejected(
        &proof(&mut tx, &body, false).await.unwrap_err(),
        "fresh append to legacy start",
    );
    tx.rollback().await.unwrap();
    assert!(stored(pool, id).await.is_empty());
    assert!(rows(pool, id).await[0][0]["scan_hash"].is_null());
    println!(
        "legacy first evaluation remains without scan evidence after actual stale and fresh late-append attempts"
    );
}

pub(super) async fn empty_history(pool: &PgPool, scopes: &ValidationRegistrationScopes) {
    let store = PgStore::for_fixtures(pool.clone());
    let actual = super::super::super::validation_history_complete::read(&store, scopes).await;
    assert_eq!(actual.source_counts(), &[0, 0, 0]);
    assert!(actual.uses().is_empty());
    assert!(!scopes.all_test().observations().is_empty());
    let encoded =
        super::super::super::validation_holdout_encoding::assert_encoding(&actual, scopes);
    let ledger: Value = serde_json::from_str(encoded.ledger()).unwrap();
    let body: Value = serde_json::from_str(encoded.scan()).unwrap();
    let mut tx = pool.begin().await.unwrap();
    super::super::observations::insert_for_scan(&mut tx, scopes)
        .await
        .unwrap();
    proof(&mut tx, &body, false).await.unwrap();
    insert_with_scan(
        &mut tx,
        scopes,
        &ledger,
        Fault::None,
        Some(encoded.scan_hash()),
    )
    .await
    .unwrap();
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert!(stored(pool, scopes.protocol_id()).await.is_empty());
    assert_eq!(
        super::super::history_barrier::revision(pool).await,
        encoded.snapshot_revision()
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM validation_observation_inventory WHERE job_id=$1"
        )
        .bind(scopes.protocol_id())
        .fetch_one(pool)
        .await
        .unwrap(),
        0
    );
    println!(
        "actual M3-only scan: nonempty protected observations, zero old sources/uses and complete current child declarations pass scope/scan/first-start constraints together and all roll back"
    );
}

// One actual M0–M4 fixture covers both scan modes. Do not attach the scan fault
// matrix to every existing upstream/registration test that uses the old ledger.
#[sqlx::test(migrations = "./migrations")]
async fn validation_holdout_scan_actual_storage_atomic_and_legacy_contracts(pool: PgPool) {
    use dx::application::{
        research_runs::ResearchRepository, validation_manifest::ValidationScenarioKind,
        validation_sources::ValidationSourceSelection,
    };
    let (store, _, mut review_request, review) =
        super::super::super::validation_schema::ready(&pool).await;
    let mut research = match &review_request.manifest.scenarios[0].evaluation {
        ValidationScenarioKind::Main { source } => match source.as_ref() {
            ValidationSourceSelection::RegisteredRun { research, .. } => research.as_ref().clone(),
            _ => panic!("actual registered source required"),
        },
        _ => panic!("actual main source required"),
    };
    // Reuse the known synthetic dates; all source rows stay unchanged.
    for part in [
        &mut research.partitions.train,
        &mut research.partitions.tune,
        &mut research.partitions.calibration,
        &mut research.partitions.test,
    ] {
        part.start -= Duration::days(10);
        part.end -= Duration::days(10);
        part.label_read_as_of -= Duration::days(10);
    }
    research.retry.lease_seconds = 300;
    research.retry.unit_timeout_seconds = 300;
    research.retry.progress_timeout_seconds = 360;
    research.retry.total_timeout_seconds = 86400;
    let registered_request =
        super::super::super::validation_registered_sources::protocol(&research);
    review_request.retry.unit_timeout_seconds = 300;
    review_request.retry.progress_timeout_seconds = 360;
    review_request
        .manifest
        .scenarios
        .retain(|s| !matches!(s.evaluation, ValidationScenarioKind::TrainingWindow { .. }));
    review_request
        .release
        .required_scenario_ids
        .retain(|s| s != "window");
    review_request.manifest.scenarios[0].evaluation = ValidationScenarioKind::Main {
        source: Box::new(ValidationSourceSelection::RetrospectiveReview { comparison: review }),
    };
    for (template, name, nonempty) in [
        (&registered_request, "scan-registered", true),
        (&review_request, "scan-review", false),
    ] {
        let request = super::super::writes::renamed(template, name);
        let registered = store
            .create_validation_job(
                ValidationRegistrationRequest {
                    request: &request,
                    reserved_bytes: 0,
                    previous_source_bytes: 0,
                    previous_visits: 0,
                },
                &|| Ok(()),
            )
            .await
            .unwrap();
        let scopes = store
            .validation_registration_scopes(
                ValidationRegistrationScopeQuery {
                    registration: &registered,
                    reserved_bytes: 0,
                    previous_source_bytes: registered.source_bytes_used(),
                    previous_visits: registered.reference_visits(),
                    timeout_seconds: 300,
                },
                &|| Ok(()),
            )
            .await
            .unwrap();
        assert_eq!(!scopes.all_test().observations().is_empty(), nonempty);
        super::super::observations::store_for_upgrade(&pool, &scopes).await;
        if nonempty {
            let declarations = super::super::super::validation_history_children::declarations(
                &registered,
                &scopes,
            );
            let research = match declarations.declarations()[0].selection() {
                ValidationSourceSelection::RegisteredRun { research, .. } => research.as_ref(),
                _ => panic!("registered declaration required"),
            };
            assert_eq!(
                store.create_research_job(research).await.unwrap().state,
                "queued"
            );
        }
        let actual = super::super::super::validation_history_complete::read(&store, &scopes).await;
        let encoded =
            super::super::super::validation_holdout_encoding::assert_encoding(&actual, &scopes);
        exercise_before(&pool, &scopes, &encoded).await;
        let stale = old_snapshot(&pool, scopes.protocol_id()).await;
        let ledger: Value = serde_json::from_str(encoded.ledger()).unwrap();
        persist(&pool, &scopes, &ledger, Fault::None).await.unwrap();
        reject_legacy(&pool, scopes.protocol_id(), &encoded, stale).await;
    }
    exercise_committed(&pool, &registered_request).await;
    // Keep the new writer phase off the deep upstream fixture's poll stack.
    tokio::spawn(async move {
        first_evaluation::exercise(&pool, &registered_request, &review_request).await;
    })
    .await
    .unwrap();
}
