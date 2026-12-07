//! Actual raw diagnostics consume the existing complete publication fixture once.
use super::{Case, ValidationInputWriteKind, writes};
use dx::{
    application::{
        error::AppError,
        validation_cohorts::ValidationEvaluationPurpose,
        validation_raw_diagnostics::{
            ValidationRawDiagnosticsPreparation, prepare_validation_raw_diagnostics,
        },
        validation_work_plan::{ValidationStatisticsPlan, ValidationStatisticsWork},
    },
    domain::{validation_rules::ValidationRules, validation_scope::ValidationComponent},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use std::sync::atomic::{AtomicUsize, Ordering};

fn request<'a>(
    case: &'a Case<'_>,
    plan: &'a ValidationStatisticsPlan,
    source: usize,
) -> ValidationRawDiagnosticsPreparation<'a> {
    // Identical input ownership and historical prefix to the original calibration fixture.
    let q = super::calibration::request(case, plan, source, ValidationComponent::B0Historical);
    ValidationRawDiagnosticsPreparation {
        protocol_id: q.protocol_id,
        source_index: q.source_index,
        component: q.component,
        plan,
        encoding: q.encoding,
        previous_usage: q.previous_usage,
        reserved_bytes: q.reserved_bytes,
        timeout_seconds: q.timeout_seconds,
    }
}

