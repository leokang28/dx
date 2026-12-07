//! The original direct accumulator is the reference; packets never reconstruct math authority from JSON.
use super::*;
use crate::domain::{
    validation_hypotheses::ValidationPrimaryLoss,
    validation_interval::{
        ValidationIntervalAccumulator, ValidationIntervalSelection as S, ValidationIntervalSpec,
        ValidationIntervalStatus, ValidationIntervalValueStatus as V,
    },
};

fn collector(
    work: ValidationResamplingWork<'_>,
    selection: S,
    held: usize,
) -> ValidationIntervalAccumulator {
    ValidationIntervalAccumulator::new(
        work.groups,
        work.input,
        ValidationIntervalSpec {
            confidence_level: "0.9500000000000000000000000001",
            seed: work.seed,
            selection,
        },
        work.groups
            .reference_visits()
            .max(work.input.reference_visits()),
        held,
        &ok,
    )
    .unwrap()
}
fn state(c: &ValidationIntervalAccumulator) -> (String, usize, usize, usize) {
    (
        c.prefix_hash().into(),
        c.accepted_batches(),
        c.accepted_replicates(),
        c.reference_visits(),
    )
}
fn selections(kind: usize) -> Vec<S> {
    match kind {
        0 => vec![S::CandidateMean, S::BaselineMean, S::PairedImprovement],
        1 => vec![S::AveragePrecision],
        _ => vec![S::ExpectedCalibrationError],
    }
}

#[test]
fn complete_five_selection_intervals_and_paired_test_match_original_batches_byte_for_byte() {
    let f = Inputs::new(80, 4, 'c');
    for kind in 0..3 {
        let work: Vec<_> = (0..32)
            .map(|b| f.work(kind, b, 0x0123456789abcdef))
            .collect();
        let mut direct: Vec<_> = selections(kind)
            .into_iter()
            .map(|s| collector(work[0], s, f.others(&work)))
            .collect();
        let mut compact: Vec<_> = selections(kind)
            .into_iter()
            .map(|s| collector(work[0], s, f.others(&work)))
            .collect();
        let accumulators = direct
            .iter()
            .chain(&compact)
            .map(|c| c.retained_bytes())
            .sum::<usize>();
        let packet = prepare_validation_resampling_packet(
            &work,
            f.visits,
            f.others(&work) + accumulators,
            &ok,
        )
        .unwrap();
        let mut visits = packet.reference_visits();
        for (encoded_batch, w) in packet.pages().iter().flat_map(|p| p.batches()).zip(&work) {
            let e = encoded_batch.interval_evidence();
            assert_eq!(e.original_hash(), encoded_batch.original_hash());
            assert_eq!(e.coordinate(), encoded_batch.coordinate());
            assert_eq!(e.next_replicate() - e.first_replicate(), 32);
            // Consume before rebuilding a direct comparison batch: the packet's raw workspace is gone.
            for acc in &mut compact {
                acc.accept_projected_batch(
                    e,
                    visits,
                    f.others(&work) + packet.retained_bytes() + accumulators,
                    &ok,
                )
                .unwrap();
                visits = acc.reference_visits();
            }
            let batch = prepare_validation_resampling_batch(
                w.groups,
                w.input,
                w.seed,
                w.batch_index,
                visits,
                f.others(&work) + packet.retained_bytes() + accumulators,
                &ok,
            )
            .unwrap();
            assert_eq!(encoded_batch.body().as_bytes(), encoded(&batch));
            visits = batch.reference_visits();
            for (i, acc) in direct.iter_mut().enumerate() {
                acc.accept_batch(
                    &batch,
                    visits,
                    f.others(&work) + packet.retained_bytes() + accumulators,
                    &ok,
                )
                .unwrap();
                visits = acc.reference_visits();
                assert_eq!(acc.prefix_hash(), compact[i].prefix_hash());
            }
        }
        for (a, b) in direct.iter().zip(&compact) {
            let original = a
                .finish(visits, packet.retained_bytes() + accumulators, &ok)
                .unwrap();
            let projected = b
                .finish(
                    visits,
                    packet.retained_bytes() + accumulators + original.retained_bytes(),
                    &ok,
                )
                .unwrap();
            assert_eq!(original.status, ValidationIntervalStatus::Computed);
            assert_eq!(encoded(&original), encoded(&projected));
            assert_eq!(projected.observations.len(), 1024);
            assert_eq!(projected.batch_hashes.len(), 32);
        }
        if kind == 0 {
            let a = direct[2]
                .finish_paired_test(
                    ValidationPrimaryLoss::MeanAbsoluteError,
                    "0.2500000000000000000000000001",
                    visits,
                    packet.retained_bytes() + accumulators,
                    &ok,
                )
                .unwrap();
            let b = compact[2]
                .finish_paired_test(
                    ValidationPrimaryLoss::MeanAbsoluteError,
                    "0.2500000000000000000000000001",
                    visits,
                    packet.retained_bytes() + accumulators + a.retained_bytes(),
                    &ok,
                )
                .unwrap();
            assert_eq!(encoded(&a), encoded(&b));
            assert_eq!(a.raw_p().unwrap().denominator(), 1025);
        }
    }
}

