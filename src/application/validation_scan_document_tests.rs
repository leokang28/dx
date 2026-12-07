use super::*;
use crate::application::{
    error::AppError,
    validation_observation_scope::ValidationObservationKey,
    validation_recorded_ledger::{LedgerContext, LedgerHeader},
};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
fn at(n: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(n, 0).unwrap()
}
fn seal(v: &mut Value, version: &str) {
    v["content_hash"] = json!("");
    v["content_hash"] = json!(crate::domain::policy::content_hash(&(version, &*v)).unwrap());
}
struct Fixture {
    children: ValidationHistoryChildren,
    ledger: ValidationRecordedLedger,
    prior: Option<ValidationRecordedLedger>,
    scan: Value,
}
fn observations() -> Vec<ValidationObservationKey> {
    vec![ValidationObservationKey {
        session_date: "1970-01-01".parse().unwrap(),
        observation_id: "0".repeat(64),
    }]
}
fn ledger(
    v: &mut Value,
    children: &ValidationHistoryChildren,
    cutoff: DateTime<Utc>,
) -> ValidationRecordedLedger {
    use crate::application::validation_holdout_encoding::VALIDATION_HOLDOUT_LEDGER_VERSION as VERSION;
    seal(v, VERSION);
    ValidationRecordedLedger::decode(
        serde_json::to_string(v).unwrap(),
        LedgerContext {
            protocol_id: id(&v["identity"]["protocol_id"]).unwrap(),
            protocol_hash: v["identity"]["protocol_hash"].as_str().unwrap(),
            scope_hash: v["identity"]["scope_hash"].as_str().unwrap(),
            inventory_hash: v["inventory_hash"].as_str().unwrap(),
            observations: &observations(),
            children: children.reservations(),
            checked_through: cutoff,
        },
        LedgerHeader {
            content_hash: v["content_hash"].as_str().unwrap(),
            canonical_bytes: serde_json::to_vec(v).unwrap().len(),
            counts: [
                v["sources"].as_array().unwrap().len(),
                v["uses"].as_array().unwrap().len(),
                children.reservations().len(),
            ],
        },
        0,
        0,
        &|| Ok(()),
    )
    .unwrap()
}
fn fixture(empty: bool) -> Fixture {
    let children = crate::application::validation_history_children::tests::scan_parent();
    let child_rows:Vec<Value>=children.reservations().iter().map(|c|json!({"source_ordinal":c.source_ordinal(),"kind":c.kind(),"intent_key":c.intent_key(),"original_reserved_at":c.reserved_at()})).collect();
    let identity = |parent| json!({"protocol_id":Uuid::from_u128(parent),"protocol_hash":"a".repeat(64),"scope_hash":"c".repeat(64)});
    let facts = |n, kind: &str, used: Option<DateTime<Utc>>, owner: Value| json!({"evidence_hash":format!("{n:064x}"),"shared_observations":0,"original_stage":"test","kind":kind,"used_at":used,"owner":owner});
    let unknown = facts(99, "unknown_use", None, Value::Null);
    let mut old = json!({"version":"m4-validation-exposure-history-v1","identity":identity(33),"inventory_hash":"b".repeat(64),"incomplete_reasons":["old_access_unknown"],"sources":[],"uses":[{"source_index":null,"evidence_unit":null,"reservation_job_id":null,"facts":unknown,"observations":[],"unknown_reason":"old_access_unknown"}],"children":child_rows,"content_hash":""});
    let prior = (!empty).then(|| ledger(&mut old, &children, at(1002)));
    let mut sources = Vec::new();
    if !empty {
        for (i, job, kind, created, publication) in [
            (0, 21, "research_experiment", 1001, Some(1003)),
            (1, 22, "research_comparison", 1001, Some(1004)),
            (2, 33, "research_validation", 1000, None),
        ] {
            sources.push(json!({"source_index":i,"job_id":Uuid::from_u128(job),"job_kind":kind,"request_hash":"d".repeat(64),"build_fingerprint":"e".repeat(64),"registered_at":at(created),"publications":publication.map(|t|vec![json!({"ordinal":0,"generation":1,"committed_at":at(t)})]).unwrap_or_default()}));
        }
    }
    let mut records = Vec::new();
    let mut uses = Vec::new();
    if !empty {
        let origins = [
            json!({"kind":"research","source_index":0,"use_index":0}),
            json!({"kind":"comparison","source_index":0,"use_index":0}),
            json!({"kind":"reservation","source_index":0}),
            json!({"kind":"gap","origin":{"kind":"research_execution_or_read","source_index":0}}),
            json!({"kind":"gap","origin":{"kind":"comparison_execution_or_read","source_index":0}}),
            json!({"kind":"gap","origin":{"kind":"unverified_recorded_use","reservation_index":0,"use_index":0}}),
            json!({"kind":"gap","origin":{"kind":"recorded_incomplete_reason","reservation_index":0,"reason_index":0}}),
        ];
        for (n, origin) in origins.into_iter().enumerate() {
            let flat = [0, 1, 2, 0, 1, 2, 2][n];
            let f = match n {
                0 => facts(n, "visible_label", Some(at(1001)), Value::Null),
                2 => facts(
                    n,
                    "evaluation_reservation",
                    Some(at(1002)),
                    json!({"identity":identity(33),"child_job_id":null}),
                ),
                _ => facts(n, "unknown_use", None, Value::Null),
            };
            let reason = if n == 0 || n == 2 {
                Value::Null
            } else {
                json!("unknown_use_history")
            };
            uses.push(json!({"source_index":flat,"evidence_unit":null,"reservation_job_id":if n==2{json!(Uuid::from_u128(33))}else{Value::Null},"facts":f,"observations":[],"unknown_reason":reason}));
            records.push(json!({"origin":origin,"job_id":sources[flat]["job_id"],"evidence_unit":null,"certainty":if n==0||n==2{"confirmed"}else if n==1{"not_executed"}else if n==3{"possible"}else{"unknown"},"facts":f,"physical_rows":if n<3{json!(2)}else{Value::Null},"label_counts":if n<3{json!([1,0,1])}else{Value::Null},"eligible_rows":null,"scope_rows":null,"used_rows":if n==1{json!(0)}else{Value::Null},"overlap_physical_rows":null,"observations":[],"unknown_reason":reason}));
        }
    }
    if !empty {
        uses[0]["facts"]["shared_observations"] = json!(1);
        uses[0]["observations"] = json!(observations());
        records[0]["facts"]["shared_observations"] = json!(1);
        records[0]["observations"] = json!(observations());
    }
    let mut body = json!({"version":"m4-validation-exposure-history-v1","identity":identity(17),"inventory_hash":"b".repeat(64),"incomplete_reasons":[],"sources":sources,"uses":uses,"children":child_rows,"content_hash":""});
    let original = ledger(&mut body, &children, at(1010));
    let mut relations = Vec::new();
    for parent in if empty { vec![17] } else { vec![33, 17] } {
        for c in children.reservations() {
            let job = if c.kind() == "research_experiment" {
                21
            } else {
                22
            };
            let mut issues = vec![];
            if parent == 17 {
                issues.push("holdout_not_reserved");
            }
            if empty {
                issues.push("not_registered");
            } else if parent == 33 {
                issues.push("before_holdout_reservation");
            }
            relations.push(json!({"protocol_id":Uuid::from_u128(parent),"source_index":c.source_ordinal(),"kind":c.kind(),"intent_key":c.intent_key(),"original_reserved_at":c.reserved_at(),"holdout_reserved_at":if parent==33{json!(at(1002))}else{Value::Null},"job_id":if empty{Value::Null}else{json!(Uuid::from_u128(job))},"registered_at":if empty{Value::Null}else{json!(at(1001))},"first_result_at":if empty{Value::Null}else{json!(at(if job==21{1003}else{1004}))},"issues":issues,"execution_ownership_attested":false}));
        }
    }
    let mut scan = json!({"version":VALIDATION_HOLDOUT_SCAN_VERSION,"producer_version":PRODUCER,"producer_build_fingerprint":"f".repeat(64),"identity":identity(17),"inventory_hash":"b".repeat(64),"ledger_hash":body["content_hash"],"history_hash":"1".repeat(64),"source_history_hash":"2".repeat(64),"snapshot_revision":7,"snapshot_read_at":at(1005),"source_counts":if empty{json!([0,0,0])}else{json!([1,1,1])},"use_counts":if empty{json!([0,0,0,0])}else{json!([1,1,1,4])},"internal_scan_complete":true,"external_access_attested":false,"source_states":if empty{json!([])}else{json!(["queued","failed","running"])},"records":records,"children":children,"child_relations":relations,"prior_ledgers":if empty{json!([])}else{json!([{"source_index":2,"job_id":Uuid::from_u128(33),"content_hash":old["content_hash"]}])},"content_hash":""});
    seal(&mut scan, VALIDATION_HOLDOUT_SCAN_VERSION);
    Fixture {
        children,
        ledger: original,
        prior,
        scan,
    }
}
impl Fixture {
    fn identity(&self) -> ValidationScanDocumentIdentity<'_> {
        ValidationScanDocumentIdentity {
            storage_version: VALIDATION_SCAN_STORAGE_VERSION,
            content_hash: self.scan["content_hash"].as_str().unwrap(),
            canonical_bytes: serde_json::to_vec(&self.scan).unwrap().len(),
            producer_version: if self.scan["version"] == VALIDATION_HOLDOUT_SCAN_V2 {
                VALIDATION_HOLDOUT_PRODUCER_V2
            } else {
                PRODUCER
            },
            producer_build_fingerprint: "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff",
            snapshot_revision: 7,
            snapshot_read_at: at(1005),
            recorded_at: at(1009),
            first_evaluation_at: at(1010),
        }
    }
    fn prefix(&self) -> usize {
        self.ledger
            .reference_visits()
            .max(self.children.reference_visits())
            .max(
                self.prior
                    .as_ref()
                    .map_or(0, ValidationRecordedLedger::reference_visits),
            )
    }
    fn read(
        &self,
        reserved: usize,
        visits: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationScanDocument> {
        self.read_identity(self.identity(), reserved, visits, check)
    }
    fn read_identity(
        &self,
        identity: ValidationScanDocumentIdentity<'_>,
        reserved: usize,
        visits: usize,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationScanDocument> {
        let prior: Vec<_> = self
            .prior
            .iter()
            .map(|ledger| ValidationScanPrior {
                ledger,
                first_evaluation_at: at(1002),
            })
            .collect();
        ValidationScanDocument::decode(
            serde_json::to_string(&self.scan).unwrap(),
            identity,
            ValidationScanDocumentContext {
                ledger: &self.ledger,
                children: &self.children,
                prior: &prior,
            },
            reserved,
            visits,
            check,
        )
    }
}
#[test]
fn full_scan_verification_keeps_one_tree_and_every_original_history_record() {
    let mut f = fixture(false);
    let mut body = f.ledger.content().clone();
    let mut records = Vec::new();
    let mut uses = Vec::new();
    for n in 0..512 {
        let mut record = f.scan["records"][0].clone();
        let mut saved = body["uses"][0].clone();
        record["origin"]["use_index"] = json!(n);
        record["facts"]["evidence_hash"] = json!(format!("{:064x}", n + 1000));
        saved["facts"] = record["facts"].clone();
        records.push(record);
        uses.push(saved);
    }
    records.extend_from_slice(&f.scan["records"].as_array().unwrap()[1..]);
    uses.extend_from_slice(&body["uses"].as_array().unwrap()[1..]);
    body["uses"] = json!(uses);
    f.ledger = ledger(&mut body, &f.children, at(1010));
    f.scan["ledger_hash"] = body["content_hash"].clone();
    f.scan["records"] = json!(records);
    f.scan["use_counts"][0] = json!(512);
    seal(&mut f.scan, VALIDATION_HOLDOUT_SCAN_VERSION);

    let text = serde_json::to_string(&f.scan).unwrap();
    let parsed: Value = serde_json::from_str(&text).unwrap();
    let tree = tree_space(&parsed, &|| Ok(())).unwrap();
    let context = f.ledger.retained_bytes()
        + f.children.retained_bytes()
        + f.prior.as_ref().unwrap().retained_bytes()
        + 128
        + SCRATCH;
    let reserved =
        ValidationRules::baseline().maximum_frozen_bytes - context - 2 * tree - 1024 * 1024;
    let out = f.read(reserved, f.prefix(), &|| Ok(())).unwrap();
    assert_eq!(out.content(), &f.scan);
    assert_eq!(out.content()["records"].as_array().unwrap().len(), 518);
    // Hashing and field checks borrow the tree; no typed/normalized clone survives.
    assert!(out.retained_bytes() <= tree + 2 * text.len() + SCRATCH);
    assert_eq!(
        f.read(
            ValidationRules::baseline().maximum_frozen_bytes - context,
            f.prefix(),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
}
#[test]
fn complete_original_diagnostics_empty_history_and_old_producer_are_retained() {
    for empty in [false, true] {
        let f = fixture(empty);
        let out = f.read(0, f.prefix(), &|| Ok(())).unwrap();
        assert_eq!(out.content(), &f.scan);
        assert_eq!(serde_json::to_value(&out).unwrap(), f.scan);
        assert!(out.retained_bytes() > serde_json::to_vec(&f.scan).unwrap().len());
        assert!(out.reference_visits() > f.prefix());
        assert_ne!(
            out.content()["producer_build_fingerprint"],
            crate::BUILD_FINGERPRINT
        );
        if !empty {
            assert_eq!(out.content()["records"][1]["used_rows"], 0);
            assert!(out.content()["records"][3]["used_rows"].is_null());
        }
    }
}
#[test]
fn exact_original_header_versions_roots_and_clock_order_are_required() {
    let f = fixture(false);
    for n in 0..10 {
        let mut identity = f.identity();
        match n {
            0 => identity.storage_version = "different",
            1 => identity.producer_version = "different",
            2 => identity.producer_build_fingerprint = "e",
            3 => identity.content_hash = "bad",
            4 => identity.canonical_bytes += 1,
            5 => identity.snapshot_revision = -1,
            6 => identity.snapshot_revision = 8,
            7 => identity.snapshot_read_at = at(1006),
            8 => identity.recorded_at = at(1004),
            _ => identity.first_evaluation_at = at(1008),
        }
        assert_eq!(
            f.read_identity(identity, 0, f.prefix(), &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict",
            "{n}"
        );
    }
    let mut f = fixture(false);
    f.scan["snapshot_read_at"] = json!("1970-01-01T08:16:45.000000+08:00");
    seal(&mut f.scan, VALIDATION_HOLDOUT_SCAN_VERSION);
    f.read(0, f.prefix(), &|| Ok(())).unwrap();
}
#[test]
fn same_root_mutation_missing_fields_unknown_fields_and_changed_claims_fail() {
    for n in 0..10 {
        let mut f = fixture(false);
        match n {
            0 => f.scan["source_states"][0] = json!("cancelled"),
            1 => {
                f.scan.as_object_mut().unwrap().remove("history_hash");
            }
            2 => f.scan["extra"] = json!(1),
            3 => f.scan["version"] = json!("future"),
            4 => f.scan["external_access_attested"] = json!(true),
            5 => f.scan["internal_scan_complete"] = json!(false),
            6 => f.scan["ledger_hash"] = json!("b".repeat(64)),
            7 => f.scan["identity"]["scope_hash"] = json!("b".repeat(64)),
            8 => f.scan["history_hash"] = json!("bad"),
            _ => f.scan["children"]["declarations"][0]["source_index_hash"] = json!("f".repeat(64)),
        }
        if n != 0 {
            seal(&mut f.scan, VALIDATION_HOLDOUT_SCAN_VERSION);
        }
        assert_eq!(
            f.read(0, f.prefix(), &|| Ok(())).unwrap_err().code(),
            "context_conflict",
            "{n}"
        );
    }
}
#[test]
fn complete_sections_coordinates_facts_diagnostics_and_nulls_cannot_be_lost() {
    for n in 0..18 {
        let mut f = fixture(false);
        match n {
            0 => f.scan["source_counts"] = json!([0, 2, 1]),
            1 => f.scan["use_counts"] = json!([0, 2, 1, 4]),
            2 => {
                f.scan["records"].as_array_mut().unwrap().pop();
            }
            3 => f.scan["records"][0]["origin"]["use_index"] = json!(1),
            4 => f.scan["records"][0]["origin"]["source_index"] = json!(1),
            5 => f.scan["records"][5]["origin"]["origin"]["use_index"] = json!(1),
            6 => f.scan["records"][6]["origin"]["origin"]["reason_index"] = json!(1),
            7 => f.scan["records"][0]["job_id"] = json!(Uuid::from_u128(99)),
            8 => f.scan["records"][0]["facts"]["evidence_hash"] = json!("a".repeat(64)),
            9 => f.scan["records"][0]["unknown_reason"] = json!("changed"),
            10 => f.scan["records"][0]["physical_rows"] = json!(-1),
            11 => f.scan["records"][0]["label_counts"] = json!([1, null, 1]),
            12 => {
                f.scan["records"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("eligible_rows");
            }
            13 => f.scan["records"][1]["used_rows"] = Value::Null,
            14 => f.scan["records"][3]["certainty"] = json!("confirmed"),
            15 => f.scan["records"][0]["origin"]["extra"] = json!(0),
            16 => f.scan["source_states"][0] = json!("invented"),
            _ => f.scan["records"][0]["observations"][0]["observation_id"] = json!("b".repeat(64)),
        }
        seal(&mut f.scan, VALIDATION_HOLDOUT_SCAN_VERSION);
        assert_eq!(
            f.read(0, f.prefix(), &|| Ok(())).unwrap_err().code(),
            "context_conflict",
            "{n}"
        );
    }
}
#[test]
fn all_prior_bodies_and_their_original_coordinates_are_required() {
    for n in 0..5 {
        let mut f = fixture(false);
        match n {
            0 => f.prior = None,
            1 => f.scan["prior_ledgers"] = json!([]),
            2 => f.scan["prior_ledgers"][0]["content_hash"] = json!("c".repeat(64)),
            3 => f.scan["prior_ledgers"][0]["source_index"] = json!(0),
            _ => f.scan["prior_ledgers"][0]["job_id"] = json!(Uuid::from_u128(17)),
        }
        seal(&mut f.scan, VALIDATION_HOLDOUT_SCAN_VERSION);
        assert_eq!(
            f.read(0, f.prefix(), &|| Ok(())).unwrap_err().code(),
            "context_conflict",
            "{n}"
        );
    }
}
#[test]
fn child_relation_inventory_original_clocks_and_no_authority_are_enforced() {
    for n in 0..11 {
        let mut f = fixture(false);
        match n {
            0 => {
                f.scan["child_relations"].as_array_mut().unwrap().pop();
            }
            1 => f.scan["child_relations"].as_array_mut().unwrap().swap(0, 1),
            2 => f.scan["child_relations"][0]["intent_key"] = json!("different"),
            3 => f.scan["child_relations"][0]["original_reserved_at"] = json!(at(999)),
            4 => f.scan["child_relations"][0]["holdout_reserved_at"] = json!(at(1003)),
            5 => f.scan["child_relations"][0]["first_result_at"] = json!(at(1005)),
            6 => f.scan["child_relations"][0]["issues"] = json!([]),
            7 => {
                f.scan["child_relations"][0]["issues"] =
                    json!(["before_holdout_reservation", "before_holdout_reservation"])
            }
            8 => f.scan["child_relations"][0]["job_id"] = Value::Null,
            9 => f.scan["child_relations"][0]["execution_ownership_attested"] = json!(true),
            _ => f.scan["child_relations"][0]["registered_at"] = json!(at(1006)),
        }
        seal(&mut f.scan, VALIDATION_HOLDOUT_SCAN_VERSION);
        assert_eq!(
            f.read(0, f.prefix(), &|| Ok(())).unwrap_err().code(),
            "context_conflict",
            "{n}"
        );
    }
}
#[test]
fn scan_cutoff_cannot_precede_any_original_source_use_or_child_fact() {
    let mut f = fixture(false);
    f.scan["snapshot_read_at"] = json!(at(1000));
    seal(&mut f.scan, VALIDATION_HOLDOUT_SCAN_VERSION);
    let mut identity = f.identity();
    identity.snapshot_read_at = at(1000);
    assert_eq!(
        f.read_identity(identity, 0, f.prefix(), &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}
#[test]
fn shared_workspace_and_visits_have_exact_boundaries_and_no_prefix_reset() {
    let f = fixture(false);
    let prefix = f.prefix();
    let max = ValidationRules::baseline().maximum_frozen_bytes;
    let (mut low, mut high) = (0, max);
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        match f.read(mid, prefix, &|| Ok(())) {
            Ok(_) => low = mid,
            Err(e) => {
                assert_eq!(e.code(), "capacity_exceeded");
                high = mid - 1;
            }
        }
    }
    f.read(low, prefix, &|| Ok(())).unwrap();
    assert_eq!(
        f.read(low + 1, prefix, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(
        f.read(usize::MAX, prefix, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert!(prefix > 0);
    assert_eq!(
        f.read(0, prefix - 1, &|| Ok(())).unwrap_err().code(),
        "context_conflict"
    );
    let extra = f.read(0, prefix, &|| Ok(())).unwrap().reference_visits() - prefix;
    let max = ValidationRules::baseline().maximum_visits;
    assert_eq!(
        f.read(0, max - extra, &|| Ok(()))
            .unwrap()
            .reference_visits(),
        max
    );
    assert_eq!(
        f.read(0, max - extra + 1, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
}
#[test]
fn cancellation_before_during_and_at_final_check_returns_no_document() {
    let f = fixture(false);
    let count = AtomicUsize::new(0);
    f.read(0, f.prefix(), &|| {
        count.fetch_add(1, Ordering::Relaxed);
        Ok(())
    })
    .unwrap();
    let last = count.load(Ordering::Relaxed);
    for stop in [1, last / 2, last] {
        let seen = AtomicUsize::new(0);
        assert_eq!(
            f.read(
                0,
                f.prefix(),
                &|| if seen.fetch_add(1, Ordering::Relaxed) + 1 >= stop {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            )
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
}

#[test]
fn prior_first_clock_must_belong_to_the_original_scan_window() {
    let f = fixture(false);
    for first in [at(999), at(1006)] {
        let priors = [ValidationScanPrior {
            ledger: f.prior.as_ref().unwrap(),
            first_evaluation_at: first,
        }];
        let e = ValidationScanDocument::decode(
            serde_json::to_string(&f.scan).unwrap(),
            f.identity(),
            ValidationScanDocumentContext {
                ledger: &f.ledger,
                children: &f.children,
                prior: &priors,
            },
            0,
            f.prefix(),
            &|| Ok(()),
        )
        .unwrap_err();
        assert_eq!(e.code(), "context_conflict");
    }
}

#[test]
fn original_child_roots_cannot_be_mixed_with_a_different_valid_ledger() {
    for field in ["protocol_hash", "inventory_hash"] {
        let mut f = fixture(false);
        let mut body = f.ledger.content().clone();
        if field == "protocol_hash" {
            body["identity"][field] = json!("d".repeat(64));
            f.scan["identity"][field] = body["identity"][field].clone();
        } else {
            body[field] = json!("e".repeat(64));
            f.scan[field] = body[field].clone();
        }
        f.ledger = ledger(&mut body, &f.children, at(1010));
        f.scan["ledger_hash"] = body["content_hash"].clone();
        seal(&mut f.scan, VALIDATION_HOLDOUT_SCAN_VERSION);
        assert_eq!(
            f.read(0, f.prefix(), &|| Ok(())).unwrap_err().code(),
            "context_conflict",
            "{field}"
        );
    }
}
#[test]
fn original_childless_parent_clock_is_checked_at_the_exact_scan_boundary() {
    for (registered, valid) in [
        (at(1005), true),
        (at(1005) + chrono::Duration::microseconds(1), false),
    ] {
        let mut f = fixture(false);
        f.children =
            crate::application::validation_history_children::tests::scan_review_parent(registered);
        let mut body = f.ledger.content().clone();
        body["children"] = json!([]);
        f.ledger = ledger(&mut body, &f.children, at(1010));
        f.scan["ledger_hash"] = body["content_hash"].clone();
        f.scan["children"] = serde_json::to_value(&f.children).unwrap();
        f.scan["child_relations"]
            .as_array_mut()
            .unwrap()
            .truncate(2);
        seal(&mut f.scan, VALIDATION_HOLDOUT_SCAN_VERSION);
        assert!(f.children.reservations().is_empty());
        assert_eq!(f.scan["source_counts"], json!([1, 1, 1]));
        let result = f.read(0, f.prefix(), &|| Ok(()));
        if valid {
            result.unwrap();
        } else {
            assert_eq!(result.unwrap_err().code(), "context_conflict");
        }
    }
}

#[path = "validation_scan_reference_tests.rs"]
mod reference_tests;
