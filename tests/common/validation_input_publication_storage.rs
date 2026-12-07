//! Schema47 checks consume actual prepared bytes once. No upstream workflow is rebuilt per case.
use dx::application::{
    validation_input_publication::{PreparedValidationInputWrite, ValidationInputWriteKind},
    validation_statistics_encoding::{
        VALIDATION_STATISTICS_STORAGE_VERSION, ValidationStatisticsEncoding,
    },
};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

// The fixture reuses only the complete source/unit upload SQL from this four-query module.
#[path = "validation_calibration_preparation.rs"]
mod calibration;
#[path = "validation_calibration_storage.rs"]
mod calibration_storage;
#[path = "validation_calibration_writes.rs"]
mod calibration_writes;
pub(super) use calibration::ExpectedCalibration;
#[allow(dead_code)]
#[path = "../../src/infrastructure/validation_statistics_inserts.rs"]
mod inserts;
#[path = "validation_publication_usage.rs"]
mod usage;
#[path = "validation_input_writes.rs"]
mod writes;

#[path = "validation_source_completion.rs"]
mod completion;
#[path = "validation_raw_preparation.rs"]
mod raw;

#[path = "validation_threshold_preparation.rs"]
mod threshold;

pub(super) async fn verify_threshold_units(
    pool: &PgPool,
    encoding: &ValidationStatisticsEncoding,
    prepared: &[PreparedValidationInputWrite],
    plan: &dx::application::validation_work_plan::ValidationStatisticsPlan,
) {
    let case = Case {
        id: prepared[0].protocol_id(),
        owner: Uuid::new_v4(),
        encoding,
        writes: prepared,
    };
    let before = serde_json::to_vec(&writes::snapshot(pool, case.id).await).unwrap();
    case.publish_inputs(pool, plan).await;
    let saved = serde_json::to_vec(&writes::snapshot(pool, case.id).await).unwrap();
    Box::pin(threshold::verify(
        pool,
        &case,
        plan,
        before.capacity() + saved.capacity(),
    ))
    .await;
    assert_eq!(
        serde_json::to_vec(&writes::snapshot(pool, case.id).await).unwrap(),
        saved
    );
    let original: Vec<serde_json::Value> = serde_json::from_slice(&before).unwrap();
    writes::restore(pool, case.id, &original).await;
    assert_eq!(writes::snapshot(pool, case.id).await, original);
}

pub(super) async fn verify_source_completion(
    pool: &PgPool,
    encoding: &ValidationStatisticsEncoding,
    prepared: &[PreparedValidationInputWrite],
    plan: &dx::application::validation_work_plan::ValidationStatisticsPlan,
    reserved: usize,
) {
    let case = Case {
        id: prepared[0].protocol_id(),
        owner: sqlx::query_scalar("SELECT owner_token FROM m1_job WHERE id=$1")
            .bind(prepared[0].protocol_id())
            .fetch_one(pool)
            .await
            .unwrap(),
        encoding,
        writes: prepared,
    };
    let before = writes::snapshot(pool, case.id).await;
    case.publish_inputs(pool, plan).await;
    let saved = writes::snapshot(pool, case.id).await;
    let snapshots = 4
        * (serde_json::to_vec(&before).unwrap().len() + serde_json::to_vec(&saved).unwrap().len());
    Box::pin(completion::verify(pool, &case, plan, reserved + snapshots)).await;
    assert_eq!(writes::snapshot(pool, case.id).await, saved);
    writes::restore(pool, case.id, &before).await;
    assert_eq!(writes::snapshot(pool, case.id).await, before);
}

type Tx<'a> = Transaction<'a, Postgres>;

pub(super) async fn verify_raw(
    pool: &PgPool,
    encoding: &ValidationStatisticsEncoding,
    prepared: &[PreparedValidationInputWrite],
    plan: &dx::application::validation_work_plan::ValidationStatisticsPlan,
) {
    let case = Case {
        id: prepared[0].protocol_id(),
        owner: Uuid::new_v4(),
        encoding,
        writes: prepared,
    };
    let before = writes::snapshot(pool, case.id).await;
    case.publish_inputs(pool, plan).await;
    Box::pin(raw::verify_loaded(pool, &case, plan)).await;
    writes::restore(pool, case.id, &before).await;
}

pub(super) async fn verify_calibration(
    pool: &PgPool,
    encoding: &ValidationStatisticsEncoding,
    prepared: &[PreparedValidationInputWrite],
    plan: &dx::application::validation_work_plan::ValidationStatisticsPlan,
    expected: Option<ExpectedCalibration>,
) {
    Box::pin(verify_raw(pool, encoding, prepared, plan)).await;
    let case = Case {
        id: prepared[0].protocol_id(),
        owner: Uuid::new_v4(),
        encoding,
        writes: prepared,
    };
    Box::pin(calibration::verify(pool, &case, plan, expected.as_ref())).await;
}

