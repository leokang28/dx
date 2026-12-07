use super::*;
use crate::application::{error::AppError, validation_preparation_document::root};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn all_original_use_and_gap_coordinates_map_to_the_complete_parent_catalog() {
    use ValidationHistoryGapOrigin as G;
    use ValidationHistoryUseOrigin as O;
    let cases = [
        (
            O::Research {
                source_index: 2,
                use_index: 19,
            },
            2,
        ),
        (
            O::Comparison {
                source_index: 3,
                use_index: 97,
            },
            6,
        ),
        (O::Reservation { source_index: 1 }, 8),
        (
            O::Gap {
                origin: G::ResearchExecutionOrRead { source_index: 1 },
            },
            1,
        ),
        (
            O::Gap {
                origin: G::ComparisonExecutionOrRead { source_index: 2 },
            },
            5,
        ),
        (
            O::Gap {
                origin: G::UnverifiedRecordedUse {
                    reservation_index: 1,
                    use_index: 23,
                },
            },
            8,
        ),
        (
            O::Gap {
                origin: G::RecordedIncompleteReason {
                    reservation_index: 0,
                    reason_index: 15,
                },
            },
            7,
        ),
    ];
    for (origin, expected) in cases {
        assert_eq!(flat_source_index(origin, [3, 4, 2]).unwrap(), expected);
        assert_eq!(
            flat_source_index(origin, [0, 0, 0]).unwrap_err().code(),
            "context_conflict"
        );
    }
    for origin in [
        O::Research {
            source_index: 3,
            use_index: 0,
        },
        O::Comparison {
            source_index: 4,
            use_index: 0,
        },
        O::Reservation { source_index: 2 },
    ] {
        assert!(flat_source_index(origin, [3, 4, 2]).is_err());
    }
    assert_eq!(
        flat_source_index(O::Reservation { source_index: 0 }, [usize::MAX, 1, 1])
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}

fn value() -> Value {
    json!({"version":"synthetic-encoding-v1","content_hash":"","records":[{"unknown_reason":"旧声明\n\"仍未知\"","physical_rows":7,"used_rows":null,"observations":[],"certainty":"unknown"},{"used_rows":0,"physical_rows":7,"certainty":"not_executed"}],"scan_at":"2024-01-01T00:00:00.000001Z"})
}
#[test]
fn canonical_complete_document_keeps_unknown_zero_original_clocks_and_independent_root() {
    let original = value();
    let expected =
        crate::domain::policy::content_hash(&("synthetic-encoding-v1", &original)).unwrap();
    let (text, hash) = seal(&original, "synthetic-encoding-v1", 0, &|| Ok(())).unwrap();
    assert_eq!(hash, expected);
    let mut parsed: Value = serde_json::from_str(&text).unwrap();
    root(&parsed, "synthetic-encoding-v1", &|| Ok(())).unwrap();
    assert_eq!(serde_json::to_string(&parsed).unwrap(), text);
    parsed["content_hash"] = json!("");
    assert_eq!(parsed, original);
    assert_eq!(
        seal(&original, "synthetic-encoding-v1", 131072, &|| Ok(())).unwrap(),
        (text, hash)
    );
}

#[test]
fn canonical_encoding_admits_its_single_tree_without_reserving_unused_verification_clones() {
    let mut original = value();
    original["records"] = json!(vec![original["records"].clone(); 512]);
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let held = tree_space(&original, &|| Ok(())).unwrap();
    // Enough for the actual single tree, parser scratch and fixed output; not for
    // full document verification's three simultaneous trees. No history is omitted.
    let reserved = maximum - 2 * held - SCRATCH;
    let expected =
        crate::domain::policy::content_hash(&("synthetic-encoding-v1", &original)).unwrap();
    let (text, root) = seal(&original, "synthetic-encoding-v1", reserved, &|| Ok(())).unwrap();
    assert_eq!(root, expected);
    let mut actual: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(actual["records"].as_array().unwrap().len(), 512);
    actual["content_hash"] = json!("");
    assert_eq!(actual, original);
}
#[test]
fn missing_nonblank_or_wrong_version_root_is_not_silently_rewritten() {
    for fault in 0..3 {
        let mut v = value();
        match fault {
            0 => {
                v.as_object_mut().unwrap().remove("content_hash");
            }
            1 => v["content_hash"] = json!("a".repeat(64)),
            _ => v["version"] = json!("different"),
        }
        assert_eq!(
            seal(&v, "synthetic-encoding-v1", 0, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}
#[test]
fn write_admission_includes_both_independent_growing_sql_buffers_and_exact_boundary() {
    let max = ValidationRules::baseline().maximum_frozen_bytes;
    assert_eq!(write_space(max - 10000, 2000).unwrap(), max);
    assert_eq!(
        write_space(max - 9999, 2000).unwrap_err().code(),
        "capacity_exceeded"
    );
    for (reserved, output) in [(usize::MAX, 0), (0, usize::MAX)] {
        assert_eq!(
            write_space(reserved, output).unwrap_err().code(),
            "capacity_exceeded"
        );
    }
    for (sources, uses, prior) in [(usize::MAX, 0, 0), (0, usize::MAX, 0), (0, 0, usize::MAX)] {
        assert_eq!(
            temporary_space(sources, uses, prior).unwrap_err().code(),
            "capacity_exceeded"
        );
    }
}
#[test]
fn complete_tree_and_fixed_output_fit_only_with_their_shared_workspace() {
    let mut v = value();
    v["records"][0]["unknown_reason"] = json!("来源".repeat(1024));
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let (mut low, mut high) = (0, maximum);
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        match seal(&v, "synthetic-encoding-v1", middle, &|| Ok(())) {
            Ok(_) => low = middle,
            Err(e) => {
                assert_eq!(e.code(), "capacity_exceeded");
                high = middle - 1;
            }
        }
    }
    let (text, hash) = seal(&v, "synthetic-encoding-v1", low, &|| Ok(())).unwrap();
    assert!(text.capacity() <= text.len());
    assert_eq!(hash.len(), 64);
    assert_eq!(
        seal(&v, "synthetic-encoding-v1", low + 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}
#[test]
fn cancellation_during_decode_hash_or_final_output_never_returns_a_partial_document() {
    let v = value();
    let calls = AtomicUsize::new(0);
    seal(&v, "synthetic-encoding-v1", 0, &|| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok(())
    })
    .unwrap();
    let total = calls.load(Ordering::Relaxed);
    assert!(total > 20);
    for stop in [1, total / 3, total / 2, total - 1, total] {
        let seen = AtomicUsize::new(0);
        let check = || {
            if seen.fetch_add(1, Ordering::Relaxed) + 1 == stop {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        };
        assert_eq!(
            seal(&v, "synthetic-encoding-v1", 0, &check)
                .unwrap_err()
                .code(),
            "work_timeout",
            "at {stop}"
        );
    }
}
