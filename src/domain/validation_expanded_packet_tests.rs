//! Synthetic v2 envelope checks; numerical rules continue to use the original typed batches.
use super::*;
use crate::domain::{
    validation_interval::{
        ValidationIntervalAccumulator, ValidationIntervalSelection as S, ValidationIntervalSpec,
        ValidationIntervalValueStatus as Status,
    },
    validation_resampling_batch::prepare_validation_resampling_batch,
};

fn work(f: &Inputs, kind: usize, count: usize) -> Vec<ValidationResamplingWork<'_>> {
    (0..count)
        .map(|i| f.work(kind, i % 32, 19 + (i / 32) as u64))
        .collect()
}

#[test]
fn explicit_version_changes_only_envelope_and_preserves_legacy_limit() {
    let f = Inputs::new(8, 2, 'a');
    let jobs: Vec<_> = (0..5).map(|i| f.work(i % 3, i / 3, 19)).collect();
    let old = f.packet(&jobs);
    let new = prepare_expanded_validation_resampling_packet(
        &jobs,
        f.visits,
        f.others(&jobs) + old.retained_bytes(),
        &ok,
    )
    .unwrap();
    assert_eq!(old.version(), VERSION);
    assert_eq!(new.version(), EXPANDED_PACKET_VERSION);
    assert_ne!(old.content_hash(), new.content_hash());
    assert_ne!(old.ordered_work_hash(), new.ordered_work_hash());
    for (a, b) in old.pages().iter().zip(new.pages()) {
        assert_ne!(a.content_hash(), b.content_hash());
        assert_eq!(encoded(&a.batches()), encoded(&b.batches()));
        for (a, b) in a.batches().iter().zip(b.batches()) {
            assert_eq!(
                encoded(a.interval_evidence()),
                encoded(b.interval_evidence())
            );
        }
    }
    let more = work(&f, 0, 65);
    assert_eq!(
        prepare_validation_resampling_packet(&more, f.visits, 0, &ok)
            .unwrap_err()
            .field,
        "validation_packet_batches"
    );
    let result =
        prepare_expanded_validation_resampling_packet(&more, f.visits, f.others(&more), &ok)
            .unwrap();
    assert_eq!(result.batches(), 65);
    assert_eq!(result.pages().last().unwrap().replicates(), 32);
}

#[test]
fn eight_complete_series_keep_every_original_batch_and_all_five_interval_selections() {
    let f = Inputs::new(8, 2, 'b');
    let kinds = [0, 0, 0, 1, 2, 0, 1, 2];
    let selections = [
        S::CandidateMean,
        S::BaselineMean,
        S::PairedImprovement,
        S::AveragePrecision,
        S::ExpectedCalibrationError,
        S::CandidateMean,
        S::AveragePrecision,
        S::ExpectedCalibrationError,
    ];
    let jobs: Vec<_> = (0..256)
        .map(|i| f.work(kinds[i / 32], i % 32, 100 + (i / 32) as u64))
        .collect();
    let originals =
        f.frame.retained_bytes() + f.inputs().iter().map(|i| i.retained_bytes()).sum::<usize>();
    let mut visits = f.visits;
    let mut collectors = 0;
    let mut make = |i: usize| {
        let result = ValidationIntervalAccumulator::new(
            &f.frame,
            jobs[i * 32].input,
            ValidationIntervalSpec {
                confidence_level: "0.95",
                seed: jobs[i * 32].seed,
                selection: selections[i],
            },
            visits,
            originals + collectors,
            &ok,
        )
        .unwrap();
        visits = result.reference_visits();
        collectors += result.retained_bytes();
        result
    };
    let mut direct: Vec<_> = (0..8).map(&mut make).collect();
    let mut projected: Vec<_> = (0..8).map(&mut make).collect();
    let packet = prepare_expanded_validation_resampling_packet(
        &jobs,
        visits,
        f.others(&jobs) + collectors,
        &ok,
    )
    .unwrap();
    let held = originals + collectors + packet.retained_bytes();
    assert_eq!(packet.batches(), 256);
    assert_eq!(packet.pages().len(), 64);
    visits = packet.reference_visits();
    for (i, (batch, job)) in packet
        .pages()
        .iter()
        .flat_map(|p| p.batches())
        .zip(&jobs)
        .enumerate()
    {
        let a = &mut projected[i / 32];
        a.accept_projected_batch(batch.interval_evidence(), visits, held, &ok)
            .unwrap();
        visits = a.reference_visits();
        let original = prepare_validation_resampling_batch(
            job.groups,
            job.input,
            job.seed,
            job.batch_index,
            visits,
            held,
            &ok,
        )
        .unwrap();
        assert_eq!(batch.body().as_bytes(), encoded(&original));
        let b = &mut direct[i / 32];
        b.accept_batch(&original, original.reference_visits(), held, &ok)
            .unwrap();
        visits = b.reference_visits();
        assert_eq!(a.prefix_hash(), b.prefix_hash());
    }
    for (i, (a, b)) in direct.iter().zip(&projected).enumerate() {
        let a = a.finish(visits, held, &ok).unwrap();
        let b = b.finish(visits, held + a.retained_bytes(), &ok).unwrap();
        assert_eq!(encoded(&a), encoded(&b), "series {i}");
        assert_eq!(b.observations.len(), 1024);
        assert_eq!(b.batch_hashes.len(), 32);
    }
    assert!(packet.pages().iter().all(|p| p.replicates() == 128));
}

