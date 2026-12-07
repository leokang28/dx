//! Reuse the existing committed original Calibration; no upstream is rebuilt for this reader.
use super::*;
use dx::application::validation_calibration_preparation::restore_validation_calibration;
use dx::application::{
    validation_input_reads::ValidationInputUsage,
    validation_input_restoration::ValidationSavedInputReader,
    validation_published_inputs::{
        ValidationPublishedInputQuery, ValidationPublishedInputReader,
        ValidationPublishedInputRepository,
    },
    validation_statistics_registration::ValidationStatisticsQuery,
};

/// Large rollback data need no live JSON tree while the application restores a page.
/// Keep every byte; decode only after the application call has returned.
enum Snapshot {
    Rows(Vec<Value>),
    Encoded(Box<[u8]>),
}
impl Snapshot {
    fn new(rows: Vec<Value>, encode: bool) -> Self {
        if encode {
            Self::Encoded(serde_json::to_vec(&rows).unwrap().into_boxed_slice())
        } else {
            Self::Rows(rows)
        }
    }
    fn retained_bytes(&self) -> usize {
        match self {
            Self::Rows(rows) => 4 * serde_json::to_vec(rows).unwrap().len(),
            Self::Encoded(bytes) => bytes.len() + 128,
        }
    }
    fn zero_rows(&self) -> &[Value] {
        match self {
            Self::Rows(rows) => rows,
            Self::Encoded(_) => panic!("zero-range matrix keeps its original row snapshot"),
        }
    }
    async fn restore(&self, pool: &PgPool, id: Uuid) {
        match self {
            Self::Rows(rows) => writes::restore(pool, id, rows).await,
            Self::Encoded(bytes) => {
                let rows: Vec<Value> = serde_json::from_slice(bytes).unwrap();
                writes::restore(pool, id, &rows).await;
            }
        }
    }
    async fn assert_unchanged(&self, pool: &PgPool, id: Uuid) {
        let current = writes::snapshot(pool, id).await;
        match self {
            Self::Rows(rows) => assert_eq!(&current, rows),
            Self::Encoded(bytes) => {
                assert_eq!(
                    serde_json::to_vec(&current).unwrap().as_slice(),
                    bytes.as_ref()
                );
            }
        }
    }
}

pub(super) async fn verify(
    pool: &PgPool,
    case: &Case<'_>,
    plan: &ValidationStatisticsPlan,
    original: &PreparedValidationCalibration,
    commit: &ValidationCalibrationCommit,
    reserved: usize,
) {
    let started = std::time::Instant::now();
    let before = Snapshot::new(
        writes::snapshot(pool, case.id).await,
        !original.pages().is_empty(),
    );
    let backup_reserved = before.retained_bytes();
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .application_name("dx-calibration-read")
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let store = PgStore::for_fixtures(one.clone());
    let request = || ValidationCalibrationPreparation {
        protocol_id: case.id,
        source_index: original.source_index(),
        component: original.component(),
        plan,
        encoding: case.encoding,
        previous_usage: commit.usage(),
        reserved_bytes: reserved
            + original.retained_bytes()
            + case
                .writes
                .iter()
                .map(|w| w.retained_bytes())
                .sum::<usize>()
            + backup_reserved,
        timeout_seconds: 300,
    };
    let restored = Box::pin(restore_validation_calibration(
        &store,
        request(),
        &|| Ok(()),
    ))
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(restored.prepared()).unwrap(),
        serde_json::to_value(original).unwrap()
    );
    assert_eq!(restored.publication().protocol_id(), commit.protocol_id());
    assert_eq!(restored.publication().source_index(), commit.source_index());
    assert_eq!(restored.publication().unit_ordinal(), commit.unit_ordinal());
    assert_eq!(restored.publication().content_hash(), commit.content_hash());
    assert_eq!(restored.publication().generation(), commit.generation());
    assert_eq!(restored.publication().saved_at(), commit.saved_at());
    assert_eq!(restored.publication().committed_at(), commit.committed_at());
    assert!(restored.prepared().usage().source_bytes > commit.usage().source_bytes);
    assert!(restored.prepared().usage().reference_visits > commit.usage().reference_visits);
    drop(restored);
    // Physical boundaries belong to this new reader, not to the pure document rules.
    // Exercise them once on the small committed fixture; larger cases retain their
    // complete original range without repeating this fault matrix or its upstream.
    if original.pages().is_empty() {
        let q = request();
        Box::pin(snapshot_and_missing(
            pool,
            &store,
            &q,
            original,
            before.zero_rows(),
        ))
        .await;
        Box::pin(shared_budget(&store, &q, original.unit_ordinal())).await;
        Box::pin(interruption(
            pool,
            &one,
            &store,
            &q,
            original.unit_ordinal(),
        ))
        .await;
    }
    if !original.calibration().combined_groups().is_empty() {
        Box::pin(original_groups(pool, &store, request(), original, &before)).await;
    }
    if original.pages().len() > 1 {
        Box::pin(physical_links(pool, &store, &request(), original, &before)).await;
    }
    before.assert_unchanged(pool, case.id).await;
    one.close().await;
    eprintln!(
        "actual frozen calibration restoration: {} original rows/{} pages, {} eligible/{} combined groups, exact full body/first clocks preserved; readonly single connection, no refit; elapsed={:.3}s",
        original.calibration().scan().original_counts().registered,
        original.pages().len(),
        original.calibration().fit().eligible_samples(),
        original.calibration().combined_groups().len(),
        started.elapsed().as_secs_f64()
    );
}

