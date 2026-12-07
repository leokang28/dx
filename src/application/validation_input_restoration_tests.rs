use super::*;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

fn at(second: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1700000000 + second, 0).unwrap()
}
fn document(samples: usize, pages: usize, complete: bool) -> Value {
    let id = Uuid::from_u128(1);
    let hash = "a".repeat(64);
    let body = |time| json!({"content_hash":hash,"canonical_bytes":123,"text_bytes":234,"recorded_at":at(time)});
    json!({"header":{
        "job_id":id,"source_ordinal":0,"scenario_id":"main","comparison_job_id":id,
        "identity":{"protocol_id":id,"protocol_hash":hash,"parent_plan_hash":hash,"source_index":0,"scenario_id":"main","source_hash":hash,"dependency_hash":hash},
        "comparison_context":{"job_id":id,"read_as_of":at(2),"registered_at":at(1),"build_fingerprint":hash,"business_hash":hash,"header_hash":hash,"rule_hash":hash,"through_units":1,"view_hash":hash},
        "registered_samples":samples,"expected_pages":samples.div_ceil(128),"recorded_at":at(3)},
        "pages":(0..pages).map(|ordinal|json!({"comparison_job_id":id,"ordinal":ordinal,"first_sample":128*ordinal,"sample_count":(samples-128*ordinal).min(128),"body":body(4)})).collect::<Vec<_>>(),
        "scan":complete.then(||body(5))})
}
fn read(
    value: &Value,
    reserved: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<StoredInputInventory> {
    StoredInputInventory::decode(
        &value.to_string(),
        Uuid::from_u128(1),
        0,
        at(6),
        reserved,
        check,
    )
}
fn reject(value: Value) {
    assert_eq!(
        read(&value, 0, &|| Ok(())).unwrap_err().code(),
        "context_conflict"
    );
}

#[test]
fn full_partial_and_zero_inventory_keep_absent_completion_explicit() {
    for samples in [0usize, 1, 128, 129, 65536] {
        let pages = samples.div_ceil(128);
        for (saved, complete) in [(0, false), (pages, false), (pages, true)] {
            let actual = read(&document(samples, saved, complete), 0, &|| Ok(())).unwrap();
            assert_eq!(actual.header.registered_samples, samples);
            assert_eq!(actual.pages.len(), saved);
            assert_eq!(actual.scan.is_some(), complete);
        }
        if pages > 0 {
            reject(document(samples, pages - 1, true));
        }
    }
}
#[test]
fn every_prefix_coordinate_and_count_is_checked_before_original_reads() {
    let good = document(129, 2, true);
    for (pointer, value) in [
        ("/header/job_id", json!(Uuid::nil())),
        ("/header/source_ordinal", json!(1)),
        ("/header/comparison_job_id", json!(Uuid::nil())),
        ("/header/expected_pages", json!(1)),
        ("/header/registered_samples", json!(65537)),
        ("/pages/1/ordinal", json!(0)),
        ("/pages/1/first_sample", json!(127)),
        ("/pages/1/sample_count", json!(128)),
        ("/pages/1/comparison_job_id", json!(Uuid::nil())),
        ("/pages/1/body/content_hash", json!("G".repeat(64))),
        ("/pages/1/body/canonical_bytes", json!(0)),
        ("/pages/1/body/canonical_bytes", json!(134217729)),
        ("/pages/1/body/text_bytes", json!(268435457)),
        ("/scan/text_bytes", json!(0)),
    ] {
        let mut bad = good.clone();
        *bad.pointer_mut(pointer).unwrap() = value;
        reject(bad);
    }
    let mut bad = good.clone();
    bad["pages"].as_array_mut().unwrap().swap(0, 1);
    reject(bad);
    let mut bad = good.clone();
    bad["pages"].as_array_mut().unwrap().remove(0);
    reject(bad);
    let mut bad = good;
    bad["pages"].as_array_mut().unwrap().push(json!({}));
    reject(bad);
}
#[test]
fn saved_clocks_preserve_original_cutoff_and_monotone_physical_prefix() {
    let good = document(129, 2, true);
    for (path, time) in [
        ("/header/recorded_at", 1),
        ("/header/recorded_at", 7),
        ("/pages/0/body/recorded_at", 2),
        ("/pages/1/body/recorded_at", 3),
        ("/pages/1/body/recorded_at", 7),
        ("/scan/recorded_at", 3),
        ("/scan/recorded_at", 7),
    ] {
        let mut bad = good.clone();
        *bad.pointer_mut(path).unwrap() = json!(at(time));
        reject(bad);
    }
    // Equal physical timestamps are valid; saved facts are later than the original cutoff.
    let mut good = good;
    good["scan"]["recorded_at"] = json!(at(4));
    read(&good, 0, &|| Ok(())).unwrap();
}
#[test]
fn malformed_directory_does_not_drop_unknown_fields_or_coerce_values() {
    for path in [
        "",
        "/header",
        "/header/identity",
        "/header/comparison_context",
        "/pages/0",
        "/pages/0/body",
        "/scan",
    ] {
        let mut bad = document(1, 1, true);
        bad.pointer_mut(path)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("extra".into(), json!(0));
        reject(bad);
    }
    let mut bad = document(1, 1, true);
    bad["header"]["registered_samples"] = json!("1");
    reject(bad);
    let mut bad = document(1, 1, true);
    bad["pages"][0]["ordinal"] = json!(-1);
    reject(bad);
}
#[test]
fn directory_budget_and_cancellation_include_decode_and_final_validation() {
    let value = document(129, 2, true);
    assert_eq!(
        read(
            &value,
            ValidationRules::baseline().maximum_frozen_bytes,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    let count = AtomicUsize::new(0);
    read(&value, 0, &|| {
        count.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let total = count.load(Ordering::SeqCst);
    for stop in [0, total / 2, total - 1] {
        let index = AtomicUsize::new(0);
        assert_eq!(
            read(&value, 0, &|| {
                if index.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(crate::application::error::AppError::WorkTimeout)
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
