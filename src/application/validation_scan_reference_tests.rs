use super::*;

fn current(mut f: Fixture, ledger_body: Value) -> Fixture {
    let mut body = ledger_body;
    f.ledger = ledger(&mut body, &f.children, at(1010));
    f.scan["ledger_hash"] = body["content_hash"].clone();
    seal(&mut f.scan, VALIDATION_HOLDOUT_SCAN_V2);
    f
}
fn fixture_v2(verified: bool) -> Fixture {
    let mut f = fixture(false);
    let mut old = f.prior.as_ref().unwrap().content().clone();
    if verified {
        old["incomplete_reasons"] = json!([]);
    }
    f.prior = Some(ledger(&mut old, &f.children, at(1002)));
    f.scan["prior_ledgers"][0]["content_hash"] = old["content_hash"].clone();
    f.scan["version"] = json!(VALIDATION_HOLDOUT_SCAN_V2);
    f.scan["producer_version"] = json!(VALIDATION_HOLDOUT_PRODUCER_V2);
    f.scan["prior_scans"] = json!([{
        "job_id":Uuid::from_u128(33), "protocol_hash":old["identity"]["protocol_hash"],
        "inventory_hash":old["inventory_hash"],"ledger_hash":old["content_hash"],"first_evaluation_at":at(1002),
        "scan": if verified { json!({"content_hash":"9".repeat(64),"producer_version":PRODUCER,
            "producer_build_fingerprint":"8".repeat(64),"snapshot_revision":6,
            "snapshot_read_at":at(1000),"recorded_at":at(1001)}) } else {Value::Null}
    }]);
    let mut body = f.ledger.content().clone();
    if verified {
        f.scan["records"].as_array_mut().unwrap().truncate(5);
        body["uses"].as_array_mut().unwrap().truncate(5);
        f.scan["use_counts"][3] = json!(2);
    } else {
        for n in [5, 6] {
            f.scan["records"][n]["unknown_reason"] = json!("old_access_unknown");
            body["uses"][n]["unknown_reason"] = json!("old_access_unknown");
        }
        f.scan["records"][6]["facts"]["original_stage"] = Value::Null;
        body["uses"][6]["facts"]["original_stage"] = Value::Null;
    }
    current(f, body)
}

#[test]
fn v2_keeps_all_legacy_claims_or_a_complete_original_scan_reference() {
    for verified in [false, true] {
        let f = fixture_v2(verified);
        let out = f.read(0, f.prefix(), &|| Ok(())).unwrap();
        assert_eq!(out.content(), &f.scan);
        assert_eq!(
            out.content()["records"].as_array().unwrap().len(),
            if verified { 5 } else { 7 }
        );
        assert_eq!(out.content()["prior_scans"][0]["scan"].is_null(), !verified);
        assert_eq!(
            out.content()["records"][2]["facts"]["kind"],
            "evaluation_reservation"
        );
    }
    // Original v1 retains its old diagnostics and does not acquire a v2 reference.
    let old = fixture(false);
    assert_eq!(
        old.read(0, old.prefix(), &|| Ok(())).unwrap().content(),
        &old.scan
    );
}

