//! Slot rules only. Actual source/model/policy/page provenance is verified by shared PG consumers.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
fn ok() -> Result<()> {
    Ok(())
}
fn all(hash: &str) -> Vec<(&str, ValidationComponent)> {
    ValidationComponent::ALL
        .into_iter()
        .map(|c| (hash, c))
        .collect()
}

#[test]
fn full_eight_components_bind_canonically_across_original_sources_and_orderings() {
    let mut actual = all(B);
    actual.extend(all(A));
    for offset in 0..16 {
        actual.rotate_left(offset);
        let result = slots(&[Some(A), None, Some(B)], &actual, &mut 0, &ok).unwrap();
        assert!(result[1].is_none());
        for (source, expected) in [(0, A), (2, B)] {
            for (component, index) in ValidationComponent::ALL
                .into_iter()
                .zip(result[source].unwrap())
            {
                assert_eq!(actual[index], (expected, component));
            }
        }
    }
}

#[test]
fn every_missing_or_duplicate_component_and_cross_source_substitution_is_rejected() {
    for i in 0..8 {
        let mut actual = all(A);
        actual.remove(i);
        assert!(slots(&[Some(A)], &actual, &mut 0, &ok).is_err());
        let mut actual = all(A);
        actual[i] = actual[(i + 1) % 8];
        assert!(slots(&[Some(A)], &actual, &mut 0, &ok).is_err());
        let mut actual = all(A);
        actual[i].0 = B;
        assert!(slots(&[Some(A)], &actual, &mut 0, &ok).is_err());
    }
    let mut actual = all(A);
    actual.extend(all(B));
    assert!(slots(&[Some(A)], &actual, &mut 0, &ok).is_err());
    assert!(slots(&[Some(A), Some(A)], &actual, &mut 0, &ok).is_err());
}

#[test]
fn failed_source_has_no_calibration_rows_and_cannot_borrow_a_published_empty_source() {
    assert_eq!(
        slots(&[None, None], &[], &mut 0, &ok).unwrap(),
        [None, None]
    );
    assert!(slots(&[None], &all(A), &mut 0, &ok).is_err());
    assert!(slots(&[Some(A)], &[], &mut 0, &ok).is_err()); // Published zero still requires eight originals.
    assert!(slots(&[Some("not-a-digest")], &all(A), &mut 0, &ok).is_err());
}

#[test]
fn slot_cancellation_and_visit_capacity_never_return_partial_coverage() {
    let actual = all(A);
    for limit in 0..9 {
        let calls = AtomicUsize::new(0);
        let result = slots(&[Some(A)], &actual, &mut 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == limit {
                Err(conflict("cancelled").into())
            } else {
                Ok(())
            }
        });
        assert!(result.is_err());
    }
    let mut visits = ValidationRules::baseline().maximum_visits - 8;
    assert!(slots(&[Some(A)], &actual, &mut visits, &ok).is_err());
    assert_eq!(visits, ValidationRules::baseline().maximum_visits);
    assert_eq!(actual, all(A));
}
