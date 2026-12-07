use super::*;
use crate::{
    application::{
        error::AppError,
        validation_evaluation_pages::VALIDATION_PAGE_VERSION,
        validation_input_preparation::{PAGE_VERSION, SCAN_VERSION},
    },
    domain::policy::content_hash,
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

fn scan() -> Value {
    let mut b = json!({"version":SCAN_VERSION,"identity":{"protocol":"original","source":0},
        "scan":{"registered":132,"pages":2,"unknown":12},"content_hash":""});
    b["content_hash"] = json!(content_hash(&(SCAN_VERSION, &b["identity"], &b["scan"])).unwrap());
    b
}
fn page() -> Value {
    let mut e = json!({"version":VALIDATION_PAGE_VERSION,"source_hash":"original-source","ordinal":0,
        "input_page_hash":"input","prediction_hash":"prediction","prediction_publication":{"generation":1},
        "rows":[{"price":"0.0000000000000000000000000001","missing":null,"model":"failed"}],"content_hash":""});
    e["content_hash"] = json!(
        content_hash(&(
            VALIDATION_PAGE_VERSION,
            &e["source_hash"],
            &e["ordinal"],
            &e["input_page_hash"],
            &e["prediction_hash"],
            &e["prediction_publication"],
            &e["rows"]
        ))
        .unwrap()
    );
    let mut b = json!({"version":PAGE_VERSION,"identity":{"protocol":"original","source":0},"first_sample":0,"evaluation":e,"content_hash":""});
    b["content_hash"] = json!(
        content_hash(&(
            PAGE_VERSION,
            &b["identity"],
            0usize,
            &b["evaluation"]["content_hash"]
        ))
        .unwrap()
    );
    b
}
fn run(
    b: &Value,
    expected: &str,
    kind: InputDocumentKind,
    reserved: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<usize> {
    let text = serde_json::to_string_pretty(b).unwrap();
    verify_original_input(
        &ValidationStoredInputBody {
            protocol_id: Uuid::from_u128(1),
            source_index: 0,
            content_hash: expected,
            canonical_bytes: serde_json::to_vec(b).unwrap().len(),
            content: &text,
        },
        expected,
        reserved,
        kind,
        check,
    )
}
#[test]
fn original_scan_root_binds_complete_denominators_before_publication() {
    let original = scan();
    let root = original["content_hash"].as_str().unwrap();
    run(&original, root, InputDocumentKind::Scan, 0, &|| Ok(())).unwrap();
    let mut bad = original.clone();
    bad["scan"]["unknown"] = json!(13);
    assert_eq!(
        run(&bad, root, InputDocumentKind::Scan, 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        run(
            &original,
            &"0".repeat(64),
            InputDocumentKind::Scan,
            0,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
    assert_eq!(
        run(&original, root, InputDocumentKind::Page, 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}
#[test]
fn original_page_root_keeps_exact_nested_values_despite_matching_stored_root() {
    let original = page();
    let root = original["content_hash"].as_str().unwrap();
    run(&original, root, InputDocumentKind::Page, 0, &|| Ok(())).unwrap();
    let mut bad = original.clone();
    bad["evaluation"]["rows"][0]["price"] = json!("0.0000000000000000000000000002");
    assert_eq!(bad["content_hash"], original["content_hash"]);
    assert_eq!(
        run(&bad, root, InputDocumentKind::Page, 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let text = serde_json::to_string(&original).unwrap();
    assert_eq!(
        verify_original_input(
            &ValidationStoredInputBody {
                protocol_id: Uuid::from_u128(1),
                source_index: 0,
                content_hash: root,
                canonical_bytes: text.len() + 1,
                content: &text
            },
            root,
            0,
            InputDocumentKind::Page,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
}
#[test]
fn original_input_reports_all_decode_space_and_checks_final_cancellation() {
    let b = page();
    let root = b["content_hash"].as_str().unwrap();
    let n = AtomicUsize::new(0);
    let peak = run(&b, root, InputDocumentKind::Page, 0, &|| {
        n.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    assert_eq!(
        run(
            &b,
            root,
            InputDocumentKind::Page,
            maximum - peak,
            &|| Ok(())
        )
        .unwrap(),
        maximum
    );
    assert_eq!(
        run(
            &b,
            root,
            InputDocumentKind::Page,
            maximum - peak + 1,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    let calls = n.load(Ordering::SeqCst);
    let m = AtomicUsize::new(0);
    assert_eq!(
        run(&b, root, InputDocumentKind::Page, 0, &|| {
            if m.fetch_add(1, Ordering::SeqCst) + 1 == calls {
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
