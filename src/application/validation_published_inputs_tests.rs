use super::super::validation_statistics_registration::{
    ValidationStatisticsReceipt, ValidationStatisticsUsage,
};
use super::*;
use serde_json::{Value, json};
fn at(n: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(1700000000 + n, 0).unwrap()
}
fn raw(samples: usize) -> StoredInputInventory {
    let id = Uuid::from_u128(1);
    let hash = "a".repeat(64);
    let body =
        |n| json!({"content_hash":hash,"canonical_bytes":123,"text_bytes":234,"recorded_at":at(n)});
    let text=json!({"header":{"job_id":id,"source_ordinal":0,"scenario_id":"main","comparison_job_id":id,
        "identity":{"protocol_id":id,"protocol_hash":hash,"parent_plan_hash":hash,"source_index":0,"scenario_id":"main","source_hash":hash,"dependency_hash":hash},
        "comparison_context":{"job_id":id,"read_as_of":at(2),"registered_at":at(1),"build_fingerprint":hash,"business_hash":hash,"header_hash":hash,"rule_hash":hash,"through_units":1,"view_hash":hash},
        "registered_samples":samples,"expected_pages":samples.div_ceil(128),"recorded_at":at(3)},
        "pages":(0..samples.div_ceil(128)).map(|ordinal|json!({"comparison_job_id":id,"ordinal":ordinal,"first_sample":128*ordinal,"sample_count":(samples-128*ordinal).min(128),"body":body(4)})).collect::<Vec<_>>(),"scan":body(5)}).to_string();
    StoredInputInventory::decode(&text, id, 0, at(20), 0, &|| Ok(())).unwrap()
}
fn statistics() -> ValidationStatisticsRegistration {
    let usage = ValidationStatisticsUsage {
        source_bytes: 17,
        reference_visits: 19,
        workspace_peak_bytes: 65536,
    };
    ValidationStatisticsRegistration {
        protocol_id: Uuid::from_u128(1),
        content: "original".into(),
        content_hash: "a".repeat(64),
        plan_hash: "b".repeat(64),
        registered_at: at(1),
        recorded_at: at(3),
        read_at: at(20),
        generation: 1,
        sources: 1,
        units: 5,
        initial_usage: usage,
        durable_usage: usage,
        source_bytes: 17,
        visits: 19,
        receipts: (0..4)
            .map(|ordinal| ValidationStatisticsReceipt {
                ordinal,
                unit_hash: "a".repeat(64),
                result_hash: "a".repeat(64),
                generation: 1,
                committed_at: at(7),
                usage,
            })
            .collect(),
    }
}
fn document(pages: usize, scan: bool) -> Value {
    json!({"protocol_id":Uuid::from_u128(1),"source_index":0,"statistics_hash":"a".repeat(64),"plan_hash":"b".repeat(64),
        "source":{"generation":1,"recorded_at":at(6)},
        "pages":(0..pages).map(|ordinal|json!({"ordinal":ordinal,"unit_ordinal":ordinal+1,"unit_hash":"a".repeat(64),"content_hash":"a".repeat(64),"point":{"generation":1,"recorded_at":at(7)}})).collect::<Vec<_>>(),
        "scan":scan.then(||json!({"content_hash":"a".repeat(64),"point":{"generation":1,"recorded_at":at(8)}}))})
}
fn read(value: &Value) -> Result<StoredPublicationInventory> {
    StoredPublicationInventory::decode(&value.to_string(), 0, &|| Ok(()))
}

