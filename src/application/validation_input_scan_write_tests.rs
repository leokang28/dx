use super::*;
use crate::{
    application::{
        validation_evaluation_pages::VALIDATION_PAGE_VERSION,
        validation_input_preparation::PAGE_VERSION,
    },
    domain::policy::content_hash,
};
use serde_json::json;

fn page(ordinal: usize, samples: usize) -> Value {
    let identity =
        json!({"protocol_id":Uuid::from_u128(1),"source_index":0,"source_hash":"a".repeat(64)});
    let rows:Vec<_>=(0..samples).map(|n|json!({"ordinal":ordinal*128+n,"price":"12.3000","models":["missing","negative","unknown"]})).collect();
    let mut e = json!({"version":VALIDATION_PAGE_VERSION,"source_hash":"a".repeat(64),"ordinal":ordinal,"input_page_hash":"b".repeat(64),"prediction_hash":"c".repeat(64),"prediction_publication":{"generation":1},"rows":rows});
    e["content_hash"] = json!(
        content_hash(&(
            VALIDATION_PAGE_VERSION,
            &e["source_hash"],
            ordinal,
            &e["input_page_hash"],
            &e["prediction_hash"],
            &e["prediction_publication"],
            &e["rows"]
        ))
        .unwrap()
    );
    let root = content_hash(&(PAGE_VERSION, &identity, ordinal * 128, &e["content_hash"])).unwrap();
    json!({"version":PAGE_VERSION,"identity":identity,"first_sample":ordinal*128,"evaluation":e,"content_hash":root})
}
fn state(rows: usize) -> ScanPages {
    let chain = initial_evaluation_chain(&"a".repeat(64)).unwrap();
    let mut expected = chain.clone();
    for ordinal in 0..rows.div_ceil(128) {
        expected = extend_evaluation_chain(
            &expected,
            page(ordinal, (rows - ordinal * 128).min(128))["evaluation"]["content_hash"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
    }
    ScanPages {
        protocol: Uuid::from_u128(1),
        source: 0,
        comparison: Uuid::from_u128(2),
        identity: page(0, 1)["identity"].clone(),
        source_hash: "a".repeat(64),
        expected,
        chain,
        pages: rows.div_ceil(128),
        rows,
        next: 0,
        retained: 65536,
    }
}
fn accept(s: &mut ScanPages, body: &Value, check: RegistrationSourceCheck<'_>) -> Result<usize> {
    let text = body.to_string();
    let hash = body["content_hash"].as_str().unwrap();
    let ordinal = body["evaluation"]["ordinal"].as_u64().unwrap() as usize;
    s.accept(
        &ValidationStoredInputPage {
            body: super::super::super::validation_input_document::ValidationStoredInputBody {
                protocol_id: Uuid::from_u128(1),
                source_index: 0,
                content_hash: hash,
                canonical_bytes: text.len(),
                content: &text,
            },
            comparison_job_id: Uuid::from_u128(2),
            ordinal,
            first_sample: ordinal * 128,
            sample_count: body["evaluation"]["rows"].as_array().unwrap().len(),
        },
        0,
        check,
    )
}
#[test]
fn complete_scan_requires_all_original_pages_and_the_original_chain() {
    for rows in [0, 1, 129] {
        let mut s = state(rows);
        for ordinal in 0..s.pages {
            accept(
                &mut s,
                &page(ordinal, (rows - ordinal * 128).min(128)),
                &|| Ok(()),
            )
            .unwrap();
        }
        s.finish(&|| Ok(())).unwrap();
    }
    assert!(state(129).finish(&|| Ok(())).is_err());
    let mut s = state(129);
    assert!(accept(&mut s, &page(1, 1), &|| Ok(())).is_err());
    assert_eq!(s.next, 0);
    accept(&mut s, &page(0, 128), &|| Ok(())).unwrap();
    accept(&mut s, &page(1, 1), &|| Ok(())).unwrap();
    s.expected = "d".repeat(64);
    assert!(s.finish(&|| Ok(())).is_err());
}
#[test]
fn same_root_full_body_damage_and_foreign_identity_do_not_advance_scan() {
    let original = page(0, 1);
    for (path, value) in [
        ("/evaluation/rows/0/price", json!("99.9999")),
        ("/identity/source_index", json!(1)),
        ("/evaluation/source_hash", json!("d".repeat(64))),
        ("/version", json!("x".repeat(PAGE_VERSION.len()))),
    ] {
        let mut s = state(1);
        let mut bad = original.clone();
        *bad.pointer_mut(path).unwrap() = value;
        let chain = s.chain.clone();
        assert!(accept(&mut s, &bad, &|| Ok(())).is_err(), "{path}");
        assert_eq!(s.next, 0);
        assert_eq!(s.chain, chain);
    }
}
#[test]
fn final_cancellation_keeps_original_scan_position_retryable() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let n = AtomicUsize::new(0);
    let body = page(0, 1);
    let mut first = state(1);
    accept(&mut first, &body, &|| {
        n.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let last = n.load(Ordering::SeqCst) - 1;
    n.store(0, Ordering::SeqCst);
    let mut s = state(1);
    let chain = s.chain.clone();
    assert!(
        accept(&mut s, &body, &|| {
            if n.fetch_add(1, Ordering::SeqCst) == last {
                Err(crate::application::error::AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .is_err()
    );
    assert_eq!(s.next, 0);
    assert_eq!(s.chain, chain);
    accept(&mut s, &body, &|| Ok(())).unwrap();
    s.finish(&|| Ok(())).unwrap();
}