async fn original_groups(
    pool: &PgPool,
    store: &PgStore,
    q: ValidationCalibrationPreparation<'_>,
    original: &PreparedValidationCalibration,
    before: &Snapshot,
) {
    use dx::application::validation_calibration_document::ValidationCalibrationDocument;
    let mut body = serde_json::to_value(original).unwrap();
    let bytes = serde_json::to_vec(&body).unwrap().len();
    let groups = body["calibration"]["fitting"]["combined_groups"]
        .as_object_mut()
        .unwrap();
    let original_id = groups.keys().next().unwrap().clone();
    assert_eq!(original_id.len(), 64);
    let replacement = ['0', 'f']
        .into_iter()
        .map(|c| c.to_string().repeat(64))
        .find(|id| !groups.contains_key(id))
        .unwrap();
    let counts = groups.remove(&original_id).unwrap();
    groups.insert(replacement.clone(), counts);
    let text = serde_json::to_string(&body).unwrap();
    assert_eq!(text.len(), bytes, "same-length group identity change");
    assert_eq!(body["content_hash"], original.content_hash());
    let document = ValidationCalibrationDocument::decode(
        text,
        original.content_hash(),
        bytes,
        q.reserved_bytes + q.plan.retained_bytes() + q.encoding.retained_bytes() + 6 * bytes,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        document.numeric().content_hash(),
        original.calibration().fit().content_hash()
    );
    assert!(
        document.content()["calibration"]["fitting"]["combined_groups"]
            .get(&replacement)
            .is_some()
    );
    drop(document);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query(
            "UPDATE validation_calibration SET content=$3 WHERE job_id=$1 AND unit_ordinal=$2"
        )
        .bind(q.protocol_id)
        .bind(original.unit_ordinal() as i32)
        .bind(body)
        .execute(&mut *tx)
        .await
        .unwrap()
        .rows_affected(),
        1
    );
    tx.commit().await.unwrap();
    let id = q.protocol_id;
    let error = Box::pin(restore_validation_calibration(store, q, &|| Ok(())))
        .await
        .unwrap_err();
    assert!(
        matches!(error, AppError::Domain(ref e) if e.field == "validation_calibration_original_groups"),
        "{error:?}"
    );
    before.restore(pool, id).await;
    eprintln!(
        "calibration original groups: same-root/same-length renamed group passes document consistency but actual complete-observation restoration rejects original_groups; exact original row restored"
    );
}