#[test]
fn continuation_requires_complete_saved_and_published_directories_even_for_zero() {
    for samples in [0, 1, 129] {
        let saved = raw(samples);
        let pages = saved.header.expected_pages;
        let published = read(&document(pages, true)).unwrap();
        let expected = complete_directory_hash(&saved, &published, 0, &|| Ok(())).unwrap();
        for case in 0..5 {
            let mut saved = raw(samples);
            let mut published = read(&document(pages, true)).unwrap();
            match case {
                0 => saved.scan = None,
                1 => published.scan = None,
                2 => published.source = None,
                3 => published.source_index += 1,
                _ => saved.header.job_id = Uuid::from_u128(2),
            }
            let error = complete_directory_hash(&saved, &published, 0, &|| Ok(())).unwrap_err();
            let super::super::error::AppError::Domain(error) = error else {
                panic!("expected complete-directory rejection")
            };
            assert_eq!(error.field, "validation_publication_continuation_directory");
        }
        if pages > 0 {
            let partial = read(&document(pages - 1, true)).unwrap();
            assert!(complete_directory_hash(&saved, &partial, 0, &|| Ok(())).is_err());
        }
        assert_eq!(
            complete_directory_hash(&saved, &published, usize::MAX, &|| Ok(()))
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(
            complete_directory_hash(&saved, &published, 0, &|| Ok(())).unwrap(),
            expected
        );
    }
}

#[test]
fn continuation_binds_original_saved_bodies_and_all_publication_clocks_without_caller_claims() {
    let saved = raw(129);
    let good = document(2, true);
    let expected = complete_directory_hash(&saved, &read(&good).unwrap(), 0, &|| Ok(())).unwrap();
    for (path, value) in [
        ("/statistics_hash", json!("c".repeat(64))),
        ("/plan_hash", json!("c".repeat(64))),
        ("/source/generation", json!(2)),
        ("/source/recorded_at", json!(at(7))),
        ("/pages/1/unit_ordinal", json!(3)),
        ("/pages/1/unit_hash", json!("c".repeat(64))),
        ("/pages/1/content_hash", json!("c".repeat(64))),
        ("/pages/1/point/generation", json!(2)),
        ("/pages/1/point/recorded_at", json!(at(8))),
        ("/scan/content_hash", json!("c".repeat(64))),
        ("/scan/point/generation", json!(2)),
        ("/scan/point/recorded_at", json!(at(9))),
    ] {
        let mut changed = good.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert_ne!(
            complete_directory_hash(&saved, &read(&changed).unwrap(), 0, &|| Ok(())).unwrap(),
            expected,
            "{path} must remain part of the continuation binding"
        );
    }
    for case in 0..3 {
        let mut saved = raw(129);
        match case {
            0 => saved.pages[1].body.content_hash = "c".repeat(64),
            1 => saved.pages[1].body.recorded_at = at(5),
            _ => saved.pages[1].body.text_bytes += 1,
        }
        assert_ne!(
            complete_directory_hash(&saved, &read(&good).unwrap(), 0, &|| Ok(())).unwrap(),
            expected
        );
    }
}
#[test]
fn preparation_complete_does_not_require_or_invent_a_complete_publication() {
    let stats = statistics();
    for samples in [0, 1, 129] {
        let original = raw(samples);
        let pages = original.pages.len();
        for count in 0..=pages {
            for complete in [false, true] {
                let doc = read(&document(count, complete)).unwrap();
                assert_eq!(
                    doc.validate(&stats, &original, &|| Ok(())).is_ok(),
                    !complete || count == pages
                );
            }
        }
        let mut absent = document(0, false);
        absent["source"] = Value::Null;
        let doc = read(&absent).unwrap();
        doc.validate(&stats, &original, &|| Ok(())).unwrap();
        assert!(doc.source.is_none() && doc.pages.is_empty() && doc.scan.is_none());
    }
}
#[test]
fn publication_requires_the_exact_original_plan_page_and_receipt_prefix() {
    let good = document(2, true);
    let stats = statistics();
    let original = raw(129);
    for (path, value) in [
        ("/protocol_id", json!(Uuid::nil())),
        ("/source_index", json!(1)),
        ("/plan_hash", json!("c".repeat(64))),
        ("/statistics_hash", json!("c".repeat(64))),
        ("/source", Value::Null),
        ("/pages/1/ordinal", json!(0)),
        ("/pages/1/unit_ordinal", json!(1)),
        ("/pages/1/unit_ordinal", json!(99)),
        ("/pages/0/unit_hash", json!("c".repeat(64))),
        ("/pages/0/content_hash", json!("c".repeat(64))),
        ("/pages/0/point/generation", json!(2)),
        ("/scan/content_hash", json!("c".repeat(64))),
    ] {
        let mut bad = good.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert_eq!(
            read(&bad)
                .unwrap()
                .validate(&stats, &original, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict",
            "{path}"
        );
    }
    let doc = read(&good).unwrap();
    let mut no_scan = raw(129);
    no_scan.scan = None;
    assert!(doc.validate(&stats, &no_scan, &|| Ok(())).is_err());
}
#[test]
fn publication_times_are_original_monotone_and_bounded_by_the_shared_read_clock() {
    let good = document(2, true);
    let stats = statistics();
    let original = raw(129);
    for (path, time) in [
        ("/source/recorded_at", 2),
        ("/source/recorded_at", 21),
        ("/pages/0/point/recorded_at", 5),
        ("/pages/1/point/recorded_at", 6),
        ("/scan/point/recorded_at", 6),
        ("/scan/point/recorded_at", 21),
    ] {
        let mut bad = good.clone();
        *bad.pointer_mut(path).unwrap() = json!(at(time));
        assert!(
            read(&bad)
                .unwrap()
                .validate(&stats, &original, &|| Ok(()))
                .is_err()
        );
    }
    let mut same = good;
    same["scan"]["point"]["recorded_at"] = json!(at(7));
    read(&same)
        .unwrap()
        .validate(&stats, &original, &|| Ok(()))
        .unwrap();
}
#[test]
fn directory_admission_unknown_fields_and_last_cancellation_are_enforced() {
    let good = document(2, true);
    let mut unknown = good.clone();
    unknown["pages"][0]["ignored"] = json!(true);
    assert!(read(&unknown).is_err());
    assert_eq!(
        StoredPublicationInventory::decode(
            &good.to_string(),
            ValidationRules::baseline().maximum_frozen_bytes,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    let doc = read(&good).unwrap();
    let stats = statistics();
    let original = raw(129);
    let calls = std::sync::atomic::AtomicUsize::new(0);
    doc.validate(&stats, &original, &|| {
        calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let last = calls.load(std::sync::atomic::Ordering::SeqCst) - 1;
    calls.store(0, std::sync::atomic::Ordering::SeqCst);
    assert!(
        doc.validate(&stats, &original, &|| {
            if calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == last {
                Err(super::super::error::AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .is_err()
    );
}
