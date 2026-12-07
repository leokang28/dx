use super::*;
use crate::domain::policy::content_hash;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

fn observations() -> Vec<ValidationObservationKey> {
    ["a", "b"]
        .into_iter()
        .map(|s| ValidationObservationKey {
            session_date: "2024-01-01".parse().unwrap(),
            observation_id: s.repeat(64),
        })
        .collect()
}
fn children() -> Vec<ValidationReservedChild> {
    vec![ValidationReservedChild {
        source_ordinal: 0,
        kind: "research_experiment".into(),
        intent_key: "synthetic-child".into(),
        build_fingerprint: "c".repeat(64),
        reserved_at: "2024-01-01T00:00:00Z".parse().unwrap(),
    }]
}
fn seal(v: &mut Value) {
    v["content_hash"] = json!("");
    v["content_hash"] = json!(content_hash(&(VERSION, &v)).unwrap());
}
fn fixture() -> Value {
    let mut v = json!({"version":VERSION,"identity":{"protocol_id":Uuid::from_u128(1),"protocol_hash":"1".repeat(64),"scope_hash":"2".repeat(64)},"inventory_hash":"3".repeat(64),
        "incomplete_reasons":["synthetic_record_not_actual_use_proof","external_access_unknown"],
        "sources":[{"source_index":0,"job_id":Uuid::from_u128(2),"job_kind":"research_experiment","request_hash":"4".repeat(64),"build_fingerprint":"5".repeat(64),"registered_at":"2024-01-01T00:00:00Z",
            "publications":[{"ordinal":0,"generation":1,"committed_at":"2024-01-01T00:00:01Z"},{"ordinal":1,"generation":2,"committed_at":"2024-01-01T00:00:02Z"}]}],
        "uses":[{"source_index":0,"evidence_unit":1,"reservation_job_id":null,"facts":{"evidence_hash":"6".repeat(64),"shared_observations":2,"original_stage":"test","kind":"published_result","used_at":"2024-01-01T00:00:02Z","owner":null},"observations":observations(),"unknown_reason":null},
            {"source_index":null,"evidence_unit":null,"reservation_job_id":null,"facts":{"evidence_hash":"7".repeat(64),"shared_observations":0,"original_stage":null,"kind":"unknown_use","used_at":null,"owner":null},"observations":[],"unknown_reason":"legacy_access_unknown"}],
        "children":[{"source_ordinal":0,"kind":"research_experiment","intent_key":"synthetic-child","original_reserved_at":"2024-01-01T00:00:00Z"}],"content_hash":""});
    seal(&mut v);
    v
}
fn read(
    v: &Value,
    reserved: usize,
    visits: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationRecordedLedger> {
    let observations = observations();
    let children = children();
    ValidationRecordedLedger::decode(
        serde_json::to_string(v).unwrap(),
        LedgerContext {
            protocol_id: Uuid::from_u128(1),
            protocol_hash: &"1".repeat(64),
            scope_hash: &"2".repeat(64),
            inventory_hash: &"3".repeat(64),
            observations: &observations,
            children: &children,
            checked_through: "2024-01-01T00:00:03Z".parse().unwrap(),
        },
        LedgerHeader {
            content_hash: v["content_hash"].as_str().unwrap(),
            canonical_bytes: serde_json::to_vec(v).unwrap().len(),
            counts: [
                v["sources"].as_array().unwrap().len(),
                v["uses"].as_array().unwrap().len(),
                v["children"].as_array().unwrap().len(),
            ],
        },
        reserved,
        visits,
        check,
    )
}
#[test]
fn original_complete_values_unknowns_and_equivalent_instants_remain_exact() {
    let mut v = fixture();
    v["sources"][0]["publications"][1]["committed_at"] = json!("2024-01-01T08:00:02.000000+08:00");
    v["children"][0]["original_reserved_at"] = json!("2024-01-01T00:00:00.000000Z");
    seal(&mut v);
    let out = read(&v, 0, 17, &|| Ok(())).unwrap();
    assert_eq!(out.content(), &v);
    assert_eq!(serde_json::to_value(&out).unwrap(), v);
    assert!(out.retained_bytes() > serde_json::to_vec(&v).unwrap().len());
    // Empty declared sources/uses do not erase original unknown reasons or child facts.
    v["sources"] = json!([]);
    v["uses"] = json!([]);
    seal(&mut v);
    assert_eq!(read(&v, 0, 0, &|| Ok(())).unwrap().content(), &v);
}
#[test]
fn full_root_and_shape_reject_same_root_mutation_and_unrecognized_fields() {
    for case in 0..4 {
        let mut v = fixture();
        match case {
            0 => v["incomplete_reasons"] = json!(["changed"]),
            1 => v["extra"] = json!(true),
            2 => {
                v["uses"][0]["facts"]
                    .as_object_mut()
                    .unwrap()
                    .remove("used_at");
            }
            _ => v["sources"][0]["extra"] = json!(true),
        }
        if case != 0 {
            seal(&mut v);
        }
        assert_eq!(
            read(&v, 0, 0, &|| Ok(())).unwrap_err().code(),
            "context_conflict",
            "case {case}"
        );
    }
}
#[test]
fn source_identity_order_original_receipts_and_cutoff_cannot_be_rewritten() {
    for case in 0..8 {
        let mut v = fixture();
        match case {
            0 => v["sources"][0]["source_index"] = json!(1),
            1 => {
                let mut s = v["sources"][0].clone();
                s["source_index"] = json!(1);
                v["sources"].as_array_mut().unwrap().push(s);
            }
            2 => v["sources"][0]["publications"]
                .as_array_mut()
                .unwrap()
                .reverse(),
            3 => v["sources"][0]["publications"][0]["generation"] = json!(0),
            4 => v["sources"][0]["registered_at"] = json!("2024-01-01T00:00:04Z"),
            5 => {
                v["sources"][0]["publications"][1]["committed_at"] =
                    json!("2024-01-01T00:00:03.000001Z")
            }
            6 => {
                v["sources"][0]["publications"][0]["committed_at"] =
                    json!("2023-12-31T23:59:59.999999Z")
            }
            _ => v["sources"][0]["job_id"] = json!(Uuid::nil()),
        }
        seal(&mut v);
        assert_eq!(
            read(&v, 0, 0, &|| Ok(())).unwrap_err().code(),
            "context_conflict",
            "case {case}"
        );
    }
}
#[test]
fn use_sources_clocks_receipts_owners_and_unknowns_are_not_interchangeable() {
    for case in 0..10 {
        let mut v = fixture();
        match case {
            0 => v["uses"][0]["source_index"] = json!(1),
            1 => v["uses"][0]["evidence_unit"] = json!(9),
            2 => v["uses"][0]["facts"]["used_at"] = json!("2024-01-01T00:00:02.000001Z"),
            3 => v["uses"][1]["unknown_reason"] = Value::Null,
            4 => v["uses"][0]["facts"]["used_at"] = Value::Null,
            5 => {
                v["uses"][1]["facts"]["evidence_hash"] =
                    v["uses"][0]["facts"]["evidence_hash"].clone()
            }
            6 => v["uses"][0]["evidence_unit"] = Value::Null,
            7 => v["uses"][0]["facts"]["kind"] = json!("evaluation_reservation"),
            8 => {
                v["uses"][0]["facts"]["owner"] =
                    json!({"identity":v["identity"],"child_job_id":Uuid::from_u128(99)})
            }
            _ => v["incomplete_reasons"] = json!([""]),
        }
        seal(&mut v);
        assert_eq!(
            read(&v, 0, 0, &|| Ok(())).unwrap_err().code(),
            "context_conflict",
            "case {case}"
        );
    }
}
#[test]
fn every_original_observation_and_child_coordinate_is_required() {
    for case in 0..7 {
        let mut v = fixture();
        match case {
            0 => v["uses"][0]["observations"]
                .as_array_mut()
                .unwrap()
                .reverse(),
            1 => v["uses"][0]["observations"][1] = v["uses"][0]["observations"][0].clone(),
            2 => v["uses"][0]["observations"][0]["observation_id"] = json!("f".repeat(64)),
            3 => v["uses"][0]["facts"]["shared_observations"] = json!(0),
            4 => v["children"][0]["source_ordinal"] = json!(1),
            5 => v["children"][0]["original_reserved_at"] = json!("2024-01-01T00:00:00.000001Z"),
            _ => v["children"] = json!([]),
        }
        seal(&mut v);
        assert_eq!(
            read(&v, 0, 0, &|| Ok(())).unwrap_err().code(),
            "context_conflict",
            "case {case}"
        );
    }
}
#[test]
fn exact_cumulative_visits_shared_workspace_and_mid_document_cancel() {
    let v = fixture();
    let base = read(&v, 0, 0, &|| Ok(())).unwrap();
    let rules = ValidationRules::baseline();
    let prefix = rules.maximum_visits - base.reference_visits();
    let exact = read(&v, base.retained_bytes(), prefix, &|| Ok(())).unwrap();
    assert_eq!(exact.reference_visits(), rules.maximum_visits);
    assert_eq!(exact.content(), base.content());
    assert_eq!(
        read(&v, 0, prefix + 1, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(
        read(&v, rules.maximum_frozen_bytes, 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let calls = AtomicUsize::new(0);
    assert_eq!(
        read(&v, 0, 0, &|| if calls.fetch_add(1, Ordering::SeqCst) > 10 {
            Err(super::super::error::AppError::WorkTimeout)
        } else {
            Ok(())
        })
        .unwrap_err()
        .code(),
        "work_timeout"
    );
}

#[test]
fn borrowed_ledger_verification_retains_one_tree_without_future_hash_workspaces() {
    let mut v = fixture();
    let original = v["uses"][0].clone();
    let mut uses = vec![original.clone()];
    for n in 1..=128 {
        let mut item = original.clone();
        item["facts"]["evidence_hash"] = json!(format!("{n:064x}"));
        uses.push(item);
    }
    v["uses"] = json!(uses);
    seal(&mut v);
    let baseline = read(&v, 0, 17, &|| Ok(())).unwrap();
    let tree = tree_space(baseline.content(), &|| Ok(())).unwrap();
    let bytes = serde_json::to_vec(&v).unwrap().len();
    // One original tree, all text/parser buffers and both uniqueness indexes fit.
    // A future enclosing canonical tree does not coexist with this borrowed check.
    let available = tree + 8 * bytes + 2 * 65536 + 130 * 128;
    assert!(available < 3 * tree);
    let reserved = ValidationRules::baseline().maximum_frozen_bytes - available;
    let actual = read(&v, reserved, 17, &|| Ok(())).unwrap();
    assert_eq!(actual.content(), &v);
    assert_eq!(actual.reference_visits(), baseline.reference_visits());
    assert_eq!(actual.content()["uses"].as_array().unwrap().len(), 129);
    assert!(actual.retained_bytes() >= tree);
    assert!(actual.retained_bytes() <= tree + 65536);
    // Calling code must still reserve the returned value; it cannot spend the full
    // allowance on unrelated work while the original tree is alive.
    assert_eq!(
        read(
            &v,
            ValidationRules::baseline().maximum_frozen_bytes - tree + 1,
            17,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
}