async fn physical_links(
    pool: &PgPool,
    store: &PgStore,
    q: &ValidationCalibrationPreparation<'_>,
    original: &PreparedValidationCalibration,
    before: &Snapshot,
) {
    for sql in [
        "UPDATE validation_calibration_page SET content_hash=repeat('0',64) WHERE job_id=$1 AND component=(SELECT component FROM validation_calibration WHERE job_id=$1 AND unit_ordinal=$2) AND page_ordinal=(SELECT max(page_ordinal) FROM validation_calibration_page WHERE job_id=$1)",
        "DELETE FROM validation_calibration_source WHERE job_id=$1 AND source_ordinal=(SELECT source_ordinal FROM validation_calibration WHERE job_id=$1 AND unit_ordinal=$2)",
    ] {
        damage(pool, q.protocol_id, original.unit_ordinal(), sql).await;
        let reader = store
            .published_validation_inputs(query(q), &|| Ok(()))
            .await
            .unwrap();
        let error = reader
            .calibration(original.unit_ordinal(), 0)
            .await
            .unwrap_err();
        assert!(
            matches!(error, AppError::Domain(ref e) if e.field == "validation_calibration_physical_binding"),
            "{error:?}"
        );
        reader.close().await.unwrap();
        before.restore(pool, q.protocol_id).await;
    }
    eprintln!(
        "calibration physical links: complete {}-page source retained; corrupt final Calibration page and missing source anchor rejected at physical_binding; original rows restored",
        original.pages().len()
    );
}

fn query<'a>(q: &'a ValidationCalibrationPreparation<'a>) -> ValidationPublishedInputQuery<'a> {
    ValidationPublishedInputQuery {
        statistics: ValidationStatisticsQuery {
            protocol_id: q.protocol_id,
            expected: q.encoding,
            reserved_bytes: q.reserved_bytes + q.plan.retained_bytes(),
            previous_source_bytes: q.previous_usage.source_bytes,
            previous_visits: q.previous_usage.reference_visits,
            timeout_seconds: q.timeout_seconds,
        },
        source_index: q.source_index,
    }
}

async fn damage(pool: &PgPool, id: Uuid, unit: usize, sql: &'static str) {
    let mut tx = pool.begin().await.unwrap();
    // The disposable fixture deliberately violates one persisted invariant. This
    // transaction neither disables global triggers nor changes any other parent.
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(id)
            .bind(unit as i32)
            .execute(&mut *tx)
            .await
            .unwrap()
            .rows_affected(),
        1
    );
    tx.commit().await.unwrap();
}

async fn snapshot_and_missing(
    pool: &PgPool,
    store: &PgStore,
    q: &ValidationCalibrationPreparation<'_>,
    original: &PreparedValidationCalibration,
    before: &[Value],
) {
    let unit = original.unit_ordinal();
    let reader = store
        .published_validation_inputs(query(q), &|| Ok(()))
        .await
        .unwrap();
    damage(pool,q.protocol_id,unit,
        "UPDATE validation_calibration SET content=jsonb_set(content,ARRAY['version'],to_jsonb(repeat('x',length(content->>'version')))) WHERE job_id=$1 AND unit_ordinal=$2").await;
    let stored = reader.calibration(unit, 0).await.unwrap();
    assert_eq!(
        stored.document().content(),
        &serde_json::to_value(original).unwrap()
    );
    drop(stored);
    reader.close().await.unwrap();
    let later = store
        .published_validation_inputs(query(q), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        later.calibration(unit, 0).await.unwrap_err().code(),
        "context_conflict"
    );
    later.close().await.unwrap();
    writes::restore(pool, q.protocol_id, before).await;

    // A matching structural receipt is insufficient without the actual typed body.
    damage(
        pool,
        q.protocol_id,
        unit,
        "DELETE FROM validation_calibration WHERE job_id=$1 AND unit_ordinal=$2",
    )
    .await;
    let later = store
        .published_validation_inputs(query(q), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        later.statistics().receipts()[unit].result_hash(),
        original.content_hash()
    );
    let error = later.calibration(unit, 0).await.unwrap_err();
    assert!(
        matches!(error, AppError::Domain(ref e) if e.field == "validation_calibration_missing_body"),
        "{error:?}"
    );
    later.close().await.unwrap();
    writes::restore(pool, q.protocol_id, before).await;
    eprintln!(
        "calibration reader: actual later body commit isolated by original RR; fresh corruption and body-less matching receipt rejected"
    );
}

