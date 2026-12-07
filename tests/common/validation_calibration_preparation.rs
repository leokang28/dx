//! Necessary physical checks reuse the already prepared complete source and original fixture parent.
use super::{Case, ValidationInputWriteKind, writes};
use dx::{
    application::{
        error::AppError,
        validation_calibration_document::ValidationCalibrationDocument,
        validation_calibration_preparation::{
            ValidationCalibrationPreparation, prepare_validation_calibration,
        },
        validation_cohorts::ValidationEvaluationPurpose,
        validation_statistics_registration::ValidationStatisticsUsage,
        validation_work_plan::{ValidationStatisticsPlan, ValidationStatisticsWork},
    },
    domain::{validation_rules::ValidationRules, validation_scope::ValidationComponent},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use std::sync::atomic::{AtomicUsize, Ordering};
pub(super) fn request<'a>(
    case: &'a Case<'_>,
    plan: &'a ValidationStatisticsPlan,
    source: usize,
    component: ValidationComponent,
) -> ValidationCalibrationPreparation<'a> {
    ValidationCalibrationPreparation {
        protocol_id: case.id,
        source_index: source,
        component,
        plan,
        encoding: case.encoding,
        previous_usage: ValidationStatisticsUsage {
            source_bytes: case
                .writes
                .iter()
                .map(|w| w.usage().source_bytes)
                .max()
                .unwrap(),
            reference_visits: case
                .writes
                .iter()
                .map(|w| w.usage().reference_visits)
                .max()
                .unwrap()
                .max(case.encoding.reference_visits())
                .max(plan.reference_visits()),
            workspace_peak_bytes: case
                .writes
                .iter()
                .map(|w| w.usage().workspace_peak_bytes)
                .max()
                .unwrap(),
        },
        reserved_bytes: case.writes.iter().map(|w| w.retained_bytes()).sum(),
        timeout_seconds: 300,
    }
}
pub(crate) struct ExpectedCalibration {
    pub(crate) component: ValidationComponent,
    pub(crate) registered: usize,
    pub(crate) eligible: usize,
    pub(crate) positive: usize,
    pub(crate) negative: usize,
    pub(crate) test: usize,
    pub(crate) status: dx::domain::validation_pav::ValidationPavStatus,
}

