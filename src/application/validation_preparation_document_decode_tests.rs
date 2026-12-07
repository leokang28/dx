use super::*;
use crate::domain::validation_rules::ValidationRules;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn preflight_bounds_actual_json_allocations_across_collection_growth_and_escaped_strings() {
    for count in [0, 1, 4, 5, 6, 10, 11, 12, 16, 17, 63, 64, 65, 1025] {
        let values: Vec<_> = (0..count)
            .map(|i| json!({"序号":i,"escaped":"\n\"\\😀","empty":{}}))
            .collect();
        let expected = json!({"array":values,"max":u64::MAX,"min":i64::MIN,"decimal":"0.0000000000000000000000000001"});
        let text = serde_json::to_string(&expected).unwrap();
        let admitted = measure(&text, 1024, &|| Ok(())).unwrap();
        let restored = decode(&text, 1024, &|| Ok(())).unwrap();
        assert_eq!(restored, expected);
        assert_eq!(
            decode_single_tree(&text, 1024, &|| Ok(())).unwrap(),
            expected
        );
        assert!(super::super::tree_space(&restored, &|| Ok(())).unwrap() <= admitted);
    }
    let escaped = String::from(r#"{"\u0061":"\ud83d\ude00\n","a":[],"b":[null,true,false]}"#);
    assert_eq!(
        decode(&escaped, 0, &|| Ok(())).unwrap(),
        json!({"a":[],"b":[null,true,false]})
    );
}

#[test]
fn encoding_admission_counts_one_live_tree_and_preserves_the_full_verification_boundary() {
    let text = serde_json::to_string(&json!({"a":[{},"中文\n\"😀",1,null,false]})).unwrap();
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let held = measure(&text, 0, &|| Ok(())).unwrap();
    let required = text.capacity() + 4 * text.len() + SCRATCH + held;
    let reserved = maximum - required;
    let restored = decode_single_tree(&text, reserved, &|| Ok(())).unwrap();
    assert_eq!(restored, serde_json::from_str::<Value>(&text).unwrap());
    assert!(super::super::tree_space(&restored, &|| Ok(())).unwrap() <= held);
    assert_eq!(
        decode_single_tree(&text, reserved + 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        decode(&text, reserved, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    let mut spare = String::with_capacity(text.len() + 1000);
    spare.push_str(&text);
    assert_eq!(
        decode_single_tree(&spare, reserved, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        decode_single_tree(&text, usize::MAX, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}

#[test]
fn bounded_nested_records_fit_without_charging_oversized_map_nodes() {
    let expected = Value::Array(
        (0..1024)
            .map(|n| {
                json!({
                    "ordinal":n,
                    "evidence_hash":format!("{n:064x}"),
                    "price":"1.0000000000000000000000000001",
                    "used_at":"2026-12-04T08:23:32.707875Z"
                })
            })
            .collect(),
    );
    let text = serde_json::to_string(&expected).unwrap();
    // Fixed allowance from the actual nested-record regression. The original
    // text, parser buffers and one conservatively bounded tree all fit in 3 MiB.
    let allowance = 3 * 1024 * 1024;
    let reserved = ValidationRules::baseline().maximum_frozen_bytes - allowance;
    let restored = decode_single_tree(&text, reserved, &|| Ok(())).unwrap();
    assert_eq!(restored, expected);
    let held = super::super::tree_space(&restored, &|| Ok(())).unwrap();
    assert!(text.capacity() + 4 * text.len() + SCRATCH + held <= allowance);
    // Three-tree typed normalization still has to account for all three trees.
    assert_eq!(
        decode(&text, reserved, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
}

#[test]
fn joint_budget_is_admitted_before_tree_allocation_and_counts_owned_text_capacity() {
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let text = String::from(r#"{"a":[{},"中文",1]}"#);
    let held = measure(&text, 0, &|| Ok(())).unwrap();
    let required = text.capacity() + 4 * text.len() + SCRATCH + 3 * held;
    assert_eq!(
        measure(&text, maximum - required, &|| Ok(())).unwrap(),
        held
    );
    assert_eq!(
        measure(&text, maximum - required + 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let dense = format!(
        "[{}]",
        std::iter::repeat_n("{}", 25000)
            .collect::<Vec<_>>()
            .join(",")
    );
    assert!(dense.len() < 100000);
    // Preserve the original 25,000-object case: it fits with the measured node bound.
    let restored = decode(&dense, 0, &|| Ok(())).unwrap();
    assert_eq!(restored.as_array().unwrap().len(), 25000);
    assert!(restored.as_array().unwrap().iter().all(|v| v == &json!({})));
    drop(restored);
    let larger = format!(
        "[{}]",
        std::iter::repeat_n("{}", 50000)
            .collect::<Vec<_>>()
            .join(",")
    );
    assert!(larger.len() < 200000);
    // A genuinely over-budget tree is still refused in the measurement pass.
    assert_eq!(
        measure(&larger, 0, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    let mut spare = String::with_capacity(1000000);
    spare.push_str("null");
    assert_eq!(
        measure(&spare, maximum - 1000000, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        measure(&text, usize::MAX, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
}

#[test]
fn preflight_rejects_inexact_numbers_malformed_trailing_and_excessive_depth() {
    for text in [
        "1.25",
        "1e0",
        "18446744073709551616",
        "[1,]",
        "{} []",
        "\"\\ud800\"",
        "{",
    ] {
        assert!(measure(&text.to_string(), 0, &|| Ok(())).is_err(), "{text}");
        assert!(
            decode_single_tree(&text.to_string(), 0, &|| Ok(())).is_err(),
            "{text}"
        );
    }
    let deep = format!("{}null{}", "[".repeat(130), "]".repeat(130));
    assert!(measure(&deep, 0, &|| Ok(())).is_err());
    assert!(decode_single_tree(&deep, 0, &|| Ok(())).is_err());
}

#[test]
fn preflight_preserves_original_cancellation_at_start_middle_and_end() {
    let text = serde_json::to_string(&json!({"a":[{"b":"x"}, {"c":[1,2,3]}]})).unwrap();
    let calls = AtomicUsize::new(0);
    measure(&text, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let total = calls.load(Ordering::SeqCst);
    for stop in [0, total / 2, total - 1] {
        let calls = AtomicUsize::new(0);
        assert_eq!(
            measure(&text, 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "work_timeout"
        );
        let calls = AtomicUsize::new(0);
        assert_eq!(
            decode_single_tree(&text, 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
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
}