#[test]
fn expanded_batch_and_original_row_limits_are_independent_joint_bounds() {
    let f = Inputs::new(1024, 4, 'c');
    let jobs = work(&f, 1, 256);
    let p = preflight_with_maximum(
        &jobs,
        f.visits,
        f.others(&jobs),
        MAXIMUM_EXPANDED_PACKET_BATCHES,
        &ok,
    )
    .unwrap();
    assert_eq!(p.replicate_rows, MAXIMUM_PACKET_REPLICATE_ROWS);
    assert_eq!(p.scratch, 4 * SCRATCH);
    let over = work(&f, 1, 257);
    assert_eq!(
        prepare_expanded_validation_resampling_packet(&over, f.visits, 0, &ok)
            .unwrap_err()
            .field,
        "validation_packet_batches"
    );
    let larger = Inputs::new(1025, 4, 'd');
    let too_many_rows = work(&larger, 1, 256);
    assert_eq!(
        prepare_expanded_validation_resampling_packet(
            &too_many_rows,
            larger.visits,
            larger.others(&too_many_rows),
            &ok
        )
        .unwrap_err()
        .field,
        "validation_packet_rows"
    );
    assert!(prepare_expanded_validation_resampling_packet(&[], f.visits, 0, &ok).is_err());
    let mut duplicate = jobs.clone();
    duplicate[255] = duplicate[0];
    assert_eq!(
        prepare_expanded_validation_resampling_packet(&duplicate, f.visits, 0, &ok)
            .unwrap_err()
            .field,
        "validation_packet_duplicate_batch"
    );
    assert!(
        prepare_expanded_validation_resampling_packet(
            &jobs,
            f.ranking.reference_visits() - 1,
            0,
            &ok
        )
        .is_err()
    );
}