async fn shared_budget(store: &PgStore, q: &ValidationCalibrationPreparation<'_>, unit: usize) {
    let rules = ValidationRules::baseline();
    for source_bytes in [true, false] {
        let reader = store
            .published_validation_inputs(query(q), &|| Ok(()))
            .await
            .unwrap();
        let initial = reader.usage().unwrap();
        assert_eq!(
            reader
                .calibration(unit, usize::MAX)
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(reader.usage().unwrap(), initial);
        drop(reader.calibration(unit, 0).await.unwrap());
        let measured = reader.usage().unwrap();
        let bytes = measured.source_bytes - initial.source_bytes;
        let visits = measured.reference_visits - initial.reference_visits;
        assert!(bytes > 0 && visits > 0);
        reader
            .account_preparation(ValidationInputUsage {
                source_bytes: if source_bytes {
                    rules.maximum_source_bytes - measured.source_bytes - bytes
                } else {
                    0
                },
                reference_visits: if source_bytes {
                    0
                } else {
                    rules.maximum_visits - measured.reference_visits - visits
                },
            })
            .unwrap();
        drop(reader.calibration(unit, 0).await.unwrap());
        let exact = reader.usage().unwrap();
        assert_eq!(
            if source_bytes {
                exact.source_bytes
            } else {
                exact.reference_visits
            },
            if source_bytes {
                rules.maximum_source_bytes
            } else {
                rules.maximum_visits
            }
        );
        let error = reader.calibration(unit, 0).await.unwrap_err();
        let field = if source_bytes {
            "validation_original_source_bytes"
        } else {
            "validation_original_visits"
        };
        assert!(
            matches!(error, AppError::Domain(ref e) if e.code == "capacity_exceeded" && e.field == field),
            "{error:?}"
        );
        assert_eq!(reader.usage().unwrap(), exact);
        reader.close().await.unwrap();
    }
    eprintln!(
        "calibration reader: inherited byte/visit budgets accept exact bound and reject next read; failed live reservation releases without resetting counters"
    );
}

async fn interruption(
    pool: &PgPool,
    one: &PgPool,
    store: &PgStore,
    q: &ValidationCalibrationPreparation<'_>,
    unit: usize,
) {
    for timeout in [false, true] {
        let stopped = AtomicBool::new(false);
        let check = || {
            if stopped.load(Ordering::SeqCst) {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        };
        let mut query = query(q);
        if timeout {
            query.statistics.timeout_seconds = 10;
        }
        let started = std::time::Instant::now();
        let reader = store
            .published_validation_inputs(query, &check)
            .await
            .unwrap();
        if timeout {
            // Keep the native 3s lock timeout. Spend the original 10s deadline
            // before starting this read so its remaining 2s expires first. A
            // nested read that resets its deadline would instead hit SQL 55P03.
            tokio::time::sleep_until(tokio::time::Instant::from_std(
                started + Duration::from_secs(8),
            ))
            .await;
            reader.check().unwrap();
        }
        let mut blocker = pool.begin().await.unwrap();
        tokio::time::timeout(
            Duration::from_secs(5),
            sqlx::query("LOCK TABLE validation_calibration IN ACCESS EXCLUSIVE MODE")
                .execute(&mut *blocker),
        )
        .await
        .unwrap()
        .unwrap();
        {
            let pending = reader.calibration(unit, 0);
            tokio::pin!(pending);
            let wait = async {
                tokio::time::timeout(Duration::from_secs(15), async {loop {
                let blocked: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity a JOIN pg_locks l ON l.pid=a.pid WHERE a.datname=current_database() AND a.application_name='dx-calibration-read' AND a.wait_event_type='Lock' AND NOT l.granted AND l.relation='validation_calibration'::regclass)")
                    .fetch_one(pool).await.unwrap();
                if blocked {break;}
                tokio::time::sleep(Duration::from_millis(10)).await;
            }}).await.unwrap();
            };
            tokio::select! {r=&mut pending=>panic!("calibration returned before real table lock: {r:?}"),_=wait=>{}}
            if !timeout {
                stopped.store(true, Ordering::SeqCst);
            }
            let error = (&mut pending).await.unwrap_err();
            assert_eq!(error.code(), "work_timeout", "timeout={timeout}: {error:?}");
        }
        if timeout {
            assert!(started.elapsed() >= Duration::from_secs(9));
        }
        blocker.rollback().await.unwrap();
        // Drop the cancelled read/transaction before asking for the sole connection.
        drop(reader);
        tokio::time::timeout(Duration::from_secs(5), sqlx::query("SELECT 1").execute(one))
            .await
            .unwrap()
            .unwrap();
    }
    eprintln!(
        "calibration reader: observed target-table SQL lock cancellation and actual inherited deadline; single connection reusable"
    );
}
