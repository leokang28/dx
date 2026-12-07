use super::*;
use crate::domain::policy::content_hash;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn streaming_hash_matches_independent_canonical_hash_for_full_precision_and_nested_values() {
    for v in [
        json!({"z":"中文\n\"","a":[null,0,18446744073709551615u64,"0.0000000000000000000000000001"]}),
        json!({"content_hash":"original","version":"synthetic-v1","nested":{"z":1,"a":[{},[]]}}),
    ] {
        assert_eq!(hash(&v, &|| Ok(())).unwrap(), content_hash(&v).unwrap());
    }
    let original = json!({"version":"synthetic-v1","content_hash":"original","nested":{"content_hash":"unchanged"}});
    let mut expected = original.clone();
    expected["content_hash"] = json!("");
    assert_eq!(
        hash(&("synthetic-v1", EmptyRoot(&original)), &|| Ok(())).unwrap(),
        content_hash(&("synthetic-v1", &expected)).unwrap()
    );
    assert_eq!(original["content_hash"], "original");
}

#[test]
fn streaming_hash_propagates_mid_document_cancellation() {
    let value = json!({"first":"x".repeat(70000),"second":[0,1,2,3]});
    let calls = AtomicUsize::new(0);
    let error = hash(&value, &|| {
        if calls.fetch_add(1, Ordering::SeqCst) >= 8 {
            Err(super::super::error::AppError::WorkTimeout)
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert_eq!(error.code(), "work_timeout");
    assert_eq!(
        hash(&value, &|| Ok(())).unwrap(),
        content_hash(&value).unwrap()
    );
}

#[test]
fn tree_accounting_includes_string_and_array_spare_capacity_and_rejects_float() {
    let mut s = String::with_capacity(100000);
    s.push('x');
    assert!(tree_space(&Value::String(s), &|| Ok(())).unwrap() >= 100000);
    let mut a = Vec::with_capacity(10000);
    a.push(Value::Null);
    assert!(
        tree_space(&Value::Array(a), &|| Ok(())).unwrap() >= 10000 * std::mem::size_of::<Value>()
    );
    assert!(tree_space(&json!(1.25), &|| Ok(())).is_err());
    assert_eq!(
        space(&[usize::MAX, 1]).unwrap_err().code(),
        "capacity_exceeded"
    );
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    assert_eq!(space(&[maximum - 1, 1]).unwrap(), maximum);
    assert!(space(&[maximum, 1]).is_err());
}

#[test]
fn required_fields_and_nonnegative_integer_values_do_not_accept_null_or_unknown_data() {
    assert!(keys(&json!({"a":1,"b":0}), &["a", "b"]).is_ok());
    assert!(keys(&json!({"a":1,"b":0,"extra":true}), &["a", "b"]).is_err());
    assert!(keys(&json!({"a":1}), &["a", "b"]).is_err());
    for v in [json!(null), json!(-1), json!(1.0), json!("1")] {
        assert!(number(&v).is_err());
    }
    assert_eq!(number(&json!(0)).unwrap(), 0);
}

fn frozen(mode: &str) -> Value {
    serde_json::from_str(match mode {
        "registered_run" => {
            include_str!("../../tests/fixtures/validation-preparation-registered_run-v1.json")
        }
        "retrospective_review" => {
            include_str!("../../tests/fixtures/validation-preparation-retrospective_review-v1.json")
        }
        _ => panic!("unknown synthetic fixture"),
    })
    .unwrap()
}
fn checked(
    value: Value,
    mode: &str,
    reserved: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationPreparationDocument> {
    checked_with(value, mode, reserved, check, |_| {})
}
fn checked_with(
    value: Value,
    mode: &str,
    reserved: usize,
    check: RegistrationSourceCheck<'_>,
    change: impl FnOnce(&mut ValidationPreparationDocumentIdentity<'_>),
) -> Result<ValidationPreparationDocument> {
    let parent = &value["parent"];
    let build = string(&parent["build_fingerprint"])?.to_owned();
    let protocol = string(&parent["protocol_hash"])?.to_owned();
    let plan = string(&parent["content_hash"])?.to_owned();
    let root = string(&value["content_hash"])?.to_owned();
    let mut identity = ValidationPreparationDocumentIdentity {
        storage_version: VALIDATION_PREPARATION_STORAGE_VERSION,
        source_mode: mode,
        content_hash: &root,
        canonical_bytes: size(&value, ValidationRules::baseline().maximum_frozen_bytes)?,
        protocol_hash: &protocol,
        plan_hash: &plan,
        build_fingerprint: &build,
    };
    change(&mut identity);
    ValidationPreparationDocument::decode(
        serde_json::to_string(&value).unwrap(),
        identity,
        reserved,
        check,
    )
}
fn rehash(value: &mut Value) {
    value["content_hash"] = json!("");
    let h = content_hash(&(&value["version"], &*value)).unwrap();
    value["content_hash"] = json!(h);
}
fn rehash_capability(value: &mut Value) {
    let h = content_hash(&(
        "research-capability-inventory-v1",
        &value["history"],
        &value["days"],
        &value["matrix"],
    ))
    .unwrap();
    value["content_hash"] = json!(h);
}
fn field(error: super::super::error::AppError) -> String {
    match error {
        super::super::error::AppError::Domain(e) => e.field,
        other => panic!("unexpected {other}"),
    }
}

#[test]
fn complete_frozen_modes_keep_original_build_full_body_roots_and_model_identifiers() {
    for mode in ["registered_run", "retrospective_review"] {
        let original = frozen(mode);
        let document = checked(original.clone(), mode, 0, &|| Ok(())).unwrap();
        assert_eq!(json(&document).unwrap(), original);
        assert_eq!(document.content(), &original);
        assert_eq!(
            document.parent().build_fingerprint(),
            original["parent"]["build_fingerprint"]
        );
        assert_ne!(
            document.parent().build_fingerprint(),
            crate::BUILD_FINGERPRINT,
            "frozen fixtures precede this reader build"
        );
        assert_eq!(
            document.parent().total_stages(),
            if mode == "registered_run" { 3 } else { 2 }
        );
        assert_eq!(
            document.request().intent_key,
            original["request"]["intent_key"]
        );
        if mode == "retrospective_review" {
            assert_eq!(
                document.content()["sources"][0]["planning"]["directory"]["models"][0]["unit"]["work"]
                    ["baseline"],
                "B0"
            );
        }
    }
}

#[test]
fn storage_identity_must_match_complete_original_not_current_or_claimed_metadata() {
    const OTHER: &str = "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";
    for mode in ["registered_run", "retrospective_review"] {
        for case in 0..7 {
            let result = checked_with(frozen(mode), mode, 0, &|| Ok(()), |i| match case {
                0 => i.storage_version = "unknown",
                1 => i.source_mode = "unknown",
                2 => i.content_hash = OTHER,
                3 => i.canonical_bytes += 1,
                4 => i.protocol_hash = OTHER,
                5 => i.plan_hash = OTHER,
                6 => i.build_fingerprint = OTHER,
                _ => unreachable!(),
            });
            assert!(result.is_err(), "{mode} identity case {case}");
        }
        let mut value = frozen(mode);
        value["sources"][0]["capabilities"]["matrix"]["research_eligible"] = json!(true);
        assert_eq!(
            field(checked(value, mode, 0, &|| Ok(())).unwrap_err()),
            "validation_preparation_document_nested_root"
        );
    }
}

#[test]
fn registered_complete_order_namespace_counts_and_shape_are_checked_beyond_the_outer_hash() {
    for case in 0..6 {
        let mut value = frozen("registered_run");
        let expected = match case {
            0 => {
                value["sources"].as_array_mut().unwrap().pop();
                "sources"
            }
            1 => {
                value["sources"][0]["source_index"] = json!(1);
                "source_anchor"
            }
            2 => {
                value["sources"][0]["selection_hash"] =
                    value["parent"]["stages"][0]["work"]["selection_hash"].clone();
                "selection_hash"
            }
            3 => {
                value["observed_physical_candidates"] = json!(999);
                "population"
            }
            4 => {
                value["sources"][0]["candidates"]
                    .as_object_mut()
                    .unwrap()
                    .remove("registered_samples");
                "shape"
            }
            5 => {
                value["extra"] = json!(true);
                "fields"
            }
            _ => unreachable!(),
        };
        rehash(&mut value);
        assert_eq!(
            field(checked(value, "registered_run", 0, &|| Ok(())).unwrap_err()),
            format!("validation_preparation_document_{expected}"),
            "case {case}"
        );
    }
}

#[test]
fn original_capability_day_and_matrix_cannot_be_replaced_by_consistently_rehashed_claims() {
    for case in 0..2 {
        let mut value = frozen("registered_run");
        let caps = &mut value["sources"][0]["capabilities"];
        if case == 0 {
            caps["days"][0]["counts"]["current_prices"] = json!(999);
        } else {
            caps["matrix"]["research_eligible"] = json!(true);
        }
        rehash_capability(caps);
        rehash(&mut value);
        let expected = if case == 0 {
            "validation_preparation_document_capability_day"
        } else {
            "validation_preparation_document_capability_matrix"
        };
        assert_eq!(
            field(checked(value, "registered_run", 0, &|| Ok(())).unwrap_err()),
            expected
        );
    }
}

#[test]
fn retrospective_full_publication_parameters_diagnostics_and_inventory_cannot_be_omitted() {
    for case in 0..7 {
        let mut value = frozen("retrospective_review");
        let planning = &mut value["sources"][0]["planning"];
        let expected = match case {
            0 => {
                planning["directory"]["models"]
                    .as_array_mut()
                    .unwrap()
                    .pop();
                "publications"
            }
            1 => {
                planning["directory"]["models"]
                    .as_array_mut()
                    .unwrap()
                    .swap(0, 1);
                "models"
            }
            2 => {
                assert!(
                    !planning["directory"]["pages"]
                        .as_array()
                        .unwrap()
                        .is_empty()
                );
                planning["directory"]["pages"].as_array_mut().unwrap().pop();
                "publications"
            }
            3 => {
                planning["original"]["source_index_hash"] = json!("f".repeat(64));
                "original_context"
            }
            4 => "diagnostics",
            5 => "coverage",
            6 => "inventory_root",
            _ => unreachable!(),
        };
        rehash(planning);
        match case {
            4 => value["scenarios"][0]["assessment"] = json!("no_alternative_selected"),
            5 => value["coverage"]["logical"]["total_samples"] = json!(0),
            6 => value["planning_inventory_hash"] = json!("f".repeat(64)),
            _ => {}
        }
        rehash(&mut value);
        assert_eq!(
            field(checked(value, "retrospective_review", 0, &|| Ok(())).unwrap_err()),
            format!("validation_preparation_document_{expected}"),
            "case {case}"
        );
    }
}

#[test]
fn whole_document_retains_joint_capacity_and_early_middle_final_cancellation() {
    let mode = "retrospective_review";
    assert_eq!(
        checked(frozen(mode), mode, usize::MAX, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let calls = AtomicUsize::new(0);
    checked(frozen(mode), mode, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let total = calls.load(Ordering::SeqCst);
    for stop in [0, total / 2, total - 1] {
        let calls = AtomicUsize::new(0);
        assert_eq!(
            checked(frozen(mode), mode, 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(super::super::error::AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
    let mut deep = Value::Null;
    for _ in 0..130 {
        deep = json!([deep]);
    }
    assert_eq!(
        tree_space(&deep, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
}

fn rehash_inventory(value: &mut Value) {
    let inventory = json!({
        "version":"m4-validation-planning-inventory-v1","content_hash":"",
        "parent":value["parent"],"manifest_hash":content_hash(&value["request"]["manifest"]).unwrap(),
        "sources":value["sources"].as_array().unwrap().iter().map(|s|json!({"kind":"published","source":s["planning"]})).collect::<Vec<_>>(),
        "coverage":value["coverage"],
    });
    value["planning_inventory_hash"] =
        json!(content_hash(&("m4-validation-planning-inventory-v1", inventory)).unwrap());
    rehash(value);
}

#[test]
fn publication_documents_require_full_typed_rows_even_when_all_claimed_roots_are_recomputed() {
    for case in 0..6 {
        let mut value = frozen("retrospective_review");
        let p = &mut value["sources"][0]["planning"];
        match case {
            0 => {
                p["original_counts"]
                    .as_object_mut()
                    .unwrap()
                    .remove("stages");
            }
            1 => {
                p["directory"]["models"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("available_at");
            }
            2 => {
                p["directory"]["models"][0]["unit"]
                    .as_object_mut()
                    .unwrap()
                    .remove("content_hash");
            }
            3 => {
                p["directory"]["pages"][0]["input"]
                    .as_object_mut()
                    .unwrap()
                    .remove("content_hash");
            }
            4 => {
                p["directory"]["summary"]
                    .as_object_mut()
                    .unwrap()
                    .remove("available_at");
            }
            5 => {
                p["days"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("source_material_hashes");
            }
            _ => unreachable!(),
        }
        rehash(p);
        rehash_inventory(&mut value);
        assert_eq!(
            field(checked(value, "retrospective_review", 0, &|| Ok(())).unwrap_err()),
            "validation_preparation_document_shape",
            "case {case}"
        );
    }
}