#[test]
fn packet_boundaries_do_not_reset_original_prefix_and_missing_tail_cannot_finish() {
    let f = Inputs::new(8, 2, 'a');
    let mut acc = collector(f.work(0, 0, 7), S::PairedImprovement, 0);
    let mut visits = f.visits.max(acc.reference_visits());
    let mut expected = 0;
    for (start, end) in [(0, 7), (7, 23), (23, 32)] {
        let work: Vec<_> = (start..end).map(|b| f.work(0, b, 7)).collect();
        let packet = prepare_validation_resampling_packet(
            &work,
            visits,
            f.others(&work) + acc.retained_bytes(),
            &ok,
        )
        .unwrap();
        visits = packet.reference_visits();
        for b in packet.pages().iter().flat_map(|p| p.batches()) {
            assert_eq!(b.coordinate().batch_index, expected);
            acc.accept_projected_batch(b.interval_evidence(), visits, packet.retained_bytes(), &ok)
                .unwrap();
            visits = acc.reference_visits();
            expected += 1;
        }
        if end != 32 {
            assert!(acc.finish(visits, packet.retained_bytes(), &ok).is_err());
        }
    }
    let result = acc.finish(visits, 0, &ok).unwrap();
    assert_eq!(result.observations.len(), 1024);
    assert_eq!(result.status, ValidationIntervalStatus::InsufficientData);
}

#[test]
fn nonfinite_failure_empty_and_inapplicable_observations_keep_original_counts() {
    let failure = DomainError::new(
        "numerical_failure",
        "original_metric",
        "original failure 中文",
    );
    for case in 0..4 {
        let f = Inputs::new(if case == 0 { 0 } else { 4 }, 2, 'b');
        let rows: Vec<_> = (0..f.frame.selected_rows())
            .map(|ordinal| ValidationAdditiveRow {
                ordinal,
                group_index: ordinal / 2,
                candidate: if case == 1 {
                    ValidationAdditiveValue::NumericalFailure { error: &failure }
                } else if case == 2 {
                    ValidationAdditiveValue::NotApplicable
                } else {
                    ValidationAdditiveValue::Finite { value: "0.25" }
                },
                baseline: Some(if case == 1 {
                    ValidationAdditiveValue::PositiveInfinity
                } else if case == 2 {
                    ValidationAdditiveValue::NotApplicable
                } else {
                    ValidationAdditiveValue::Finite { value: "0.75" }
                }),
            })
            .collect();
        let input = prepare_validation_additive(
            &f.frame,
            ValidationAdditiveSpec {
                kind: ValidationAdditiveKind::LogLoss,
                applicable: case != 2,
                paired: true,
            },
            &rows,
            f.visits,
            0,
            &ok,
        )
        .unwrap();
        let work: Vec<_> = (0..32)
            .map(|batch_index| ValidationResamplingWork {
                groups: &f.frame,
                input: ValidationResamplingInput::Additive(&input),
                seed: 13,
                batch_index,
            })
            .collect();
        let mut original = collector(work[0], S::PairedImprovement, 0);
        let mut compact = collector(work[0], S::PairedImprovement, original.retained_bytes());
        let held = original.retained_bytes() + compact.retained_bytes();
        let packet = prepare_validation_resampling_packet(
            &work,
            input
                .reference_visits()
                .max(original.reference_visits())
                .max(compact.reference_visits()),
            held,
            &ok,
        )
        .unwrap();
        let mut visits = packet.reference_visits();
        for (b, w) in packet.pages().iter().flat_map(|p| p.batches()).zip(&work) {
            compact
                .accept_projected_batch(
                    b.interval_evidence(),
                    visits,
                    packet.retained_bytes() + held,
                    &ok,
                )
                .unwrap();
            visits = compact.reference_visits();
            let raw = prepare_validation_resampling_batch(
                w.groups,
                w.input,
                w.seed,
                w.batch_index,
                visits,
                packet.retained_bytes() + held,
                &ok,
            )
            .unwrap();
            original
                .accept_batch(
                    &raw,
                    raw.reference_visits(),
                    packet.retained_bytes() + held,
                    &ok,
                )
                .unwrap();
            visits = original.reference_visits();
            if case == 1 {
                assert!(b.body().contains("original failure"));
                assert!(
                    b.interval_evidence()
                        .observations(S::CandidateMean)
                        .unwrap()
                        .iter()
                        .all(|v| v.status == V::NumericalFailure)
                );
                assert!(
                    b.interval_evidence()
                        .observations(S::BaselineMean)
                        .unwrap()
                        .iter()
                        .all(|v| v.status == V::PositiveInfinity)
                );
            }
        }
        let a = original
            .finish_paired_test(
                ValidationPrimaryLoss::LogLoss,
                "0",
                visits,
                packet.retained_bytes() + held,
                &ok,
            )
            .unwrap();
        let b = compact
            .finish_paired_test(
                ValidationPrimaryLoss::LogLoss,
                "0",
                visits,
                packet.retained_bytes() + held + a.retained_bytes(),
                &ok,
            )
            .unwrap();
        assert_eq!(encoded(&a), encoded(&b));
        assert_eq!(b.interval().observations.len(), 1024);
        if case == 2 {
            assert_eq!(b.interval().counts.not_applicable, 1024);
        }
        if case < 3 {
            assert!(b.raw_p().is_none());
        }
    }
}