#[test]
fn expanded_shared_space_visits_and_final_deadline_are_not_reset() {
    let f = Inputs::new(4, 2, 'e');
    let jobs = work(&f, 0, 5);
    let run = |visits, reserved, check: &(dyn Fn() -> Result<()> + Sync)| {
        prepare_expanded_validation_resampling_packet(&jobs, visits, reserved, check)
    };
    let original = content_hash(&(&f.frame, &f.additive)).unwrap();
    let expected = run(f.visits, f.others(&jobs), &ok).unwrap();
    let max = ValidationRules::baseline().maximum_visits;
    let cost = expected.reference_visits() - f.visits;
    assert!(run(max - cost + 1, f.others(&jobs), &ok).is_err());
    let accepted = run(max - cost, f.others(&jobs), &ok).unwrap();
    assert_eq!(accepted.reference_visits(), max);
    assert_eq!(encoded(&accepted), encoded(&expected));
    let (mut good, mut bad) = (0, ValidationRules::baseline().maximum_frozen_bytes);
    while bad - good > 1 {
        let middle = good + (bad - good) / 2;
        if run(f.visits, middle, &ok).is_ok() {
            good = middle;
        } else {
            bad = middle;
        }
    }
    assert_eq!(
        run(f.visits, bad, &ok).unwrap_err().code,
        "capacity_exceeded"
    );
    assert_eq!(
        encoded(&run(f.visits, good, &ok).unwrap()),
        encoded(&expected)
    );
    assert!(run(f.visits, usize::MAX, &ok).is_err());
    let calls = AtomicUsize::new(0);
    run(f.visits, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<(), DomainError>(())
    })
    .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    let error = run(f.visits, 0, &|| {
        if calls.fetch_add(1, Ordering::SeqCst) == last {
            Err(DomainError::new(
                "original_deadline",
                "packet",
                "original registered deadline exhausted",
            ))
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert_eq!(error.code, "original_deadline");
    assert_eq!(content_hash(&(&f.frame, &f.additive)).unwrap(), original);
}

#[test]
fn empty_series_still_keep_all_eight_complete_resampling_sequences() {
    let f = Inputs::new(0, 1, 'f');
    let jobs = work(&f, 0, 256);
    let p = prepare_expanded_validation_resampling_packet(&jobs, f.visits, f.others(&jobs), &ok)
        .unwrap();
    assert_eq!(p.replicate_rows(), 0);
    assert_eq!(
        p.pages().iter().map(|p| p.replicates()).sum::<usize>(),
        8192
    );
    for b in p.pages().iter().flat_map(|p| p.batches()) {
        for s in [S::CandidateMean, S::BaselineMean, S::PairedImprovement] {
            let values = b.interval_evidence().observations(s).unwrap();
            assert_eq!(values.len(), 32);
            assert!(values.iter().all(|v| v.value.is_none()));
        }
    }
}

#[test]
fn expanded_failure_bodies_and_nonfinite_denominators_survive_encoding() {
    let f = Inputs::new(4, 2, 'a');
    let failure = DomainError::new(
        "numerical_failure",
        "original_metric",
        "complete original failure 中文",
    );
    let rows: Vec<_> = (0..4)
        .map(|ordinal| ValidationAdditiveRow {
            ordinal,
            group_index: ordinal / 2,
            candidate: ValidationAdditiveValue::NumericalFailure { error: &failure },
            baseline: Some(ValidationAdditiveValue::PositiveInfinity),
        })
        .collect();
    let input = prepare_validation_additive(
        &f.frame,
        ValidationAdditiveSpec {
            kind: ValidationAdditiveKind::LogLoss,
            applicable: true,
            paired: true,
        },
        &rows,
        f.visits,
        f.others(&[]),
        &ok,
    )
    .unwrap();
    let jobs: Vec<_> = (0..65)
        .map(|i| ValidationResamplingWork {
            groups: &f.frame,
            input: ValidationResamplingInput::Additive(&input),
            seed: 1 + (i / 32) as u64,
            batch_index: i % 32,
        })
        .collect();
    let p = prepare_expanded_validation_resampling_packet(
        &jobs,
        input.reference_visits(),
        f.others(&[]),
        &ok,
    )
    .unwrap();
    let mut count = 0;
    for b in p.pages().iter().flat_map(|p| p.batches()) {
        assert!(b.body().contains("complete original failure 中文"));
        for (selection, status) in [
            (S::CandidateMean, Status::NumericalFailure),
            (S::BaselineMean, Status::PositiveInfinity),
        ] {
            let observations = b.interval_evidence().observations(selection).unwrap();
            assert_eq!(observations.len(), 32);
            assert!(observations.iter().all(|v| v.status == status));
        }
        count += b
            .interval_evidence()
            .observations(S::PairedImprovement)
            .unwrap()
            .len();
    }
    assert_eq!(count, 65 * 32);
}