pub(super) async fn verify_loaded(pool: &PgPool, case: &Case<'_>, plan: &ValidationStatisticsPlan) {
    let saved = writes::snapshot(pool, case.id).await;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM validation_calibration WHERE job_id=$1")
            .bind(case.id)
            .fetch_one(pool)
            .await
            .unwrap(),
        0,
        "the original raw unit must work before any later calibration publication"
    );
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
    for w in &scans {
        let ValidationInputWriteKind::CompleteScan {
            pages,
            registered_samples,
        } = w.kind()
        else {
            unreachable!()
        };
        let calls = AtomicUsize::new(0);
        let result = prepare_validation_raw_diagnostics(
            &store,
            request(case, plan, w.source_index()),
            &|| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        )
        .await
        .unwrap();
        assert_eq!(result.protocol_id(), case.id);
        assert_eq!(result.source_index(), w.source_index());
        assert_eq!(result.component(), ValidationComponent::B0Historical);
        assert_eq!(result.statistics_hash(), case.encoding.content_hash());
        assert_eq!(result.plan_hash(), plan.content_hash());
        assert_eq!(
            result.unit_hash(),
            plan.units()[result.unit_ordinal()].content_hash
        );
        assert!(
            matches!(plan.units()[result.unit_ordinal()].work, ValidationStatisticsWork::SourceRawDiagnostics { source_index, component: ValidationComponent::B0Historical } if source_index == w.source_index())
        );
        assert!(
            matches!(plan.units()[result.unit_ordinal()+1].work, ValidationStatisticsWork::Calibration { source_index, component: ValidationComponent::B0Historical } if source_index == w.source_index())
        );
        assert_eq!(result.pages().len(), *pages);
        assert_eq!(result.input().scan_hash(), w.content_hash());
        let diagnostics = result.diagnostics();
        assert_eq!(
            diagnostics.scan().original_counts().registered,
            *registered_samples
        );
        assert_eq!(diagnostics.scan().pages(), *pages);
        assert_eq!(diagnostics.purposes().len(), 5);
        assert_eq!(
            diagnostics
                .purposes()
                .values()
                .map(|p| p.counts.registered)
                .sum::<usize>(),
            *registered_samples
        );
        // Original stage counts are independently verified by the complete input scan.
        use dx::domain::research_partitions::ResearchStage;
        for (stage, purpose) in [
            (
                ResearchStage::Train,
                ValidationEvaluationPurpose::TrainDiagnostic,
            ),
            (
                ResearchStage::Tune,
                ValidationEvaluationPurpose::TuneDiagnostic,
            ),
            (
                ResearchStage::Calibration,
                ValidationEvaluationPurpose::CalibrationFit,
            ),
            (
                ResearchStage::Test,
                ValidationEvaluationPurpose::TestEvaluation,
            ),
        ] {
            assert_eq!(
                diagnostics.purposes()[&purpose].counts.registered,
                diagnostics.scan().original_counts().stages[&stage].registered
            );
        }
        assert_eq!(
            diagnostics.purposes()[&ValidationEvaluationPurpose::OutsideRegisteredIntervals]
                .counts
                .registered,
            diagnostics.scan().original_counts().outside_partitions
        );
        for p in diagnostics.purposes().values() {
            assert_eq!(p.continuous.eligible_samples(), p.counts.eligible_responses);
            assert_eq!(p.ranking.eligible_samples(), p.counts.eligible_events);
        }
        assert!(
            result.usage().source_bytes
                > request(case, plan, w.source_index())
                    .previous_usage
                    .source_bytes
        );
        assert!(
            result.usage().reference_visits
                > request(case, plan, w.source_index())
                    .previous_usage
                    .reference_visits
        );
        // Compare every actual physical page reference, not just the number of pages.
        let references = serde_json::to_value(result.pages()).unwrap();
        let physical: Vec<(i32, i32, String, String, i64, chrono::DateTime<chrono::Utc>)> = sqlx::query_as(
            "SELECT p.page_ordinal,p.unit_ordinal,r.unit_hash,p.content_hash,p.generation,p.recorded_at FROM validation_evaluation_page_publication p JOIN validation_statistics_receipt r ON r.job_id=p.job_id AND r.ordinal=p.unit_ordinal WHERE p.job_id=$1 AND p.source_ordinal=$2 ORDER BY p.page_ordinal"
        ).bind(case.id).bind(w.source_index() as i32).fetch_all(pool).await.unwrap();
        assert_eq!(physical.len(), *pages);
        for (reference, (page, unit, unit_hash, hash, generation, recorded_at)) in
            references.as_array().unwrap().iter().zip(physical)
        {
            assert_eq!(reference["page_ordinal"], page);
            assert_eq!(reference["unit_ordinal"], unit);
            assert_eq!(reference["unit_hash"], unit_hash);
            assert_eq!(reference["content_hash"], hash);
            assert_eq!(reference["generation"], generation);
            assert_eq!(
                serde_json::from_value::<chrono::DateTime<chrono::Utc>>(
                    reference["recorded_at"].clone()
                )
                .unwrap(),
                recorded_at
            );
        }
        eprintln!(
            "actual raw diagnostics: source={} rows={} pages={} calibration={} test={} original unit={} before calibration",
            w.source_index(),
            registered_samples,
            pages,
            diagnostics.purposes()[&ValidationEvaluationPurpose::CalibrationFit]
                .counts
                .registered,
            diagnostics.purposes()[&ValidationEvaluationPurpose::TestEvaluation]
                .counts
                .registered,
            result.unit_ordinal()
        );
        if w.source_index() == 0 && *registered_samples == 0 {
            let bytes = serde_json::to_vec(&result).unwrap();
            let previous = result.usage();
            drop(result);
            let mut q = request(case, plan, 0);
            q.previous_usage = previous;
            q.reserved_bytes += bytes.capacity();
            let repeat = prepare_validation_raw_diagnostics(&store, q, &|| Ok(()))
                .await
                .unwrap();
            assert_eq!(serde_json::to_vec(&repeat).unwrap(), bytes);
            assert!(repeat.usage().source_bytes > previous.source_bytes);
            assert!(repeat.usage().reference_visits > previous.reference_visits);
            drop(repeat);
            drop(bytes);
            // Physical reads include 25ms cancellation polling, so a successful run's
            // last callback count is timing-dependent. Cancel at a fixed early bound;
            // deterministic terminal cancellation is covered by the pure collector test.
            assert!(calls.load(Ordering::SeqCst) > 10);
            let seen = AtomicUsize::new(0);
            assert_eq!(
                prepare_validation_raw_diagnostics(&store, request(case, plan, 0), &|| {
                    if seen.fetch_add(1, Ordering::SeqCst) + 1 == 10 {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                })
                .await
                .unwrap_err()
                .code(),
                "work_timeout"
            );
            sqlx::query("SELECT 1").execute(&one).await.unwrap();
        }
    }
    assert_eq!(writes::snapshot(pool, case.id).await, saved);
    // The physical fault matrix belongs in the small source. Cross-page and partitioned
    // sources prove complete reading without rebuilding their upstream workflow per fault.
    if scans[0].kind()
        == &(ValidationInputWriteKind::CompleteScan {
            pages: 0,
            registered_samples: 0,
        })
    {
        for fault in 0..5 {
            let mut q = request(case, plan, 0);
            match fault {
                0 => q.reserved_bytes = usize::MAX,
                1 => {
                    q.previous_usage.source_bytes = ValidationRules::baseline().maximum_source_bytes
                }
                2 => q.previous_usage.reference_visits = ValidationRules::baseline().maximum_visits,
                3 => q.timeout_seconds = 0,
                _ => q.source_index = usize::MAX,
            }
            let error = prepare_validation_raw_diagnostics(&store, q, &|| Ok(()))
                .await
                .unwrap_err();
            assert_eq!(
                error.code(),
                if fault < 3 {
                    "capacity_exceeded"
                } else {
                    "context_conflict"
                }
            );
        }
        for fault in 0..2 {
            let mut tx = pool.begin().await.unwrap();
            sqlx::query("SET LOCAL session_replication_role=replica")
                .execute(&mut *tx)
                .await
                .unwrap();
            if fault == 0 {
                sqlx::query("DELETE FROM validation_evaluation_scan_publication WHERE job_id=$1 AND source_ordinal=0").bind(case.id).execute(&mut *tx).await.unwrap();
            } else {
                sqlx::query("UPDATE validation_evaluation_scan SET content=jsonb_set(content,'{version}',to_jsonb(repeat('x',length(content->>'version')))) WHERE job_id=$1 AND source_ordinal=0").bind(case.id).execute(&mut *tx).await.unwrap();
            }
            tx.commit().await.unwrap();
            assert_eq!(
                prepare_validation_raw_diagnostics(&store, request(case, plan, 0), &|| Ok(()))
                    .await
                    .unwrap_err()
                    .code(),
                "context_conflict"
            );
            sqlx::query("SELECT 1").execute(&one).await.unwrap();
            writes::restore(pool, case.id, &saved).await;
        }
    }
    assert_eq!(writes::snapshot(pool, case.id).await, saved);
    one.close().await;
    eprintln!(
        "raw preparation: complete physical page/scan references, five original purposes, pre-calibration unit and readonly pool verified; original publication unchanged"
    );
}