/// Reuse retained nonempty sources to prove the new reader, without rerunning the
/// already verified writer/DDL fault matrices or rebuilding research/model jobs.
#[cfg(not(test))] // Standalone retained-database harness; SQLx uses the original full fixture.
pub(super) async fn verify_calibration_restoration(
    pool: &PgPool,
    encoding: &ValidationStatisticsEncoding,
    prepared: &[PreparedValidationInputWrite],
    plan: &dx::application::validation_work_plan::ValidationStatisticsPlan,
    expected: ExpectedCalibration,
) {
    use dx::application::{
        validation_calibration_preparation::prepare_validation_calibration,
        validation_cohorts::ValidationEvaluationPurpose,
    };
    let case = Case {
        id: prepared[0].protocol_id(),
        owner: Uuid::new_v4(),
        encoding,
        writes: prepared,
    };
    let before = writes::snapshot(pool, case.id).await;
    let reserved = 4 * serde_json::to_vec(&before).unwrap().len();
    case.publish_inputs(pool, plan).await;
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let store = dx::infrastructure::facts::PgStore::for_fixtures(one.clone());
    let mut q = calibration::request(&case, plan, 0, expected.component);
    q.reserved_bytes += reserved;
    let original = Box::pin(prepare_validation_calibration(&store, q, &|| Ok(())))
        .await
        .unwrap();
    let population = original.calibration();
    assert_eq!(
        (
            population.scan().original_counts().registered,
            population.fit().eligible_samples(),
            population.fit().positive_samples(),
            population.fit().negative_samples(),
            population.purposes()[&ValidationEvaluationPurpose::TestEvaluation].registered,
            population.fit().status()
        ),
        (
            expected.registered,
            expected.eligible,
            expected.positive,
            expected.negative,
            expected.test,
            expected.status
        )
    );
    assert_eq!(original.pages().len(), expected.registered.div_ceil(128));
    assert!(expected.registered > 0);
    one.close().await;
    Box::pin(calibration_writes::verify_restoration(
        pool, &case, &original, plan, reserved,
    ))
    .await;
    writes::restore(pool, case.id, &before).await;
    eprintln!(
        "focused Calibration restoration: original {} rows/{} pages, {} eligible/{:?}, independent Test {}; fixture fully restored",
        expected.registered,
        original.pages().len(),
        expected.eligible,
        expected.status,
        expected.test
    );
}

/// The retained 44-row fixture exercises the new all-eight path; the 132-row case
/// also runs the original complete predecessor chain through verify_calibration.
#[cfg(not(test))]
pub(super) async fn verify_source_probabilities(
    pool: &PgPool,
    encoding: &ValidationStatisticsEncoding,
    prepared: &[PreparedValidationInputWrite],
    plan: &dx::application::validation_work_plan::ValidationStatisticsPlan,
    expected: ExpectedCalibration,
) {
    let case = Case {
        id: prepared[0].protocol_id(),
        owner: Uuid::new_v4(),
        encoding,
        writes: prepared,
    };
    let before = serde_json::to_vec(&writes::snapshot(pool, case.id).await)
        .unwrap()
        .into_boxed_slice();
    case.publish_inputs(pool, plan).await;
    let saved = serde_json::to_vec(&writes::snapshot(pool, case.id).await)
        .unwrap()
        .into_boxed_slice();
    Box::pin(calibration_writes::verify_source_calibrations(
        pool,
        &case,
        plan,
        &saved,
        before.len() + 128,
        Some(&expected),
    ))
    .await;
    assert_eq!(
        serde_json::to_vec(&writes::snapshot(pool, case.id).await)
            .unwrap()
            .as_slice(),
        saved.as_ref()
    );
    let original: Vec<serde_json::Value> = serde_json::from_slice(&before).unwrap();
    writes::restore(pool, case.id, &original).await;
    assert_eq!(writes::snapshot(pool, case.id).await, original);
}

pub(super) async fn verify_writes(
    pool: &PgPool,
    encoding: &ValidationStatisticsEncoding,
    prepared: &[PreparedValidationInputWrite],
) {
    let case = Case {
        id: prepared[0].protocol_id(),
        owner: Uuid::new_v4(),
        encoding,
        writes: prepared,
    };
    Box::pin(writes::verify(pool, &case)).await;
}