#[test]
fn wrong_scope_kind_input_seed_order_and_repeated_batch_never_advance() {
    let a = Inputs::new(8, 2, 'a');
    let b = Inputs::new(8, 2, 'b');
    let mut acc = collector(a.work(0, 0, 1), S::CandidateMean, 0);
    let before = state(&acc);
    for work in [
        b.work(0, 0, 1),
        a.work(1, 0, 1),
        a.work(0, 0, 2),
        a.work(0, 1, 1),
    ] {
        let packet =
            prepare_validation_resampling_packet(&[work], a.visits.max(b.visits), 0, &ok).unwrap();
        assert!(
            acc.accept_projected_batch(
                packet.pages()[0].batches()[0].interval_evidence(),
                packet.reference_visits().max(acc.reference_visits()),
                packet.retained_bytes(),
                &ok
            )
            .is_err()
        );
        assert_eq!(state(&acc), before);
    }
    let packet = a.packet(&[a.work(0, 0, 1)]);
    let e = packet.pages()[0].batches()[0].interval_evidence();
    acc.accept_projected_batch(
        e,
        packet.reference_visits().max(acc.reference_visits()),
        packet.retained_bytes(),
        &ok,
    )
    .unwrap();
    let accepted = state(&acc);
    assert!(
        acc.accept_projected_batch(e, acc.reference_visits(), packet.retained_bytes(), &ok)
            .is_err()
    );
    assert_eq!(state(&acc), accepted);
}

#[test]
fn projection_rejects_context_forgery_and_cancellation_before_returning_evidence() {
    let f = Inputs::new(8, 2, 'a');
    let packet = f.packet(&[f.work(0, 0, 3)]);
    let encoded_batch = &packet.pages()[0].batches()[0];
    let raw = prepare_validation_resampling_batch(
        &f.frame,
        f.inputs()[0],
        3,
        0,
        packet.reference_visits(),
        packet.retained_bytes(),
        &ok,
    )
    .unwrap();
    for field in 0..6 {
        let mut coordinate = encoded_batch.coordinate().clone();
        match field {
            0 => coordinate.scope_hash = "f".repeat(64),
            1 => coordinate.groups_hash = "f".repeat(64),
            2 => coordinate.input_hash = "f".repeat(64),
            3 => coordinate.kind = ValidationResamplingKind::Reliability,
            4 => coordinate.seed = "0000000000000004".into(),
            _ => coordinate.batch_index = 1,
        }
        assert!(
            ValidationIntervalBatchEvidence::capture(
                &raw,
                &coordinate,
                raw.reference_visits(),
                0,
                &ok
            )
            .is_err()
        );
    }
    let calls = AtomicUsize::new(0);
    let e = ValidationIntervalBatchEvidence::capture(
        &raw,
        encoded_batch.coordinate(),
        raw.reference_visits(),
        packet.retained_bytes(),
        &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<(), DomainError>(())
        },
    )
    .unwrap();
    assert_eq!(encoded(&e), encoded(encoded_batch.interval_evidence()));
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert!(
        ValidationIntervalBatchEvidence::capture(
            &raw,
            encoded_batch.coordinate(),
            raw.reference_visits(),
            0,
            &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == last {
                    Err(conflict("cancelled"))
                } else {
                    Ok(())
                }
            }
        )
        .is_err()
    );
    assert!(
        ValidationIntervalBatchEvidence::capture(
            &raw,
            encoded_batch.coordinate(),
            raw.reference_visits() - 1,
            0,
            &ok
        )
        .is_err()
    );
    assert!(
        ValidationIntervalBatchEvidence::capture(
            &raw,
            encoded_batch.coordinate(),
            raw.reference_visits(),
            usize::MAX,
            &ok
        )
        .is_err()
    );
}