#[test]
fn v2_requires_exact_complete_reference_identity_and_original_clock_order() {
    for case in 0..14 {
        let mut f = fixture_v2(true);
        match case {
            0 => f.scan["prior_scans"] = json!([]),
            1 => {
                let r = f.scan["prior_scans"][0].clone();
                f.scan["prior_scans"].as_array_mut().unwrap().push(r);
            }
            2 => f.scan["prior_scans"][0]["job_id"] = json!(Uuid::from_u128(17)),
            3..=5 => {
                f.scan["prior_scans"][0]
                    [["protocol_hash", "inventory_hash", "ledger_hash"][case - 3]] =
                    json!("7".repeat(64))
            }
            6 => f.scan["prior_scans"][0]["first_evaluation_at"] = json!(at(1003)),
            7 => f.scan["prior_scans"][0]["scan"]["snapshot_revision"] = json!(7),
            8 => f.scan["prior_scans"][0]["scan"]["snapshot_revision"] = json!(-1),
            9 => f.scan["prior_scans"][0]["scan"]["snapshot_read_at"] = json!(at(1002)),
            10 => f.scan["prior_scans"][0]["scan"]["recorded_at"] = json!(at(1003)),
            11 => f.scan["prior_scans"][0]["scan"]["producer_version"] = json!("future"),
            12 => f.scan["prior_scans"][0]["scan"]["producer_build_fingerprint"] = json!("bad"),
            _ => f.scan["prior_scans"][0]["extra"] = json!(true),
        }
        seal(&mut f.scan, VALIDATION_HOLDOUT_SCAN_V2);
        assert!(f.read(0, f.prefix(), &|| Ok(())).is_err(), "case {case}");
    }
}

#[test]
fn v2_rejects_omitted_duplicate_or_reinterpreted_unknowns_even_with_consistent_roots() {
    for case in 0..5 {
        let mut f = fixture_v2(false);
        let mut body = f.ledger.content().clone();
        match case {
            0 => {
                f.scan["records"].as_array_mut().unwrap().pop();
                body["uses"].as_array_mut().unwrap().pop();
                f.scan["use_counts"][3] = json!(3);
            }
            1 => {
                f.scan["records"][6] = f.scan["records"][5].clone();
                body["uses"][6] = body["uses"][5].clone();
                f.scan["records"][6]["facts"]["evidence_hash"] = json!("3".repeat(64));
                body["uses"][6]["facts"]["evidence_hash"] = json!("3".repeat(64));
            }
            2 => {
                f.scan["records"][5]["facts"]["original_stage"] = json!("train");
                body["uses"][5]["facts"]["original_stage"] = json!("train");
            }
            3 => {
                f.scan["records"][5]["unknown_reason"] = json!("rewritten");
                body["uses"][5]["unknown_reason"] = json!("rewritten");
            }
            _ => {
                f.scan["records"].as_array_mut().unwrap().swap(5, 6);
                body["uses"].as_array_mut().unwrap().swap(5, 6);
            }
        }
        let f = current(f, body);
        assert!(f.read(0, f.prefix(), &|| Ok(())).is_err(), "case {case}");
    }
    let mut f = fixture_v2(true);
    let old = fixture(false);
    let mut body = f.ledger.content().clone();
    f.scan["records"]
        .as_array_mut()
        .unwrap()
        .push(old.scan["records"][5].clone());
    body["uses"]
        .as_array_mut()
        .unwrap()
        .push(old.ledger.content()["uses"][5].clone());
    f.scan["use_counts"][3] = json!(3);
    let f = current(f, body);
    assert!(f.read(0, f.prefix(), &|| Ok(())).is_err());
}

#[test]
fn v2_full_reference_validation_keeps_prefix_budget_and_last_check_cancellation() {
    use crate::application::error::AppError;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let f = fixture_v2(false);
    let calls = AtomicUsize::new(0);
    f.read(0, f.prefix(), &|| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok(())
    })
    .unwrap();
    let total = calls.load(Ordering::Relaxed);
    let seen = AtomicUsize::new(0);
    assert!(matches!(
        f.read(0, f.prefix(), &|| {
            if seen.fetch_add(1, Ordering::Relaxed) + 1 == total {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        }),
        Err(AppError::WorkTimeout)
    ));
    assert_eq!(
        f.read(
            ValidationRules::baseline().maximum_frozen_bytes,
            f.prefix(),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        f.read(0, f.prefix() - 1, &|| Ok(())).unwrap_err().code(),
        "context_conflict"
    );
    assert_eq!(
        f.read(0, f.prefix(), &|| Ok(())).unwrap().content(),
        &f.scan
    );
}