pub(super) async fn verify_usage(
    pool: &PgPool,
    encoding: ValidationStatisticsEncoding,
    writes: Vec<PreparedValidationInputWrite>,
) {
    // Run the recovery/retry fixture on a fresh poll stack. Its final writer restores
    // complete original research bodies; it must not inherit the preparation poll chain.
    let pool = pool.clone();
    tokio::spawn(async move {
        let case = Case {
            id: writes[0].protocol_id(),
            owner: Uuid::new_v4(),
            encoding: &encoding,
            writes: &writes,
        };
        Box::pin(writes::verify(&pool, &case)).await;
        Box::pin(usage::verify(&pool, &case)).await;
    })
    .await
    .unwrap();
}

pub(super) async fn verify(
    pool: &PgPool,
    encoding: &ValidationStatisticsEncoding,
    writes: &[PreparedValidationInputWrite],
    persist: bool,
) {
    assert!(!writes.is_empty());
    let id = writes[0].protocol_id();
    let case = Case {
        id,
        owner: Uuid::new_v4(),
        encoding,
        writes,
    };
    let before: serde_json::Value =
        sqlx::query_scalar("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(
        before["generation"], 0,
        "use a freshly registered actual protocol"
    );
    assert!(writes.iter().all(|w| w.protocol_id() == id));
    let mut tx = case.setup(pool).await;
    let first = &writes[0];
    case.anchor(&mut tx, first, 0).await.unwrap();
    sqlx::raw_sql("SET CONSTRAINTS ALL IMMEDIATE; SET CONSTRAINTS ALL DEFERRED")
        .execute(&mut *tx)
        .await
        .unwrap();
    // All fault variants share the same actual bodies and one setup, rolling back only the variant.
    for fault in [
        "stale_owner",
        "wrong_hash",
        "scan_before_work",
        "budget_reset",
        "source_immutable",
    ] {
        sqlx::raw_sql("SAVEPOINT fault")
            .execute(&mut *tx)
            .await
            .unwrap();
        let result = match fault {
            "stale_owner" => sqlx::query("SELECT validation_statistics_owner($1,1,$2)").bind(id).bind(Uuid::nil()).execute(&mut *tx).await,
            "source_immutable" => sqlx::query("UPDATE validation_evaluation_publication_source SET source_bytes=source_bytes WHERE job_id=$1").bind(id).execute(&mut *tx).await,
            "budget_reset" => {
                sqlx::query("INSERT INTO validation_statistics_receipt(job_id,ordinal,unit_hash,result_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes) SELECT u.job_id,u.ordinal,u.content_hash,u.content_hash,1,$2,p.source_bytes,p.reference_visits,p.workspace_peak_bytes FROM validation_statistics_unit u JOIN validation_statistics_plan p USING(job_id) WHERE u.job_id=$1 AND u.ordinal=0")
                    .bind(id).bind(case.owner).execute(&mut *tx).await
            }
            _ => {
                let scan = writes.iter().find(|w| w.source_index() == 0 && matches!(w.kind(), ValidationInputWriteKind::CompleteScan {..})).unwrap();
                let hash = if fault == "wrong_hash" { "0".repeat(64) } else { scan.content_hash().into() };
                case.scan(&mut tx, scan, &hash).await.unwrap();
                sqlx::query("SET CONSTRAINTS ALL IMMEDIATE").execute(&mut *tx).await
            }
        };
        // A genuinely empty source can have no day/page work; premature-scan is then inapplicable.
        if fault == "scan_before_work" && result.is_ok() {
            let required: i64 = sqlx::query_scalar("SELECT count(*) FROM validation_statistics_unit WHERE job_id=$1 AND content#>>'{work,source_index}'='0' AND content#>>'{work,kind}' IN ('original_day','evaluation_page')")
                .bind(id).fetch_one(&mut *tx).await.unwrap();
            assert_eq!(required, 0);
        } else {
            rejected(result, fault);
        }
        sqlx::raw_sql("ROLLBACK TO SAVEPOINT fault; RELEASE SAVEPOINT fault")
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    let pages: Vec<_> = writes
        .iter()
        .filter(|w| {
            w.source_index() == 0 && matches!(w.kind(), ValidationInputWriteKind::Page { .. })
        })
        .collect();
    if let Some(first_page) = pages.first() {
        let ValidationInputWriteKind::Page { unit_ordinal, .. } = first_page.kind() else {
            unreachable!()
        };
        case.prefix(&mut tx, *unit_ordinal).await;
        for fault in [
            "body_without_receipt",
            "receipt_without_body",
            "result_mismatch",
            "wrong_unit",
            "wrong_source",
            "owner_expires_before_commit",
        ] {
            sqlx::raw_sql("SAVEPOINT fault")
                .execute(&mut *tx)
                .await
                .unwrap();
            let result = match fault {
                "wrong_unit" => case.page(&mut tx, first_page, 0, 0).await,
                "wrong_source" => case.page(&mut tx, first_page, 15, *unit_ordinal).await,
                _ => {
                    if fault != "receipt_without_body" {
                        case.page(&mut tx, first_page, 0, *unit_ordinal)
                            .await
                            .unwrap();
                    }
                    if fault != "body_without_receipt" {
                        let hash = if fault == "result_mismatch" {
                            "0".repeat(64)
                        } else {
                            first_page.content_hash().into()
                        };
                        case.receipt(&mut tx, *unit_ordinal, &hash).await.unwrap();
                    }
                    if fault == "owner_expires_before_commit" {
                        sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
                            .bind(id).execute(&mut *tx).await.unwrap();
                    }
                    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
                        .execute(&mut *tx)
                        .await
                }
            };
            rejected(result, fault);
            sqlx::raw_sql("ROLLBACK TO SAVEPOINT fault; RELEASE SAVEPOINT fault")
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        if let Some(second) = pages.get(1) {
            sqlx::raw_sql("SAVEPOINT fault")
                .execute(&mut *tx)
                .await
                .unwrap();
            let ValidationInputWriteKind::Page { unit_ordinal, .. } = second.kind() else {
                unreachable!()
            };
            rejected(
                case.page(&mut tx, second, 0, *unit_ordinal).await,
                "page_gap",
            );
            sqlx::raw_sql("ROLLBACK TO SAVEPOINT fault; RELEASE SAVEPOINT fault")
                .execute(&mut *tx)
                .await
                .unwrap();
        }
    }
    tx.rollback().await.unwrap();
    assert_eq!(
        before,
        sqlx::query_scalar::<_, serde_json::Value>("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap()
    );

    // Exercise actual COMMIT failure, not just a manually forced deferred check.
    let mut tx = case.setup(pool).await;
    case.anchor(&mut tx, first, 0).await.unwrap();
    if let Some(page) = pages.first() {
        let ValidationInputWriteKind::Page { unit_ordinal, .. } = page.kind() else {
            unreachable!()
        };
        case.prefix(&mut tx, *unit_ordinal).await;
        case.receipt(&mut tx, *unit_ordinal, page.content_hash())
            .await
            .unwrap();
    } else {
        let scan = first;
        case.scan(&mut tx, scan, &"0".repeat(64)).await.unwrap();
    }
    rejected(tx.commit().await, "commit_incomplete");
    assert_eq!(
        before,
        sqlx::query_scalar::<_, serde_json::Value>("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap()
    );
    assert_eq!(
        0,
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM validation_statistics_plan WHERE job_id=$1"
        )
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap()
    );

    if let Some(page) = pages.first() {
        let ValidationInputWriteKind::Page { unit_ordinal, .. } = page.kind() else {
            unreachable!()
        };
        let mut tx = case.setup(pool).await;
        case.prefix(&mut tx, *unit_ordinal).await;
        case.receipt(&mut tx, *unit_ordinal, page.content_hash())
            .await
            .unwrap();
        sqlx::raw_sql(
            "SET CONSTRAINTS ALL IMMEDIATE; SET CONSTRAINTS ALL DEFERRED; SAVEPOINT legacy",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
        // Adding the publication anchor must inspect already present legacy receipts too.
        case.anchor(&mut tx, page, 0).await.unwrap();
        rejected(
            sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
                .execute(&mut *tx)
                .await,
            "legacy_receipt_without_body",
        );
        sqlx::raw_sql("ROLLBACK TO SAVEPOINT legacy")
            .execute(&mut *tx)
            .await
            .unwrap();
        case.anchor(&mut tx, page, 0).await.unwrap();
        case.page(&mut tx, page, 0, *unit_ordinal).await.unwrap();
        sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
            .execute(&mut *tx)
            .await
            .unwrap();
        // Adoption creates a new publication clock; the original receipt/body clock is retained.
        let ordered:bool=sqlx::query_scalar("SELECT p.recorded_at>=r.committed_at AND p.recorded_at>=b.recorded_at FROM validation_evaluation_page_publication p JOIN validation_statistics_receipt r ON r.job_id=p.job_id AND r.ordinal=p.unit_ordinal JOIN validation_evaluation_page b ON b.job_id=p.job_id AND b.source_ordinal=p.source_ordinal AND b.ordinal=p.page_ordinal WHERE p.job_id=$1 AND p.unit_ordinal=$2")
            .bind(id).bind(*unit_ordinal as i32).fetch_one(&mut *tx).await.unwrap();
        assert!(ordered);
        tx.rollback().await.unwrap();
    }

    if pages.is_empty() {
        empty_scan_boundaries(&case, pool).await;
    }
    let mut tx = case.setup(pool).await;
    let mut source = None;
    for write in writes {
        if source != Some(write.source_index()) {
            case.anchor(&mut tx, write, 0).await.unwrap();
            source = Some(write.source_index());
        }
        match write.kind() {
            ValidationInputWriteKind::Page { unit_ordinal, .. } => {
                case.prefix(&mut tx, *unit_ordinal).await;
                // Opposite order also works: receipt first, body relationship second.
                case.receipt(&mut tx, *unit_ordinal, write.content_hash())
                    .await
                    .unwrap();
                case.page(&mut tx, write, write.source_index(), *unit_ordinal)
                    .await
                    .unwrap();
            }
            ValidationInputWriteKind::CompleteScan { .. } => {
                let next: i32=sqlx::query_scalar("SELECT min(ordinal) FROM validation_statistics_unit WHERE job_id=$1 AND (content#>>'{work,source_index}')::int=$2 AND content#>>'{work,kind}'='source_raw_diagnostics'")
                    .bind(id).bind(write.source_index() as i32).fetch_one(&mut *tx).await.unwrap();
                case.prefix(&mut tx, next as usize).await;
                case.scan(&mut tx, write, write.content_hash())
                    .await
                    .unwrap();
            }
        }
        sqlx::raw_sql("SET CONSTRAINTS ALL IMMEDIATE; SET CONSTRAINTS ALL DEFERRED")
            .execute(&mut *tx)
            .await
            .unwrap();
    }
    let published: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM validation_evaluation_page_publication WHERE job_id=$1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(
        published as usize,
        writes
            .iter()
            .filter(|w| matches!(w.kind(), ValidationInputWriteKind::Page { .. }))
            .count()
    );
    let scans: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM validation_evaluation_scan_publication WHERE job_id=$1",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(scans as usize, writes.len() - published as usize);
    let (checkpoint, total): (i32, i32) =
        sqlx::query_as("SELECT checkpoint,total_units FROM m1_job WHERE id=$1")
            .bind(id)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    assert_eq!(
        checkpoint + 1,
        total,
        "scan does not complete parent statistics"
    );
    // A second physical connection must wait for the original parent transaction.
    let competing = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .application_name("dx-evaluation-publication-race"),
        )
        .await
        .unwrap();
    let racing = competing.clone();
    let owner = case.owner;
    let bytes = writes.iter().map(|w| w.usage().source_bytes).max().unwrap() as i64;
    let visits = writes
        .iter()
        .map(|w| w.usage().reference_visits)
        .max()
        .unwrap() as i64;
    let task = tokio::spawn(async move {
        sqlx::query("INSERT INTO validation_evaluation_publication_source(job_id,source_ordinal,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes) VALUES($1,0,1,$2,$3,$4,134217728)")
            .bind(id).bind(owner).bind(bytes).bind(visits).execute(&racing).await
    });
    tokio::time::timeout(std::time::Duration::from_secs(30),async {
        loop {
            let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND application_name='dx-evaluation-publication-race' AND wait_event_type='Lock')").fetch_one(pool).await.unwrap();
            if waiting {break;}
            assert!(!task.is_finished(),"competing publication did not wait for the original parent");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }).await.unwrap();
    if persist {
        tx.commit().await.unwrap();
    } else {
        tx.rollback().await.unwrap();
    }
    let error = task.await.unwrap().unwrap_err();
    assert_eq!(
        error.as_database_error().unwrap().code().as_deref(),
        Some(if persist { "23505" } else { "23514" })
    );
    competing.close().await;
    eprintln!(
        "typed evaluation storage: {published} actual pages/{scans} scans; applicable page/scan bindings, shared budget, owner, immutable facts, actual failed commit rollback and lock competition verified; persisted={persist}"
    );
}

struct Case<'a> {
    id: Uuid,
    owner: Uuid,
    encoding: &'a ValidationStatisticsEncoding,
    writes: &'a [PreparedValidationInputWrite],
}

// Zero rows still require a scan before diagnostics, and a scan can advance durable cost
// without inventing a work unit. Isolate these two rules from the already tested page cases.
async fn empty_scan_boundaries(case: &Case<'_>, pool: &PgPool) {
    let scan = &case.writes[0];
    assert!(matches!(
        scan.kind(),
        ValidationInputWriteKind::CompleteScan { pages: 0, .. }
    ));
    let mut tx = case.setup(pool).await;
    case.anchor(&mut tx, scan, 0).await.unwrap();
    let (next,hash):(i32,String)=sqlx::query_as("SELECT ordinal,content_hash FROM validation_statistics_unit WHERE job_id=$1 AND content#>>'{work,kind}'='source_raw_diagnostics' ORDER BY ordinal LIMIT 1")
        .bind(case.id).fetch_one(&mut *tx).await.unwrap();
    case.prefix(&mut tx, next as usize).await;
    sqlx::raw_sql(
        "SET CONSTRAINTS ALL IMMEDIATE; SET CONSTRAINTS ALL DEFERRED; SAVEPOINT boundary",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    case.receipt(&mut tx, next as usize, &hash).await.unwrap();
    rejected(
        sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
            .execute(&mut *tx)
            .await,
        "diagnostics_without_scan",
    );
    sqlx::raw_sql("ROLLBACK TO SAVEPOINT boundary; RELEASE SAVEPOINT boundary")
        .execute(&mut *tx)
        .await
        .unwrap();
    let (bytes,visits,peak):(i64,i64,i32)=sqlx::query_as("SELECT source_bytes,reference_visits,workspace_peak_bytes FROM validation_statistics_publication_usage($1)")
        .bind(case.id).fetch_one(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO validation_evaluation_scan_publication(job_id,source_ordinal,content_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes) VALUES($1,0,$2,1,$3,$4,$5,$6)")
        .bind(case.id).bind(scan.content_hash()).bind(case.owner).bind(bytes+1).bind(visits+1).bind(peak).execute(&mut *tx).await.unwrap();
    sqlx::raw_sql(
        "SET CONSTRAINTS ALL IMMEDIATE; SET CONSTRAINTS ALL DEFERRED; SAVEPOINT boundary",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    rejected(sqlx::query("INSERT INTO validation_statistics_receipt(job_id,ordinal,unit_hash,result_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes) VALUES($1,$2,$3,$3,1,$4,$5,$6,$7)")
        .bind(case.id).bind(next).bind(&hash).bind(case.owner).bind(bytes).bind(visits).bind(peak).execute(&mut *tx).await,"scan_budget_reset");
    sqlx::raw_sql("ROLLBACK TO SAVEPOINT boundary; RELEASE SAVEPOINT boundary")
        .execute(&mut *tx)
        .await
        .unwrap();
    case.receipt(&mut tx, next as usize, &hash).await.unwrap();
    sqlx::query("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    eprintln!(
        "zero scan boundaries: diagnostics without full scan rejected; scan-only budget increment inherited by next receipt without a fake page/unit"
    );
}

fn rejected<T>(result: Result<T, sqlx::Error>, fault: &str) {
    let error = match result {
        Ok(_) => panic!("accepted {fault}"),
        Err(e) => e,
    };
    let code = error.as_database_error().and_then(|e| e.code()).unwrap();
    if fault == "source_immutable" {
        assert_eq!(
            code, "55000",
            "immutable facts use the original reject_mutation contract"
        );
        return;
    }
    assert!(
        matches!(code.as_ref(), "23514" | "23503" | "P0001" | "P0002"),
        "{fault}: {code}"
    );
}
impl Case<'_> {
    async fn publish_inputs(
        &self,
        pool: &PgPool,
        plan: &dx::application::validation_work_plan::ValidationStatisticsPlan,
    ) {
        use dx::application::validation_work_plan::ValidationStatisticsWork;
        let mut tx = self.setup(pool).await;
        let mut source = None;
        for w in self.writes {
            if source != Some(w.source_index()) {
                self.anchor(&mut tx, w, 0).await.unwrap();
                source = Some(w.source_index());
            }
            match w.kind() {
                ValidationInputWriteKind::Page { unit_ordinal, .. } => {
                    self.prefix(&mut tx, *unit_ordinal).await;
                    self.receipt(&mut tx, *unit_ordinal, w.content_hash())
                        .await
                        .unwrap();
                    self.page(&mut tx, w, w.source_index(), *unit_ordinal)
                        .await
                        .unwrap();
                }
                ValidationInputWriteKind::CompleteScan { .. } => {
                    let until=plan.units().iter().find(|u|matches!(u.work,ValidationStatisticsWork::SourceRawDiagnostics{source_index,..} if source_index==w.source_index())).unwrap().ordinal;
                    self.prefix(&mut tx, until).await;
                    self.scan(&mut tx, w, w.content_hash()).await.unwrap();
                }
            }
        }
        tx.commit().await.unwrap();
    }

    async fn setup<'p>(&self, pool: &'p PgPool) -> Tx<'p> {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("UPDATE m1_job SET state='running',generation=1,attempt_count=1,owner_token=$2,lease_until=clock_timestamp()+interval '1 hour',checkpoint=total_units-1 WHERE id=$1")
            .bind(self.id).bind(self.owner).execute(&mut *tx).await.unwrap();
        let original_owner: Option<Uuid> = sqlx::query_scalar(
            "SELECT owner_token FROM m1_attempt WHERE job_id=$1 AND generation=1",
        )
        .bind(self.id)
        .fetch_optional(&mut *tx)
        .await
        .unwrap();
        if let Some(owner) = original_owner {
            assert_eq!(owner, self.owner, "reuse only this actual fixture owner");
        } else {
            sqlx::query("INSERT INTO m1_attempt(job_id,generation,owner_token) VALUES($1,1,$2)")
                .bind(self.id)
                .bind(self.owner)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        let original_plan: Option<String> = sqlx::query_scalar(
            "SELECT content_hash FROM validation_statistics_plan WHERE job_id=$1",
        )
        .bind(self.id)
        .fetch_optional(&mut *tx)
        .await
        .unwrap();
        if let Some(root) = original_plan {
            assert_eq!(root, self.encoding.content_hash());
        } else {
            sqlx::query("INSERT INTO validation_statistics_plan(job_id,storage_version,content_hash,plan_hash,canonical_bytes,content,source_count,unit_count,coordination_units,source_bytes,reference_visits,workspace_peak_bytes,generation,owner_token) SELECT $1,$2,$3,$4,$5,$6::text::jsonb,jsonb_array_length(($6::text::jsonb)#>'{inventory,sources}'),jsonb_array_length(($6::text::jsonb)#>'{plan,contents,units}'),(($6::text::jsonb)#>>'{plan,coordination_units_upper_bound}')::int,0,$7,134217728,1,$8")
            .bind(self.id).bind(VALIDATION_STATISTICS_STORAGE_VERSION).bind(self.encoding.content_hash()).bind(self.encoding.plan_hash())
            .bind(self.encoding.canonical_bytes() as i32).bind(self.encoding.content()).bind(self.encoding.reference_visits() as i64).bind(self.owner)
            .execute(&mut *tx).await.unwrap();
            sqlx::query(inserts::SOURCES)
                .bind(self.id)
                .execute(&mut *tx)
                .await
                .unwrap();
            sqlx::query(inserts::UNITS)
                .bind(self.id)
                .execute(&mut *tx)
                .await
                .unwrap();
        }
        let mut source = None;
        for w in self.writes {
            if source != Some(w.source_index()) {
                let existing:Option<bool>=sqlx::query_scalar("SELECT to_jsonb(s)-'recorded_at'=$3::text::jsonb FROM validation_evaluation_source s WHERE job_id=$1 AND source_ordinal=$2")
                    .bind(self.id).bind(w.source_index() as i32).bind(w.source_content()).fetch_optional(&mut *tx).await.unwrap();
                if let Some(equal) = existing {
                    assert!(equal);
                } else {
                    sqlx::query("INSERT INTO validation_evaluation_source(job_id,source_ordinal,scenario_id,comparison_job_id,identity,comparison_context,registered_samples,expected_pages) SELECT job_id,source_ordinal,scenario_id,comparison_job_id,identity,comparison_context,registered_samples,expected_pages FROM jsonb_to_record($1::text::jsonb) AS s(job_id uuid,source_ordinal int,scenario_id text,comparison_job_id uuid,identity jsonb,comparison_context jsonb,registered_samples int,expected_pages int)")
                        .bind(w.source_content()).execute(&mut *tx).await.unwrap();
                }
                source = Some(w.source_index());
            }
            match w.kind() {
                ValidationInputWriteKind::Page {
                    page_ordinal,
                    first_sample,
                    samples,
                    ..
                } => {
                    let found:Option<bool>=sqlx::query_scalar("SELECT content=$4::text::jsonb FROM validation_evaluation_page WHERE job_id=$1 AND source_ordinal=$2 AND ordinal=$3")
                        .bind(self.id).bind(w.source_index() as i32).bind(*page_ordinal as i32).bind(w.content()).fetch_optional(&mut *tx).await.unwrap();
                    if let Some(equal) = found {
                        assert!(equal);
                    } else {
                        sqlx::query("INSERT INTO validation_evaluation_page(job_id,source_ordinal,ordinal,comparison_job_id,first_sample,sample_count,content_hash,canonical_bytes,content) SELECT job_id,source_ordinal,$3,comparison_job_id,$4,$5,$6,$7,$8::text::jsonb FROM validation_evaluation_source WHERE job_id=$1 AND source_ordinal=$2")
                            .bind(self.id).bind(w.source_index() as i32).bind(*page_ordinal as i32).bind(*first_sample as i32).bind(*samples as i32).bind(w.content_hash()).bind(w.content().len() as i32).bind(w.content()).execute(&mut *tx).await.unwrap();
                    }
                }
                ValidationInputWriteKind::CompleteScan { .. } => {
                    let found:Option<bool>=sqlx::query_scalar("SELECT content=$3::text::jsonb FROM validation_evaluation_scan WHERE job_id=$1 AND source_ordinal=$2")
                        .bind(self.id).bind(w.source_index() as i32).bind(w.content()).fetch_optional(&mut *tx).await.unwrap();
                    if let Some(equal) = found {
                        assert!(equal);
                    } else {
                        sqlx::query("INSERT INTO validation_evaluation_scan(job_id,source_ordinal,content_hash,canonical_bytes,content) VALUES($1,$2,$3,$4,$5::text::jsonb)")
                            .bind(self.id).bind(w.source_index() as i32).bind(w.content_hash()).bind(w.content().len() as i32).bind(w.content()).execute(&mut *tx).await.unwrap();
                    }
                }
            }
        }
        tx
    }
    async fn anchor(
        &self,
        tx: &mut Tx<'_>,
        w: &PreparedValidationInputWrite,
        extra: i64,
    ) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
        // All encoded pages have already been prepared, so their complete cumulative cost is held.
        let bytes = self
            .writes
            .iter()
            .map(|w| w.usage().source_bytes)
            .max()
            .unwrap();
        let visits = self
            .writes
            .iter()
            .map(|w| w.usage().reference_visits)
            .max()
            .unwrap();
        sqlx::query("INSERT INTO validation_evaluation_publication_source(job_id,source_ordinal,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes) SELECT $1,$2,1,$3,greatest(source_bytes,$4)+$6,greatest(reference_visits,$5),workspace_peak_bytes FROM validation_statistics_publication_usage($1)")
            .bind(self.id).bind(w.source_index() as i32).bind(self.owner).bind(bytes as i64).bind(visits as i64).bind(extra).execute(&mut **tx).await
    }
    async fn page(
        &self,
        tx: &mut Tx<'_>,
        w: &PreparedValidationInputWrite,
        source: usize,
        unit: usize,
    ) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
        let ValidationInputWriteKind::Page {
            page_ordinal,
            unit_hash,
            ..
        } = w.kind()
        else {
            panic!("page")
        };
        sqlx::query("INSERT INTO validation_evaluation_page_publication(job_id,source_ordinal,page_ordinal,unit_ordinal,unit_hash,content_hash,generation,owner_token) VALUES($1,$2,$3,$4,$5,$6,1,$7)")
            .bind(self.id).bind(source as i32).bind(*page_ordinal as i32).bind(unit as i32).bind(unit_hash).bind(w.content_hash()).bind(self.owner).execute(&mut **tx).await
    }
    async fn scan(
        &self,
        tx: &mut Tx<'_>,
        w: &PreparedValidationInputWrite,
        hash: &str,
    ) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
        sqlx::query("INSERT INTO validation_evaluation_scan_publication(job_id,source_ordinal,content_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes) SELECT $1,$2,$3,1,$4,greatest(source_bytes,$5),greatest(reference_visits,$6),workspace_peak_bytes FROM validation_statistics_publication_usage($1)")
            .bind(self.id).bind(w.source_index() as i32).bind(hash).bind(self.owner).bind(w.usage().source_bytes as i64).bind(w.usage().reference_visits as i64).execute(&mut **tx).await
    }
    async fn receipt(
        &self,
        tx: &mut Tx<'_>,
        ordinal: usize,
        hash: &str,
    ) -> Result<sqlx::postgres::PgQueryResult, sqlx::Error> {
        sqlx::query("INSERT INTO validation_statistics_receipt(job_id,ordinal,unit_hash,result_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes) SELECT u.job_id,u.ordinal,u.content_hash,$3,1,$4,b.source_bytes,b.reference_visits,b.workspace_peak_bytes FROM validation_statistics_unit u CROSS JOIN validation_statistics_publication_usage($1) b WHERE u.job_id=$1 AND u.ordinal=$2")
            .bind(self.id).bind(ordinal as i32).bind(hash).bind(self.owner).execute(&mut **tx).await
    }
    async fn prefix(&self, tx: &mut Tx<'_>, until: usize) {
        let next: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM validation_statistics_receipt WHERE job_id=$1",
        )
        .bind(self.id)
        .fetch_one(&mut **tx)
        .await
        .unwrap();
        for ordinal in next as usize..until {
            let (hash,kind):(String,String)=sqlx::query_as("SELECT content_hash,content#>>'{work,kind}' FROM validation_statistics_unit WHERE job_id=$1 AND ordinal=$2").bind(self.id).bind(ordinal as i32).fetch_one(&mut **tx).await.unwrap();
            assert_ne!(
                kind, "evaluation_page",
                "fixture cannot skip an original evaluation page"
            );
            // Structural prerequisites only; this test does not certify those other typed products.
            self.receipt(tx, ordinal, &hash).await.unwrap();
        }
    }
}