#[test]
fn projected_acceptance_shares_exact_budgets_and_final_cancellation_is_atomic() {
    let f = Inputs::new(8, 2, 'a');
    let work = f.work(0, 0, 3);
    let packet = f.packet(&[work]);
    let e = packet.pages()[0].batches()[0].interval_evidence();
    let mut a = collector(work, S::CandidateMean, packet.retained_bytes());
    let before = state(&a);
    let visits = packet.reference_visits().max(a.reference_visits());
    let calls = AtomicUsize::new(0);
    let mut expected = collector(work, S::CandidateMean, packet.retained_bytes());
    expected
        .accept_projected_batch(e, visits, packet.retained_bytes(), &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<(), DomainError>(())
        })
        .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert!(
        a.accept_projected_batch(e, visits, packet.retained_bytes(), &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == last {
                Err(conflict("cancelled"))
            } else {
                Ok(())
            }
        })
        .is_err()
    );
    assert_eq!(state(&a), before);
    assert!(
        a.accept_projected_batch(e, e.reference_visits() - 1, packet.retained_bytes(), &ok)
            .is_err()
    );
    assert!(
        a.accept_projected_batch(e, visits, usize::MAX, &ok)
            .is_err()
    );
    assert_eq!(state(&a), before);
    let max = ValidationRules::baseline().maximum_visits;
    let cost = expected.reference_visits() - visits;
    assert!(
        a.accept_projected_batch(e, max - cost + 1, packet.retained_bytes(), &ok)
            .is_err()
    );
    assert_eq!(state(&a), before);
    let (mut good, mut bad) = (0, ValidationRules::baseline().maximum_frozen_bytes);
    while bad - good > 1 {
        let middle = good + (bad - good) / 2;
        let mut probe = collector(work, S::CandidateMean, 0);
        if probe.accept_projected_batch(e, visits, middle, &ok).is_ok() {
            good = middle;
        } else {
            bad = middle;
        }
    }
    assert!(a.accept_projected_batch(e, visits, bad, &ok).is_err());
    assert_eq!(state(&a), before);
    a.accept_projected_batch(e, max - cost, good, &ok).unwrap();
    assert_eq!(a.reference_visits(), max);
    assert_eq!(a.prefix_hash(), expected.prefix_hash());
}

#[test]
fn unpaired_batch_exposes_only_candidate_and_projection_is_excluded_from_legacy_wire_body() {
    let f = Inputs::new(4, 2, 'a');
    let rows: Vec<_> = (0..4)
        .map(|ordinal| ValidationAdditiveRow {
            ordinal,
            group_index: ordinal / 2,
            candidate: ValidationAdditiveValue::Finite { value: "0.25" },
            baseline: None,
        })
        .collect();
    let input = prepare_validation_additive(
        &f.frame,
        ValidationAdditiveSpec {
            kind: ValidationAdditiveKind::AbsoluteError,
            applicable: true,
            paired: false,
        },
        &rows,
        f.visits,
        0,
        &ok,
    )
    .unwrap();
    let work = [ValidationResamplingWork {
        groups: &f.frame,
        input: ValidationResamplingInput::Additive(&input),
        seed: 0,
        batch_index: 0,
    }];
    let packet =
        prepare_validation_resampling_packet(&work, input.reference_visits(), 0, &ok).unwrap();
    let b = &packet.pages()[0].batches()[0];
    assert!(
        b.interval_evidence()
            .observations(S::CandidateMean)
            .is_some()
    );
    for s in [
        S::BaselineMean,
        S::PairedImprovement,
        S::AveragePrecision,
        S::ExpectedCalibrationError,
    ] {
        assert!(b.interval_evidence().observations(s).is_none());
    }
    assert_eq!(
        serde_json::to_value(b).unwrap().as_object().unwrap().len(),
        3
    );
    assert!(
        packet.retained_bytes() > b.interval_evidence().retained_bytes() + encoded(&packet).len()
    );
}