pub(super) async fn verify(
    pool: &PgPool,
    case: &Case<'_>,
    plan: &ValidationStatisticsPlan,
    expected: Option<&ExpectedCalibration>,
) {
    let before = writes::snapshot(pool, case.id).await;
    case.publish_inputs(pool, plan).await;
    let saved = writes::snapshot(pool, case.id).await;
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
    let store = PgStore::for_fixtures(one.clone());
    let scans: Vec<_> = case
        .writes
        .iter()
        .filter(|w| matches!(w.kind(), ValidationInputWriteKind::CompleteScan { .. }))
        .collect();
    if expected.is_some() {
        assert_eq!(scans.len(), 1);
    }
    let mut reader_original = None;
    for w in &scans {
        let ValidationInputWriteKind::CompleteScan {
            pages,
            registered_samples,
        } = w.kind()
        else {
            unreachable!()
        };
        let components = if let Some(expected) = expected {
            assert_eq!(*registered_samples, expected.registered);
            assert!(expected.eligible > 0 && expected.test > 0);
            vec![expected.component]
        } else if *registered_samples == 0 {
            ValidationComponent::ALL.to_vec()
        } else if *pages > 1 && w.source_index() == 0 {
            // Keep the original B1 calibration check; one real B0 preparation also proves
            // the new storage contract across the complete original page references.
            vec![ValidationComponent::B1, ValidationComponent::B0Historical]
        } else {
            vec![ValidationComponent::B1]
        };
        for component in components {
            let calls = AtomicUsize::new(0);
            let result = prepare_validation_calibration(
                &store,
                request(case, plan, w.source_index(), component),
                &|| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                },
            )
            .await
            .unwrap();
            verify_document(
                &result,
                request(case, plan, w.source_index(), component).reserved_bytes
                    + plan.retained_bytes()
                    + case.encoding.retained_bytes()
                    + 4 * (serde_json::to_vec(&before).unwrap().len()
                        + serde_json::to_vec(&saved).unwrap().len()),
            );
            if let Some(expected) = expected {
                assert_eq!(
                    result.calibration().fit().eligible_samples(),
                    expected.eligible
                );
                assert_eq!(
                    result.calibration().fit().positive_samples(),
                    expected.positive
                );
                assert_eq!(
                    result.calibration().fit().negative_samples(),
                    expected.negative
                );
                assert_eq!(
                    result.calibration().purposes()[&ValidationEvaluationPurpose::TestEvaluation]
                        .registered,
                    expected.test
                );
                assert_eq!(
                    result
                        .calibration()
                        .combined_groups()
                        .values()
                        .map(|g| g.samples)
                        .sum::<usize>(),
                    expected.eligible
                );
                assert_eq!(result.calibration().fit().status(), expected.status);
            }
            assert_eq!(result.protocol_id(), case.id);
            assert_eq!(result.source_index(), w.source_index());
            assert_eq!(result.component(), component);
            assert_eq!(result.pages().len(), *pages);
            assert_eq!(result.input().scan_hash(), w.content_hash());
            assert_eq!(
                result.calibration().scan().original_counts().registered,
                *registered_samples
            );
            assert_eq!(
                result
                    .calibration()
                    .purposes()
                    .values()
                    .map(|c| c.registered)
                    .sum::<usize>(),
                *registered_samples
            );
            assert_eq!(
                result.calibration().fit().eligible_samples(),
                result.calibration().purposes()[&ValidationEvaluationPurpose::CalibrationFit]
                    .eligible_events
            );
            assert_eq!(
                result.captured().numeric_fit_hash(),
                result.calibration().fit().content_hash()
            );
            assert_eq!(
                result.unit_hash(),
                plan.units()[result.unit_ordinal()].content_hash
            );
            assert!(
                matches!(plan.units()[result.unit_ordinal()].work,ValidationStatisticsWork::Calibration{source_index,component:c} if source_index==w.source_index()&&c==component)
            );
            assert!(result.usage().source_bytes > 0);
            assert!(result.usage().reference_visits > case.encoding.reference_visits());
            if w.source_index() == 0 && component == ValidationComponent::B0Historical {
                Box::pin(super::calibration_storage::verify(pool, case, &result)).await;
                Box::pin(super::calibration_writes::verify(pool, case, &result, plan)).await;
            }
            eprintln!(
                "actual calibration: source={} component={component:?} rows={} pages={} fitting={} groups={} blocks={} test={} status={:?}",
                w.source_index(),
                registered_samples,
                pages,
                result.calibration().fit().eligible_samples(),
                result.calibration().combined_groups().len(),
                result.calibration().fit().blocks().len(),
                result.calibration().purposes()[&ValidationEvaluationPurpose::TestEvaluation]
                    .registered,
                result.calibration().fit().status()
            );
            if w.source_index() == 0 && component == ValidationComponent::B1 && *pages <= 1 {
                let bytes = serde_json::to_vec(&result).unwrap();
                let prior = result.usage();
                drop(result);
                let mut weaker_request = request(case, plan, 0, component);
                weaker_request.previous_usage.source_bytes = 0;
                weaker_request.reserved_bytes += bytes.capacity();
                let weaker = prepare_validation_calibration(&store, weaker_request, &|| Ok(()))
                    .await
                    .unwrap();
                assert_eq!(serde_json::to_vec(&weaker).unwrap(), bytes);
                assert_eq!(
                    weaker.usage().source_bytes,
                    prior.source_bytes,
                    "restoring the durable prefix must preserve all reads since opening"
                );
                drop(weaker);
                let mut repeated_request = request(case, plan, 0, component);
                repeated_request.previous_usage = prior;
                repeated_request.reserved_bytes += bytes.capacity();
                let repeat = prepare_validation_calibration(&store, repeated_request, &|| Ok(()))
                    .await
                    .unwrap();
                assert_eq!(serde_json::to_vec(&repeat).unwrap(), bytes);
                assert!(repeat.usage().source_bytes > prior.source_bytes);
                assert!(repeat.usage().reference_visits > prior.reference_visits);
                drop(repeat);
                drop(bytes);
                let stop = calls.load(Ordering::SeqCst) / 2;
                let calls = AtomicUsize::new(0);
                let error = prepare_validation_calibration(
                    &store,
                    request(case, plan, 0, component),
                    &|| {
                        if calls.fetch_add(1, Ordering::SeqCst) >= stop {
                            Err(AppError::WorkTimeout)
                        } else {
                            Ok(())
                        }
                    },
                )
                .await
                .unwrap_err();
                assert_eq!(error.code(), "work_timeout");
                sqlx::query("SELECT 1").execute(&one).await.unwrap();
            } else if scans.len() == 1
                && component == ValidationComponent::B0Historical
                && *registered_samples > 0
            {
                // The original single-source fixture has no further component after B0.
                // Retain its prepared Calibration instead of rebuilding the full source.
                reader_original = Some(result);
            }
        }
    }
    assert_eq!(writes::snapshot(pool, case.id).await, saved);
    if scans.iter().any(|w| {
        w.source_index() == 0
            && matches!(
                w.kind(),
                ValidationInputWriteKind::CompleteScan {
                    registered_samples: 0,
                    ..
                }
            )
    }) {
        let reserved = 4
            * (serde_json::to_vec(&before).unwrap().len()
                + serde_json::to_vec(&saved).unwrap().len());
        let packed = serde_json::to_vec(&saved).unwrap().into_boxed_slice();
        Box::pin(super::calibration_writes::verify_source_calibrations(
            pool, case, plan, &packed, reserved, None,
        ))
        .await;
        assert_eq!(writes::snapshot(pool, case.id).await, saved);
    }
    if let Some(original) = reader_original {
        // The old writer/DDL assertions have finished. Their snapshots and this
        // redundant saved-input copy must not overlap the reader's committed snapshot.
        drop(saved);
        one.close().await;
        let reserved = 4 * serde_json::to_vec(&before).unwrap().len();
        Box::pin(super::calibration_writes::verify_restoration(
            pool, case, &original, plan, reserved,
        ))
        .await;
        drop(original);
        let packed = serde_json::to_vec(&writes::snapshot(pool, case.id).await)
            .unwrap()
            .into_boxed_slice();
        Box::pin(super::calibration_writes::verify_source_calibrations(
            pool, case, plan, &packed, reserved, expected,
        ))
        .await;
        writes::restore(pool, case.id, &before).await;
        assert_eq!(writes::snapshot(pool, case.id).await, before);
        eprintln!(
            "calibration preparation and restoration: original nonempty single-source result reused after writer snapshots released; complete original fixture restored"
        );
        return;
    }
    if expected.is_some() {
        // This actual partitioned source proves Calibration/Test accounting. The full
        // error matrix stays in the existing small-source scenarios below.
        one.close().await;
        writes::restore(pool, case.id, &before).await;
        eprintln!(
            "calibration preparation: nonempty Calibration and independent Test counts, original pages/models/dependencies and readonly single connection verified; original fixture restored"
        );
        return;
    }
    if scans.iter().any(
        |w| matches!(w.kind(), ValidationInputWriteKind::CompleteScan { pages, .. } if *pages>1),
    ) {
        // The same error matrix is exercised on small actual sources; this fixture proves full paging.
        one.close().await;
        writes::restore(pool, case.id, &before).await;
        eprintln!(
            "calibration preparation: every original cross-page row/model/label/dependency and complete scan consumed; original fixture restored"
        );
        return;
    }
    let component = ValidationComponent::B1;
    for fault in 0..3 {
        let mut q = request(case, plan, 0, component);
        match fault {
            0 => q.reserved_bytes = usize::MAX,
            1 => q.previous_usage.source_bytes = ValidationRules::baseline().maximum_source_bytes,
            _ => q.previous_usage.reference_visits = ValidationRules::baseline().maximum_visits,
        }
        assert_eq!(
            prepare_validation_calibration(&store, q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(
        "DELETE FROM validation_evaluation_scan_publication WHERE job_id=$1 AND source_ordinal=0",
    )
    .bind(case.id)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        prepare_validation_calibration(&store, request(case, plan, 0, component), &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    writes::restore(pool, case.id, &saved).await;
    let table = if scans[0].kind()
        == &(ValidationInputWriteKind::CompleteScan {
            pages: 0,
            registered_samples: 0,
        }) {
        "validation_evaluation_scan"
    } else {
        "validation_evaluation_page"
    };
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE {table} SET content=jsonb_set(content,'{{version}}',to_jsonb(repeat('x',length(content->>'version')))) WHERE job_id=$1 AND source_ordinal=0"))).bind(case.id).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        prepare_validation_calibration(&store, request(case, plan, 0, component), &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    one.close().await;
    writes::restore(pool, case.id, &before).await;
    eprintln!(
        "calibration preparation: complete physical pages/scan, original unit/labels/models/dependencies, repeat/partial/corruption/capacity/cancel and readonly single connection verified; original fixture restored"
    );
}

fn verify_document(
    result: &dx::application::validation_calibration_preparation::PreparedValidationCalibration,
    reserved: usize,
) {
    let started = std::time::Instant::now();
    let text = serde_json::to_string(result).unwrap();
    let bytes = text.len();
    let whole_body = dx::domain::policy::content_hash(result).unwrap();
    let held = reserved + result.retained_bytes() + 6 * bytes;
    assert!(held < ValidationRules::baseline().maximum_frozen_bytes);
    let document =
        ValidationCalibrationDocument::decode(text, result.content_hash(), bytes, held, &|| Ok(()))
            .unwrap();
    assert_eq!(document.content_hash(), result.content_hash());
    assert_eq!(
        document.numeric().content_hash(),
        result.calibration().fit().content_hash()
    );
    assert_eq!(
        dx::domain::policy::content_hash(document.content()).unwrap(),
        whole_body,
        "complete original body, including group names, must remain unchanged"
    );
    if result.component() == ValidationComponent::B0Historical {
        eprintln!(
            "calibration document: original complete {} rows / {} pages, {} exact score groups / {} blocks and all support facts retained; elapsed={:.3}s; document grants no physical publication",
            result.calibration().scan().original_counts().registered,
            result.pages().len(),
            document.numeric().groups().len(),
            document.numeric().blocks().len(),
            started.elapsed().as_secs_f64()
        );
    }
}
