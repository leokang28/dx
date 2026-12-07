//! Exact small-group oracles, independent SHA-256 vectors and original whole-group weights.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
fn groups() -> Vec<ValidationBootstrapGroup> {
    [1, 7, 2]
        .into_iter()
        .enumerate()
        .map(|(i, n)| ValidationBootstrapGroup {
            group_id: format!("{:064x}", i + 1),
            selected_rows: n,
        })
        .collect()
}
fn frame() -> ValidationBootstrapGroups {
    prepare_bootstrap_groups(&"a".repeat(64), &groups(), 0, 0, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap()
}
fn cancelled() -> DomainError {
    DomainError::new("cancelled", "synthetic", "cancelled")
}
fn draw(frame: &ValidationBootstrapGroups, seed: u64, ordinal: usize) -> ValidationBootstrapDraw {
    draw_bootstrap_replicate(frame, seed, ordinal, frame.reference_visits(), 0, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap()
}
#[test]
fn independent_fixed_seed_hash_and_weight_vectors_match_all_bits_and_batch_boundaries() {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../tests/fixtures/validation_bootstrap_reference.json"
    ))
    .unwrap();
    assert_eq!(fixture["synthetic"], true);
    for vector in fixture["vectors"].as_array().unwrap() {
        let f = &fixture["frames"][vector["frame"].as_u64().unwrap() as usize];
        let input: Vec<_> = f["groups"]
            .as_array()
            .unwrap()
            .iter()
            .map(|g| ValidationBootstrapGroup {
                group_id: g["group_id"].as_str().unwrap().into(),
                selected_rows: g["selected_rows"].as_u64().unwrap() as usize,
            })
            .collect();
        let f = prepare_bootstrap_groups(f["scope_hash"].as_str().unwrap(), &input, 0, 0, &|| {
            Ok::<_, DomainError>(())
        })
        .unwrap();
        assert_eq!(
            f.content_hash(),
            fixture["frames"][vector["frame"].as_u64().unwrap() as usize]["content_hash"]
                .as_str()
                .unwrap()
        );
        let result = draw(
            &f,
            u64::from_str_radix(vector["seed"].as_str().unwrap(), 16).unwrap(),
            vector["replicate"].as_u64().unwrap() as usize,
        );
        let wire = serde_json::to_value(result).unwrap();
        for key in [
            "replicate_id",
            "weights",
            "weighted_rows",
            "random_words",
            "charged_visits",
            "content_hash",
        ] {
            assert_eq!(wire[key], vector[key], "{key}: {vector}");
        }
    }
}
#[test]
fn complete_1024_replicates_are_stable_across_input_order_and_batch_execution_order() {
    let original = frame();
    let mut reversed = groups();
    reversed.reverse();
    let restored = prepare_bootstrap_groups(&"a".repeat(64), &reversed, 123, 0, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap();
    assert_eq!(original.content_hash(), restored.content_hash());
    let mut ids = std::collections::BTreeSet::new();
    for ordinal in (0..1024).rev() {
        let left = draw(&original, 0x123456789abcdef0, ordinal);
        let right = draw(&restored, 0x123456789abcdef0, ordinal);
        assert_eq!(left.content_hash(), right.content_hash());
        assert_eq!(left.weights(), right.weights());
        assert_eq!(left.weights().iter().map(|w| *w as usize).sum::<usize>(), 3);
        assert!(ids.insert(left.replicate_id().to_owned()));
    }
    assert_eq!(ids.len(), 1024);
}
#[test]
fn full_u64_rejection_boundary_has_equal_residue_counts_and_preserves_power_of_two() {
    for n in [3usize, 5, 6, 7, 10, 257, 65535, 262143] {
        let domain = 1u128 << 64;
        let limit = domain - domain % n as u128;
        let count = limit / n as u128;
        for residue in 0..n {
            assert_eq!((limit - 1 - residue as u128) / n as u128 + 1, count);
        }
        assert_eq!(uniform_index((limit - 1) as u64, n), Some(n - 1));
        for word in limit..domain {
            assert_eq!(uniform_index(word as u64, n), None);
        }
    }
    assert_eq!(uniform_index(u64::MAX, 3), None);
    assert_eq!(uniform_index(u64::MAX - 1, 3), Some(2));
    for n in [1, 2, 4, 256, 262144] {
        assert_eq!(uniform_index(0, n), Some(0));
        assert_eq!(uniform_index(u64::MAX, n), Some(n - 1));
    }
    assert_eq!(uniform_index(0, 0), None);
}
#[test]
fn rejected_word_uses_next_attempt_and_keeps_the_complete_paired_group_vector() {
    let f = frame();
    let mut calls = vec![];
    let result = draw_using(
        &f,
        1,
        0,
        f.reference_visits(),
        0,
        &|| Ok::<_, DomainError>(()),
        &mut |_, draw, attempt| {
            calls.push((draw, attempt));
            Ok(if draw == 0 && attempt == 0 {
                u64::MAX
            } else {
                draw as u64
            })
        },
    )
    .unwrap();
    assert_eq!(calls, [(0, 0), (0, 1), (1, 0), (2, 0)]);
    assert_eq!(result.weights(), [1, 1, 1]);
    assert_eq!(result.random_words(), 4);
    assert_eq!(result.charged_visits(), 8);
    assert_eq!(result.weighted_rows(), 10);
}
#[test]
fn whole_groups_keep_zero_weights_and_row_weighted_denominator_instead_of_group_mean() {
    let f = frame();
    let result = draw_using(
        &f,
        1,
        0,
        f.reference_visits(),
        0,
        &|| Ok::<_, DomainError>(()),
        &mut |_, draw, _| Ok([0, 0, 2][draw]),
    )
    .unwrap();
    assert_eq!(result.weights(), [2, 0, 1]);
    assert_eq!(result.weighted_rows(), 4);
    // Candidate and baseline consume this identical immutable vector, never fresh per-side draws.
    let candidate = result.weights();
    let baseline = result.weights();
    assert!(std::ptr::eq(candidate, baseline));
}
#[test]
fn actual_empty_frame_and_single_indivisible_group_stay_explicit() {
    let empty =
        prepare_bootstrap_groups(&"a".repeat(64), &[], 0, 0, &|| Ok::<_, DomainError>(())).unwrap();
    let result = draw(&empty, 0, 1023);
    assert_eq!(
        result.status(),
        ValidationBootstrapDrawStatus::NoEligibleGroups
    );
    assert!(result.weights().is_empty());
    assert_eq!(result.weighted_rows(), 0);
    assert_eq!(result.random_words(), 0);
    let single = prepare_bootstrap_groups(&"a".repeat(64), &groups()[1..2], 0, 0, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap();
    for ordinal in [0, 31, 32, 1023] {
        let r = draw(&single, u64::MAX, ordinal);
        assert_eq!(r.status(), ValidationBootstrapDrawStatus::Drawn);
        assert_eq!(r.weights(), [1]);
        assert_eq!(r.weighted_rows(), 7);
    }
}
#[test]
fn invalid_or_duplicate_groups_and_unregistered_replicates_are_rejected() {
    let f = frame();
    let mut duplicate = groups();
    duplicate.push(duplicate[0].clone());
    assert!(
        prepare_bootstrap_groups(&"a".repeat(64), &duplicate, 0, 0, &|| Ok::<_, DomainError>(
            ()
        ))
        .is_err()
    );
    let mut zero = groups();
    zero[0].selected_rows = 0;
    assert!(
        prepare_bootstrap_groups(&"a".repeat(64), &zero, 0, 0, &|| Ok::<_, DomainError>(()))
            .is_err()
    );
    zero[0].selected_rows = usize::MAX;
    assert_eq!(
        prepare_bootstrap_groups(&"a".repeat(64), &zero, 0, 0, &|| Ok::<_, DomainError>(()))
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    assert!(
        prepare_bootstrap_groups("wrong", &groups(), 0, 0, &|| Ok::<_, DomainError>(())).is_err()
    );
    assert!(
        draw_bootstrap_replicate(
            &f,
            0,
            1024,
            f.reference_visits(),
            0,
            &|| Ok::<_, DomainError>(())
        )
        .is_err()
    );
    assert!(draw_bootstrap_replicate(&f, 0, 0, 0, 0, &|| Ok::<_, DomainError>(())).is_err());
    assert_ne!(
        draw(&f, 0, 0).replicate_id(),
        draw(&f, u64::MAX, 0).replicate_id()
    );
}
#[test]
fn shared_visit_boundary_cancellation_and_byte_failure_preserve_inputs() {
    let f = frame();
    let original = content_hash(&f).unwrap();
    let ordinary = draw(&f, 1, 12);
    let max = ValidationRules::baseline().maximum_visits;
    let at_limit = draw_bootstrap_replicate(&f, 1, 12, max - ordinary.charged_visits(), 0, &|| {
        Ok::<_, DomainError>(())
    })
    .unwrap();
    assert_eq!(at_limit.cumulative_visits(), max);
    assert_eq!(at_limit.content_hash(), ordinary.content_hash());
    assert_eq!(
        draw_bootstrap_replicate(&f, 1, 12, max - ordinary.charged_visits() + 1, 0, &|| Ok::<
            _,
            DomainError,
        >(
            ()
        ))
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
    for reserved in [ValidationRules::baseline().maximum_frozen_bytes, usize::MAX] {
        assert_eq!(
            draw_bootstrap_replicate(&f, 1, 12, f.reference_visits(), reserved, &|| Ok::<
                _,
                DomainError,
            >(
                ()
            ))
            .unwrap_err()
            .code,
            "capacity_exceeded"
        );
        assert!(
            prepare_bootstrap_groups(&"a".repeat(64), &groups(), 0, reserved, &|| Ok::<
                _,
                DomainError,
            >(
                ()
            ))
            .is_err()
        );
    }
    let calls = AtomicUsize::new(0);
    draw_bootstrap_replicate(&f, 1, 12, f.reference_visits(), 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<_, DomainError>(())
    })
    .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let at = AtomicUsize::new(0);
        assert_eq!(
            draw_bootstrap_replicate(&f, 1, 12, f.reference_visits(), 0, &|| {
                if at.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(cancelled())
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code,
            "cancelled"
        );
    }
    assert_eq!(content_hash(&f).unwrap(), original);
}
#[test]
fn repeated_rejection_is_bounded_by_the_same_visit_budget() {
    let f = frame();
    let max = ValidationRules::baseline().maximum_visits;
    let mut words = 0;
    let err = draw_using(
        &f,
        0,
        0,
        max - 2,
        0,
        &|| Ok::<_, DomainError>(()),
        &mut |_, _, _| {
            words += 1;
            Ok(u64::MAX)
        },
    )
    .unwrap_err();
    assert_eq!(err.code, "capacity_exceeded");
    assert_eq!(words, 2);
}
