//! One actual eight-component publication fixture; every assertion reuses the same source.
use super::*;
use dx::application::validation_input_publication::ValidationInputWriteKind;
use dx::application::validation_source_calibrations::{
    ValidationSourceCalibrationsQuery, restore_validation_source_calibrations,
};
use dx::domain::validation_scope::ValidationComponent;

pub(crate) async fn verify(
    pool: &PgPool,
    case: &Case<'_>,
    plan: &ValidationStatisticsPlan,
    saved: &[u8],
    reserved: usize,
    expected: Option<&super::super::calibration::ExpectedCalibration>,
) {
    let started = std::time::Instant::now();
    let registered = case
        .writes
        .iter()
        .find_map(|w| match w.kind() {
            ValidationInputWriteKind::CompleteScan {
                registered_samples, ..
            } if w.source_index() == 0 => Some(*registered_samples),
            _ => None,
        })
        .unwrap();
    let faults = registered == 0;
    // Complete rollback bytes remain live; no parsed snapshot tree overlaps application reads.
    let reserved = reserved + saved.len() + 128;
    let writer = PgStore::for_fixtures(pool.clone());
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
    let reader = PgStore::for_fixtures(one.clone());
    let mut bodies = Vec::<Box<[u8]>>::new();
    let mut commits = Vec::<ValidationCalibrationCommit>::new();
    let mut previous =
        super::super::calibration::request(case, plan, 0, ValidationComponent::B0Historical)
            .previous_usage;
    for component in ValidationComponent::ALL {
        let step = std::time::Instant::now();
        let bytes = bodies.iter().map(|b| b.len() + 128).sum::<usize>() + commits.len() * 1024;
        let mut q = super::super::calibration::request(case, plan, 0, component);
        q.previous_usage = previous;
        q.reserved_bytes += reserved + bytes;
        let p = Box::pin(prepare_validation_calibration(&reader, q, &|| Ok(())))
            .await
            .unwrap();
        if let Some(expected) = expected
            && component == expected.component
        {
            assert_eq!(registered, expected.registered);
            assert_eq!(p.calibration().fit().eligible_samples(), expected.eligible);
            assert_eq!(p.calibration().fit().positive_samples(), expected.positive);
            assert_eq!(p.calibration().fit().negative_samples(), expected.negative);
            assert_eq!(p.calibration().fit().status(), expected.status);
            assert_eq!(p.calibration().purposes()[&dx::application::validation_cohorts::ValidationEvaluationPurpose::TestEvaluation].registered, expected.test);
        }
        let mut tx = pool.begin().await.unwrap();
        case.prefix(&mut tx, p.unit_ordinal()).await;
        tx.commit().await.unwrap();
        let lease = M1Lease {
            job: writer.m1_job(case.id).await.unwrap(),
            owner_token: case.owner,
        };
        let committed = writer
            .publish_validation_calibration(
                request(
                    case,
                    &lease,
                    &p,
                    p.usage(),
                    reserved + bytes + plan.retained_bytes(),
                ),
                &|| Ok(()),
            )
            .await
            .unwrap();
        ack(&committed, &p);
        previous = committed.usage();
        bodies.push(serde_json::to_vec(&p).unwrap().into_boxed_slice());
        commits.push(committed);
        if !faults {
            eprintln!(
                "all8 calibration publication: {component:?} rows={registered} elapsed={:.3}s",
                step.elapsed().as_secs_f64()
            );
        }
    }
    let committed = packed_snapshot(pool, case.id).await;
    let retained = reserved
        + bodies.iter().map(|b| b.len() + 128).sum::<usize>()
        + commits.len() * 1024
        + committed.len()
        + 128;
    let q = || ValidationSourceCalibrationsQuery {
        protocol_id: case.id,
        source_index: 0,
        plan,
        encoding: case.encoding,
        previous_usage: previous,
        reserved_bytes: retained
            + case
                .writes
                .iter()
                .map(|w| w.retained_bytes())
                .sum::<usize>(),
        timeout_seconds: 300,
    };
    let restore_started = std::time::Instant::now();
    let calls = std::sync::atomic::AtomicUsize::new(0);
    let restored = Box::pin(restore_validation_source_calibrations(
        &reader,
        q(),
        &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
    ))
    .await
    .unwrap();
    assert_eq!(restored.protocol_id(), case.id);
    assert_eq!(restored.source_index(), 0);
    assert_eq!(restored.calibrations().len(), 8);
    assert!(matches!(
        plan.units()[restored.source_complete_unit()].work,
        dx::application::validation_work_plan::ValidationStatisticsWork::SourceComplete {
            source_index: 0
        }
    ));
    for (index, original) in restored.calibrations().iter().enumerate() {
        assert_eq!(
            original.prepared().component(),
            ValidationComponent::ALL[index]
        );
        assert_eq!(
            serde_json::to_vec(original.prepared()).unwrap().as_slice(),
            bodies[index].as_ref()
        );
        let actual = original.publication();
        let expected = &commits[index];
        assert_eq!(actual.protocol_id(), expected.protocol_id());
        assert_eq!(actual.source_index(), expected.source_index());
        assert_eq!(actual.unit_ordinal(), expected.unit_ordinal());
        assert_eq!(actual.content_hash(), expected.content_hash());
        assert_eq!(actual.generation(), expected.generation());
        assert_eq!(actual.saved_at(), expected.saved_at());
        assert_eq!(actual.committed_at(), expected.committed_at());
        assert!(actual.committed_at() <= restored.read_at());
    }
    assert!(restored.usage().source_bytes > previous.source_bytes);
    assert!(restored.usage().reference_visits > previous.reference_visits);
    eprintln!(
        "all8 calibration restore: rows={registered} full original bodies and first clocks elapsed={:.3}s",
        restore_started.elapsed().as_secs_f64()
    );
    let full_usage = restored.usage();
    let before_last = restored.calibrations()[6].prepared().usage();
    drop(restored);
    assert_snapshot(pool, case.id, &committed).await;
    // Leave enough cumulative budget for the first seven components, but not the eighth.
    // Both attempts reuse the same published fixture; a per-component reset would pass wrongly.
    let rules = dx::domain::validation_rules::ValidationRules::baseline();
    if faults {
        for bytes in [true, false] {
            let mut limited = q();
            if bytes {
                let used = full_usage.source_bytes - previous.source_bytes;
                let tail = full_usage.source_bytes - before_last.source_bytes;
                assert!(tail > 16);
                limited.previous_usage.source_bytes = rules.maximum_source_bytes - used + tail / 2;
            } else {
                let used = full_usage.reference_visits - previous.reference_visits;
                let tail = full_usage.reference_visits - before_last.reference_visits;
                assert!(tail > 16);
                limited.previous_usage.reference_visits = rules.maximum_visits - used + tail / 2;
            }
            let error = Box::pin(restore_validation_source_calibrations(
                &reader,
                limited,
                &|| Ok(()),
            ))
            .await
            .unwrap_err();
            assert_eq!(error.code(), "capacity_exceeded");
            sqlx::query("SELECT 1").execute(&one).await.unwrap();
            assert_snapshot(pool, case.id, &committed).await;
        }
    }
    // The new actual probability consumer reuses these eight committed calibrations.
    // No source or calibration is regenerated for these additional wiring assertions.
    let probability_started = std::time::Instant::now();
    let probability_calls = std::sync::atomic::AtomicUsize::new(0);
    let probability = Box::pin(
        dx::application::validation_probability_preparation::prepare_validation_probabilities(
            &reader,
            q(),
            &|| {
                probability_calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        ),
    )
    .await
    .unwrap();
    assert_eq!(probability.protocol_id(), case.id);
    assert_eq!(probability.source_index(), 0);
    assert!(matches!(
        plan.units()[probability.unit_ordinal()].work,
        dx::application::validation_work_plan::ValidationStatisticsWork::SourceComplete {
            source_index: 0
        }
    ));
    assert_eq!(
        probability.unit_hash(),
        plan.units()[probability.unit_ordinal()].content_hash
    );
    let body: Value = serde_json::from_str(probability.content()).unwrap();
    assert_eq!(
        dx::domain::policy::content_hash(&body).unwrap(),
        probability.content_hash()
    );
    let components = body["components"].as_array().unwrap();
    assert_eq!(components.len(), 8);
    for (index, component) in components.iter().enumerate() {
        assert_eq!(
            component["component"],
            serde_json::to_value(ValidationComponent::ALL[index]).unwrap()
        );
        assert_eq!(
            component["calibration_hash"],
            body["calibrations"][index]["calibration_hash"]
        );
        assert_eq!(
            body["calibrations"][index]["preparation_hash"],
            commits[index].content_hash()
        );
        assert_eq!(component["purposes"].as_object().unwrap().len(), 5);
        let original: Value = serde_json::from_slice(&bodies[index]).unwrap();
        let mut count = 0u64;
        for (purpose, counts) in component["purposes"].as_object().unwrap() {
            assert_eq!(
                counts["counts"]["registered"],
                original["calibration"]["purposes"][purpose]["registered"]
            );
            if faults {
                assert_eq!(counts["counts"]["registered"], 0);
            }
            count += counts["counts"]["registered"].as_u64().unwrap();
        }
        assert_eq!(count, registered as u64);
        let test_key = serde_json::to_value(
            dx::application::validation_cohorts::ValidationEvaluationPurpose::TestEvaluation,
        )
        .unwrap();
        assert_eq!(
            component["test_reliability"]["metrics"]["counts"]["registered"],
            original["calibration"]["purposes"][test_key.as_str().unwrap()]["registered"]
        );
        assert_eq!(
            component["test_reliability"]["metrics"]["bins"]
                .as_array()
                .unwrap()
                .len(),
            10
        );
    }
    let pair_results = body["pairs"].as_array().unwrap();
    assert_eq!(pair_results.len(), 4);
    let mut actual = std::collections::BTreeSet::new();
    for pair in pair_results {
        let value = &pair["original_policy"];
        assert_eq!(
            value["candidate"],
            serde_json::to_value(ValidationComponent::B6).unwrap()
        );
        actual.insert(value["baseline"].as_str().unwrap().to_owned());
        assert!(!pair["scope_indices"].as_array().unwrap().is_empty());
        assert_eq!(value["purposes"].as_object().unwrap().len(), 5);
    }
    assert_eq!(
        actual,
        [
            ValidationComponent::B1,
            ValidationComponent::B2,
            ValidationComponent::B4,
            ValidationComponent::B5
        ]
        .into_iter()
        .map(|c| serde_json::to_value(c)
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned())
        .collect()
    );
    if faults {
        let mut repeat_query = q();
        repeat_query.previous_usage = probability.usage();
        repeat_query.reserved_bytes +=
            probability.retained_bytes() + 4 * probability.content().len();
        let repeat = Box::pin(
            dx::application::validation_probability_preparation::prepare_validation_probabilities(
                &reader,
                repeat_query,
                &|| Ok(()),
            ),
        )
        .await
        .unwrap();
        assert_eq!(repeat.content(), probability.content());
        assert_eq!(repeat.content_hash(), probability.content_hash());
        assert!(repeat.usage().source_bytes > probability.usage().source_bytes);
        assert!(repeat.usage().reference_visits > probability.usage().reference_visits);
        assert!(repeat.read_at() >= probability.read_at());
        drop(repeat);
    }
    let probability_usage = probability.usage();
    drop(body);
    drop(probability);
    assert_snapshot(pool, case.id, &committed).await;
    if faults {
        for bytes in [true, false] {
            let mut limited = q();
            if bytes {
                let total = probability_usage.source_bytes - previous.source_bytes;
                let after_calibration = probability_usage.source_bytes - full_usage.source_bytes;
                assert!(after_calibration > 16);
                limited.previous_usage.source_bytes =
                    rules.maximum_source_bytes - total + after_calibration / 2;
            } else {
                let total = probability_usage.reference_visits - previous.reference_visits;
                let after_calibration =
                    probability_usage.reference_visits - full_usage.reference_visits;
                assert!(after_calibration > 16);
                limited.previous_usage.reference_visits =
                    rules.maximum_visits - total + after_calibration / 2;
            }
            let error = Box::pin(
            dx::application::validation_probability_preparation::prepare_validation_probabilities(
                &reader,
                limited,
                &|| Ok(()),
            ),
        )
        .await
        .unwrap_err();
            assert_eq!(error.code(), "capacity_exceeded");
            sqlx::query("SELECT 1").execute(&one).await.unwrap();
            assert_snapshot(pool, case.id, &committed).await;
        }
        let calibration_calls = calls.load(Ordering::SeqCst);
        let after_calibration = probability_calls.load(Ordering::SeqCst) - calibration_calls;
        assert!(after_calibration > 16);
        let stop_probability = calibration_calls + after_calibration / 2;
        let progress = std::sync::atomic::AtomicUsize::new(0);
        let error = Box::pin(
            dx::application::validation_probability_preparation::prepare_validation_probabilities(
                &reader,
                q(),
                &|| {
                    if progress.fetch_add(1, Ordering::SeqCst) >= stop_probability {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                },
            ),
        )
        .await
        .unwrap_err();
        assert_eq!(error.code(), "work_timeout");
        sqlx::query("SELECT 1").execute(&one).await.unwrap();
        assert_snapshot(pool, case.id, &committed).await;
    }
    eprintln!(
        "actual probability preparation: all8 own components and4 declared directed pairs, five original purpose denominators and independent Test ten bins, complete published references; rows={registered} fault_matrix={faults} original fixture unchanged; elapsed={:.3}s",
        probability_started.elapsed().as_secs_f64()
    );
    if faults {
        let stop = calls.load(Ordering::SeqCst) / 2;
        let call = std::sync::atomic::AtomicUsize::new(0);
        let error = Box::pin(restore_validation_source_calibrations(
            &reader,
            q(),
            &|| {
                if call.fetch_add(1, Ordering::SeqCst) >= stop {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            },
        ))
        .await
        .unwrap_err();
        assert_eq!(error.code(), "work_timeout");
        sqlx::query("SELECT 1").execute(&one).await.unwrap();
        assert_snapshot(pool, case.id, &committed).await;
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("DELETE FROM validation_calibration WHERE job_id=$1 AND unit_ordinal=$2")
            .bind(case.id)
            .bind(commits.last().unwrap().unit_ordinal() as i32)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        let error = Box::pin(restore_validation_source_calibrations(
            &reader,
            q(),
            &|| Ok(()),
        ))
        .await
        .unwrap_err();
        assert!(
            matches!(error,AppError::Domain(ref e) if e.field=="validation_calibration_missing_body"),
            "{error:?}"
        );
        sqlx::query("SELECT 1").execute(&one).await.unwrap();
        let error = Box::pin(
            dx::application::validation_probability_preparation::prepare_validation_probabilities(
                &reader,
                q(),
                &|| Ok(()),
            ),
        )
        .await
        .unwrap_err();
        assert!(
            matches!(error,AppError::Domain(ref e) if e.field=="validation_calibration_missing_body"),
            "{error:?}"
        );
        sqlx::query("SELECT 1").execute(&one).await.unwrap();
        restore_snapshot(pool, case.id, &committed).await;
        assert_snapshot(pool, case.id, &committed).await;
    }
    one.close().await;
    restore_snapshot(pool, case.id, saved).await;
    assert_snapshot(pool, case.id, saved).await;
    eprintln!(
        "source calibrations: all8 actual complete bodies/first clocks and complete probabilities restored from one readonly connection; rows={registered} fault_matrix={faults}; complete original fixture preserved; elapsed={:.3}s",
        started.elapsed().as_secs_f64()
    );
}

async fn packed_snapshot(pool: &PgPool, id: uuid::Uuid) -> Box<[u8]> {
    serde_json::to_vec(&writes::snapshot(pool, id).await)
        .unwrap()
        .into_boxed_slice()
}
async fn assert_snapshot(pool: &PgPool, id: uuid::Uuid, expected: &[u8]) {
    assert_eq!(packed_snapshot(pool, id).await.as_ref(), expected);
}
async fn restore_snapshot(pool: &PgPool, id: uuid::Uuid, saved: &[u8]) {
    let rows: Vec<Value> = serde_json::from_slice(saved).unwrap();
    writes::restore(pool, id, &rows).await;
}
