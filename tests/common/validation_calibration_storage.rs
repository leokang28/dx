//! Schema48 assertions consume one real preparation; no upstream regeneration per fault.
use super::{Case, Tx, writes};
use dx::application::validation_calibration_preparation::PreparedValidationCalibration;
use serde_json::{Value, json};
use sqlx::PgPool;

async fn anchor(
    tx: &mut Tx<'_>,
    case: &Case<'_>,
    p: &PreparedValidationCalibration,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO validation_calibration_source(job_id,source_ordinal,generation,owner_token) VALUES($1,$2,1,$3)")
        .bind(case.id).bind(p.source_index() as i32).bind(case.owner).execute(&mut **tx).await?;
    Ok(())
}
async fn body(
    tx: &mut Tx<'_>,
    case: &Case<'_>,
    p: &PreparedValidationCalibration,
    b: &Value,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO validation_calibration(job_id,source_ordinal,component,unit_ordinal,unit_hash,content_hash,canonical_bytes,content,registered_samples,expected_pages,fit_status,support_status,generation,owner_token) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,1,$13)")
        .bind(case.id).bind(p.source_index() as i32).bind(b["calibration"]["component"].as_str().unwrap())
        .bind(p.unit_ordinal() as i32).bind(p.unit_hash()).bind(p.content_hash()).bind(serde_json::to_vec(b).unwrap().len() as i32)
        .bind(b).bind(p.calibration().scan().original_counts().registered as i32).bind(p.pages().len() as i32)
        .bind(b["calibration"]["fitting"]["numeric"]["status"].as_str().unwrap())
        .bind(b["captured"]["rule"]["assessment"]["status"].as_str().unwrap()).bind(case.owner)
        .execute(&mut **tx).await?;
    Ok(())
}
async fn pages(
    tx: &mut Tx<'_>,
    case: &Case<'_>,
    p: &PreparedValidationCalibration,
    b: &Value,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO validation_calibration_page(job_id,source_ordinal,component,page_ordinal,unit_ordinal,unit_hash,content_hash,generation,recorded_at) SELECT $1,$2,$3,page_ordinal,unit_ordinal,unit_hash,content_hash,generation,recorded_at FROM jsonb_to_recordset($4) AS p(page_ordinal integer,unit_ordinal integer,unit_hash text,content_hash text,generation bigint,recorded_at timestamptz)")
        .bind(case.id).bind(p.source_index() as i32).bind(b["calibration"]["component"].as_str().unwrap())
        .bind(&b["input"]["pages"]).execute(&mut **tx).await?;
    Ok(())
}
async fn receipt(
    tx: &mut Tx<'_>,
    case: &Case<'_>,
    p: &PreparedValidationCalibration,
    hash: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO validation_statistics_receipt(job_id,ordinal,unit_hash,result_hash,generation,owner_token,source_bytes,reference_visits,workspace_peak_bytes) SELECT $1,$2,$3,$4,1,$5,greatest(source_bytes,$6),greatest(reference_visits,$7),greatest(workspace_peak_bytes,$8) FROM validation_statistics_publication_usage($1)")
        .bind(case.id).bind(p.unit_ordinal() as i32).bind(p.unit_hash()).bind(hash).bind(case.owner)
        .bind(p.usage().source_bytes as i64).bind(p.usage().reference_visits as i64).bind(p.usage().workspace_peak_bytes as i32)
        .execute(&mut **tx).await?;
    Ok(())
}
async fn setup<'a>(pool: &'a PgPool, case: &Case<'_>, p: &PreparedValidationCalibration) -> Tx<'a> {
    let mut tx = pool.begin().await.unwrap();
    case.prefix(&mut tx, p.unit_ordinal()).await;
    anchor(&mut tx, case, p).await.unwrap();
    tx
}
fn rejected<T>(r: Result<T, sqlx::Error>, fault: &str) {
    let e = match r {
        Ok(_) => panic!("accepted calibration {fault}"),
        Err(e) => e,
    };
    let code = e.as_database_error().and_then(|e| e.code()).unwrap();
    if fault == "body_without_receipt" {
        assert!(
            matches!(code.as_ref(), "23503" | "23514"),
            "{fault}: {code}"
        );
        return;
    }
    let expected = if fault == "immutable" {
        "55000"
    } else if fault == "duplicate" {
        "23505"
    } else {
        "23514"
    };
    assert_eq!(code, expected, "{fault}");
}
pub(super) async fn verify(pool: &PgPool, case: &Case<'_>, p: &PreparedValidationCalibration) {
    assert_eq!(p.source_index(), 0);
    assert_eq!(
        p.component(),
        dx::domain::validation_scope::ValidationComponent::B0Historical
    );
    let before = writes::snapshot(pool, case.id).await;
    Box::pin(legacy_activation(pool, case, p)).await;
    let original = serde_json::to_value(p).unwrap();
    let wrong_hash = "0".repeat(64);
    let mut tx = setup(pool, case, p).await;
    for fault in [
        "protocol",
        "source_clock",
        "scan",
        "models",
        "policy",
        "denominator",
        "captured_root",
        "support",
        "unknown_field",
    ] {
        let mut b = original.clone();
        match fault {
            "protocol" => b["protocol_id"] = json!(uuid::Uuid::new_v4()),
            "source_clock" => b["input"]["source_recorded_at"] = json!("2000-01-01T00:00:00Z"),
            "scan" => b["input"]["scan_hash"] = json!("0".repeat(64)),
            "models" => b["calibration"]["original_models_hash"] = json!("0".repeat(64)),
            "policy" => {
                b["calibration"]["fitting"]["numeric"]["original_policy"]["rules_hash"] =
                    json!("0".repeat(64))
            }
            "denominator" => {
                b["calibration"]["purposes"]["test_evaluation"]["registered"] = json!(65536)
            }
            "captured_root" => b["captured"]["calibration_hash"] = json!("0".repeat(64)),
            "support" => b["captured"]["rule"]["assessment"]["combined_groups"] = json!(65536),
            _ => b["extra"] = json!(true),
        }
        sqlx::raw_sql("SAVEPOINT calibration_fault")
            .execute(&mut *tx)
            .await
            .unwrap();
        rejected(body(&mut tx, case, p, &b).await, fault);
        sqlx::raw_sql(
            "ROLLBACK TO SAVEPOINT calibration_fault; RELEASE SAVEPOINT calibration_fault",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    for fault in [
        "body_without_receipt",
        "receipt_without_body",
        "wrong_receipt",
        "owner_expired",
        "missing_page",
        "page_clock",
        "page_body",
    ] {
        if p.pages().is_empty() && ["missing_page", "page_clock", "page_body"].contains(&fault) {
            continue;
        }
        sqlx::raw_sql("SAVEPOINT calibration_fault")
            .execute(&mut *tx)
            .await
            .unwrap();
        let mut b = original.clone();
        if fault == "page_body" {
            b["input"]["pages"][0]["content_hash"] = json!("0".repeat(64));
        }
        if fault != "receipt_without_body" {
            body(&mut tx, case, p, &b).await.unwrap();
            if fault == "page_clock" {
                b["input"]["pages"][0]["recorded_at"] = json!("2000-01-01T00:00:00Z");
                rejected(pages(&mut tx, case, p, &b).await, fault);
                sqlx::raw_sql(
                    "ROLLBACK TO SAVEPOINT calibration_fault; RELEASE SAVEPOINT calibration_fault",
                )
                .execute(&mut *tx)
                .await
                .unwrap();
                continue;
            }
            if fault != "missing_page" {
                pages(&mut tx, case, p, &original).await.unwrap();
            }
        }
        if fault != "body_without_receipt" {
            receipt(
                &mut tx,
                case,
                p,
                if fault == "wrong_receipt" {
                    &wrong_hash
                } else {
                    p.content_hash()
                },
            )
            .await
            .unwrap();
        }
        if fault == "owner_expired" {
            sqlx::query(
                "UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1",
            )
            .bind(case.id)
            .execute(&mut *tx)
            .await
            .unwrap();
        }
        rejected(
            sqlx::raw_sql("SET CONSTRAINTS ALL IMMEDIATE")
                .execute(&mut *tx)
                .await,
            fault,
        );
        sqlx::raw_sql(
            "ROLLBACK TO SAVEPOINT calibration_fault; RELEASE SAVEPOINT calibration_fault",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.rollback().await.unwrap();
    assert_eq!(writes::snapshot(pool, case.id).await, before);
    let mut tx = setup(pool, case, p).await;
    receipt(&mut tx, case, p, p.content_hash()).await.unwrap();
    rejected(tx.commit().await, "commit_without_body");
    assert_eq!(writes::snapshot(pool, case.id).await, before);
    let mut tx = setup(pool, case, p).await;
    body(&mut tx, case, p, &original).await.unwrap();
    pages(&mut tx, case, p, &original).await.unwrap();
    receipt(&mut tx, case, p, p.content_hash()).await.unwrap();
    sqlx::raw_sql("SET CONSTRAINTS ALL IMMEDIATE")
        .execute(&mut *tx)
        .await
        .unwrap();
    for table in [
        "validation_calibration_source",
        "validation_calibration",
        "validation_calibration_page",
    ] {
        if table == "validation_calibration_page" && p.pages().is_empty() {
            continue;
        }
        for operation in [
            format!("UPDATE {table} SET recorded_at=clock_timestamp() WHERE job_id=$1"),
            format!("DELETE FROM {table} WHERE job_id=$1"),
        ] {
            sqlx::raw_sql("SAVEPOINT calibration_fault")
                .execute(&mut *tx)
                .await
                .unwrap();
            rejected(
                sqlx::query(sqlx::AssertSqlSafe(operation))
                    .bind(case.id)
                    .execute(&mut *tx)
                    .await,
                "immutable",
            );
            sqlx::raw_sql(
                "ROLLBACK TO SAVEPOINT calibration_fault; RELEASE SAVEPOINT calibration_fault",
            )
            .execute(&mut *tx)
            .await
            .unwrap();
        }
    }
    let competitor = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .application_name("dx-calibration-storage-race"),
        )
        .await
        .unwrap();
    let racing = competitor.clone();
    let id = case.id;
    let owner = case.owner;
    let task = tokio::spawn(async move {
        sqlx::query("INSERT INTO validation_calibration_source(job_id,source_ordinal,generation,owner_token) VALUES($1,0,1,$2)").bind(id).bind(owner).execute(&racing).await
    });
    tokio::time::timeout(std::time::Duration::from_secs(30),async {
        loop {
            let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND application_name='dx-calibration-storage-race' AND wait_event_type='Lock')").fetch_one(pool).await.unwrap();
            if waiting {break;}
            assert!(!task.is_finished(),"calibration contender bypassed parent lock");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }).await.unwrap();
    tx.commit().await.unwrap();
    rejected(task.await.unwrap(), "duplicate");
    competitor.close().await;
    let stored: Value = sqlx::query_scalar(
        "SELECT content FROM validation_calibration WHERE job_id=$1 AND unit_ordinal=$2",
    )
    .bind(case.id)
    .bind(p.unit_ordinal() as i32)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(stored, original);
    let references: i64 =
        sqlx::query_scalar("SELECT count(*) FROM validation_calibration_page WHERE job_id=$1")
            .bind(case.id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(references as usize, p.pages().len());
    writes::restore(pool, case.id, &before).await;
    eprintln!(
        "calibration storage: actual complete body/{} original pages, source/model/policy/count/support rejection, atomic receipt, commit rollback, immutable facts and actual parent competition verified; original rows restored",
        p.pages().len()
    );
}

async fn legacy_activation(pool: &PgPool, case: &Case<'_>, p: &PreparedValidationCalibration) {
    let before = writes::snapshot(pool, case.id).await;
    let mut tx = pool.begin().await.unwrap();
    case.prefix(&mut tx, p.unit_ordinal()).await;
    // No typed source marker: preserve the old structural receipt contract.
    receipt(&mut tx, case, p, p.content_hash()).await.unwrap();
    tx.commit().await.unwrap();
    let legacy = writes::snapshot(pool, case.id).await;
    for attach_body in [false, true] {
        let mut tx = pool.begin().await.unwrap();
        anchor(&mut tx, case, p).await.unwrap();
        if attach_body {
            let original = serde_json::to_value(p).unwrap();
            body(&mut tx, case, p, &original).await.unwrap();
            pages(&mut tx, case, p, &original).await.unwrap();
        }
        rejected(
            tx.commit().await,
            "late_marker_or_body_cannot_reclassify_old_receipt",
        );
        assert_eq!(writes::snapshot(pool, case.id).await, legacy);
    }
    writes::restore(pool, case.id, &before).await;
    eprintln!(
        "calibration legacy storage: committed old structural receipt remains unchanged; later marker alone or matching full body cannot backfill typed publication"
    );
}
