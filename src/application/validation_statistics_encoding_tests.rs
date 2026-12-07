//! Storage corruption and resource boundaries; actual binding uses the existing original PG flow.
use super::*;
use crate::application::error::AppError;
use serde_json::{Value, json};

fn body() -> Value {
    json!({"version":VALIDATION_STATISTICS_STORAGE_VERSION,
        "inventory":{"parent":{"stages":["main","statistics"],"build":"old"},
            "sources":[{"kind":"published","rows":0},{"kind":"failed","reason":"cancelled","rows":null}],
            "physical":{"published":0,"total":null}},
        "catalog":{"request":{"seed":7},"scopes":["main","threshold","unselected"],"products":[0,1,2]},
        "strata":{"sources":[{"unknown":2}],"scopes":[{"total":null,"buckets":[0,0,2]}]},
        "plan":{"version":"m4-validation-work-plan-v2","coordination_units_upper_bound":5,
            "contents":{"units":[{"ordinal":0,"kind":"failed_source"},{"ordinal":1,"kind":"summary"}],
                "product_units":[[0],[1],[1]]},"content_hash":"a".repeat(64)}})
}
fn verify(
    text: &String,
    hash: &str,
    bytes: usize,
    held: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<()> {
    verify_body(
        &ValidationStoredStatisticsBody {
            content: text,
            content_hash: hash,
            canonical_bytes: bytes,
        },
        hash,
        bytes,
        held,
        check,
    )
}

#[test]
fn complete_body_keeps_failed_unknown_zero_all_units_and_jsonb_representation() {
    let original = body();
    let (text, root) = encode_body(&original, 0, &|| Ok(())).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), original);
    assert_eq!(text.len(), text.capacity());
    let pretty = serde_json::to_string_pretty(&original).unwrap();
    verify(&pretty, &root, text.len(), 0, &|| Ok(())).unwrap();
    assert_eq!(
        root,
        crate::domain::policy::content_hash(&(VALIDATION_STATISTICS_STORAGE_VERSION, &original))
            .unwrap()
    );
    assert_eq!(
        encode_body(&original, 512, &|| Ok(())).unwrap(),
        (text, root)
    );
}

#[test]
fn unchanged_root_and_length_cannot_hide_changes_to_any_original_section() {
    let original = body();
    let (text, root) = encode_body(&original, 0, &|| Ok(())).unwrap();
    for (pointer, value) in [
        ("/version", json!("m4-validation-statistics-storage-v2")),
        ("/inventory/parent/build", json!("new")),
        ("/inventory/sources/0/rows", json!(1)),
        ("/catalog/request/seed", json!(8)),
        ("/strata/scopes/0/buckets/2", json!(3)),
        ("/plan/coordination_units_upper_bound", json!(6)),
        ("/plan/contents/units/1/ordinal", json!(0)),
        ("/plan/contents/product_units/0/0", json!(1)),
        ("/plan/content_hash", json!("b".repeat(64))),
    ] {
        let mut bad = original.clone();
        *bad.pointer_mut(pointer).unwrap() = value;
        let damaged = bad.to_string();
        assert_eq!(damaged.len(), text.len(), "{pointer}");
        assert_eq!(
            verify(&damaged, &root, text.len(), 0, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}

#[test]
fn complete_lists_unknown_fields_and_recomputed_claims_cannot_replace_actual_data() {
    let original = body();
    let (text, root) = encode_body(&original, 0, &|| Ok(())).unwrap();
    for pointer in [
        "/inventory/sources",
        "/catalog/products",
        "/catalog/scopes",
        "/strata/scopes",
        "/plan/contents/units",
        "/plan/contents/product_units",
    ] {
        let mut bad = original.clone();
        bad.pointer_mut(pointer)
            .unwrap()
            .as_array_mut()
            .unwrap()
            .pop();
        let (damaged, claimed) = encode_body(&bad, 0, &|| Ok(())).unwrap();
        assert_eq!(
            verify(&damaged, &root, text.len(), 0, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        let saved = ValidationStoredStatisticsBody {
            content: &damaged,
            content_hash: &claimed,
            canonical_bytes: damaged.len(),
        };
        assert_eq!(
            verify_body(&saved, &root, text.len(), 0, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    let mut extra = original;
    extra["unexpected"] = json!(true);
    assert!(verify(&extra.to_string(), &root, text.len(), 0, &|| Ok(())).is_err());
    for malformed in ["{", "null", "{\"x\":1,\"x\":2}"] {
        assert_eq!(
            verify(&malformed.to_owned(), &root, text.len(), 0, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}

#[test]
fn shared_space_limit_admits_exact_boundary_without_growing_or_dropping_body() {
    let original = body();
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let expected = encode_body(&original, 0, &|| Ok(())).unwrap();
    let (mut low, mut high) = (0, maximum);
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        match encode_body(&original, mid, &|| Ok(())) {
            Ok(got) => {
                assert_eq!(got, expected);
                low = mid;
            }
            Err(e) => {
                assert_eq!(e.code(), "capacity_exceeded");
                high = mid;
            }
        }
    }
    assert_eq!(encode_body(&original, low, &|| Ok(())).unwrap(), expected);
    assert_eq!(
        encode_body(&original, high, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(
        verify(&expected.0, &expected.1, expected.0.len(), maximum, &|| Ok(
            ()
        ))
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
}

#[test]
fn cancellation_during_encoding_hashing_and_last_check_returns_no_result() {
    let original = body();
    let expected = encode_body(&original, 0, &|| Ok(())).unwrap();
    for saved in [false, true] {
        let run = |check: RegistrationSourceCheck<'_>| {
            if saved {
                verify(&expected.0, &expected.1, expected.0.len(), 0, check)
            } else {
                encode_body(&original, 0, check).map(|_| ())
            }
        };
        let calls = AtomicUsize::new(0);
        run(&|| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok(())
        })
        .unwrap();
        let total = calls.load(Ordering::Relaxed);
        for stop in [0, total / 2, total - 1] {
            calls.store(0, Ordering::Relaxed);
            assert_eq!(
                run(&|| {
                    if calls.fetch_add(1, Ordering::Relaxed) == stop {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err()
                .code(),
                "work_timeout"
            );
        }
        run(&|| Ok(())).unwrap();
    }
    assert_eq!(original, body());
}

#[test]
fn cumulative_visits_cannot_reset_or_wrap_and_failure_does_not_grant_an_extra_visit() {
    let maximum = ValidationRules::baseline().maximum_visits;
    assert_eq!(
        Meter::new(4, 5, &|| Ok(())).err().unwrap().code(),
        "context_conflict"
    );
    let meter = Meter::new(maximum - 1, 5, &|| Ok(())).unwrap();
    assert_eq!(meter.visits(), maximum);
    assert_eq!(meter.tick().unwrap_err().code(), "capacity_exceeded");
    assert_eq!(meter.visits(), maximum);
    assert_eq!(
        Meter::new(usize::MAX, 0, &|| Ok(())).err().unwrap().code(),
        "capacity_exceeded"
    );
}
