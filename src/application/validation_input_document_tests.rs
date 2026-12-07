use super::*;
use crate::domain::{error::DomainError, policy::content_hash};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

fn evaluation_root(e: &Value) -> String {
    // Independent original canonical implementation allocates/sorts the complete typed tuple.
    content_hash(&(
        VALIDATION_PAGE_VERSION,
        &e["source_hash"],
        &e["ordinal"],
        &e["input_page_hash"],
        &e["prediction_hash"],
        &e["prediction_publication"],
        &e["rows"],
    ))
    .unwrap()
}
fn actual() -> Value {
    let mut e = json!({"version":VALIDATION_PAGE_VERSION,"source_hash":"source","ordinal":0,"input_page_hash":"input","prediction_hash":"prediction",
        "prediction_publication":{"owner":"original","generation":1},"rows":[{"price":"1.00","known":false,"value":null,"models":["failed","unsupported","available"]}],"content_hash":""});
    e["content_hash"] = json!(evaluation_root(&e));
    let mut page = json!({"version":PAGE_VERSION,"identity":{"id":"original","ordinal":0},"first_sample":0,"evaluation":e,"content_hash":""});
    page["content_hash"] = json!(
        content_hash(&(
            PAGE_VERSION,
            &page["identity"],
            0usize,
            &page["evaluation"]["content_hash"]
        ))
        .unwrap()
    );
    page
}
fn saved<'a>(text: &'a String, root: &'a str, canonical: usize) -> ValidationStoredInputBody<'a> {
    ValidationStoredInputBody {
        protocol_id: Uuid::from_u128(1),
        source_index: 0,
        content_hash: root,
        canonical_bytes: canonical,
        content: text,
    }
}
fn verify_value(text: &String, reserved: usize, check: RegistrationSourceCheck<'_>) -> Result<()> {
    let expected = actual();
    let bytes = serde_json::to_vec(&expected).unwrap().len();
    let root = expected["content_hash"].as_str().unwrap();
    verify(
        &saved(text, root, bytes),
        &expected,
        root,
        2048,
        reserved,
        InputDocumentKind::Page,
        check,
    )
}
#[test]
fn complete_values_allow_jsonb_spacing_and_order_but_preserve_every_original_field() {
    let expected = actual();
    verify_value(
        &serde_json::to_string_pretty(&expected).unwrap(),
        0,
        &|| Ok(()),
    )
    .unwrap();
    for fault in 0..13 {
        let mut damaged = expected.clone();
        let row = &mut damaged["evaluation"]["rows"][0];
        match fault {
            0 => row["price"] = json!("1.01"),
            1 => row["known"] = json!(true),
            2 => {
                row.as_object_mut().unwrap().remove("value");
            }
            3 => row["models"].as_array_mut().unwrap().reverse(),
            4 => {
                row["models"].as_array_mut().unwrap().pop();
            }
            5 => damaged["evaluation"]["prediction_publication"]["generation"] = json!(2),
            6 => damaged["extra"] = json!(null),
            7 => row["price"] = json!("1.0"),
            8 => {
                damaged["evaluation"]["version"] =
                    json!(format!("x{}", &VALIDATION_PAGE_VERSION[1..]))
            }
            9 => damaged["evaluation"]["extra"] = json!(null),
            10 => damaged["identity"]["id"] = json!("replaced"),
            11 => damaged["version"] = json!(format!("x{}", &PAGE_VERSION[1..])),
            _ => {
                row["price"] = json!("1.01");
                damaged["evaluation"]["content_hash"] =
                    json!(evaluation_root(&damaged["evaluation"]));
            }
        }
        assert_eq!(damaged["content_hash"], expected["content_hash"]);
        assert_eq!(
            verify_value(&serde_json::to_string(&damaged).unwrap(), 0, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}
#[test]
fn saved_metadata_cannot_substitute_parent_source_root_or_canonical_bytes() {
    let expected = actual();
    let root = expected["content_hash"].as_str().unwrap();
    let text = serde_json::to_string(&expected).unwrap();
    let mut claimed = saved(&text, root, text.len());
    claimed.check_source(Uuid::from_u128(1), 0).unwrap();
    for (id, index) in [(Uuid::nil(), 0), (Uuid::from_u128(1), 1)] {
        assert_eq!(
            claimed.check_source(id, index).unwrap_err().code(),
            "context_conflict"
        );
    }
    for (hash, extra) in [("wrong-root", 0), (root, 1)] {
        claimed.content_hash = hash;
        claimed.canonical_bytes = text.len() + extra;
        assert_eq!(
            verify(
                &claimed,
                &expected,
                root,
                2048,
                0,
                InputDocumentKind::Page,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "context_conflict"
        );
    }
}
#[test]
fn complete_scan_root_binds_original_counts_chain_identity_and_extra_fields() {
    let mut expected = json!({"version":SCAN_VERSION,"identity":{"source":0},"scan":{"pages":2,"original_counts":{"all":132,"unknown":132},"page_chain_hash":"original","model_rows":924,"components":1056},"content_hash":""});
    expected["content_hash"] =
        json!(content_hash(&(SCAN_VERSION, &expected["identity"], &expected["scan"])).unwrap());
    let root = expected["content_hash"].as_str().unwrap();
    let canonical = serde_json::to_vec(&expected).unwrap().len();
    for fault in 0..8 {
        let mut body = expected.clone();
        match fault {
            0 => {}
            1 => body["scan"]["original_counts"]["all"] = json!(131),
            2 => body["scan"]["components"] = json!(1055),
            3 => body["scan"]["page_chain_hash"] = json!("replaced"),
            4 => body["scan"]["extra"] = json!(null),
            5 => body["identity"]["source"] = json!(1),
            6 => body["version"] = json!(format!("x{}", &SCAN_VERSION[1..])),
            _ => body["extra"] = json!(null),
        }
        let text = serde_json::to_string_pretty(&body).unwrap();
        let result = verify(
            &saved(&text, root, canonical),
            &expected,
            root,
            2048,
            0,
            InputDocumentKind::Scan,
            &|| Ok(()),
        );
        if fault == 0 {
            result.unwrap()
        } else {
            assert_eq!(result.unwrap_err().code(), "context_conflict")
        }
    }
}
#[test]
fn joint_workspace_has_an_exact_boundary_and_never_wraps() {
    let text = serde_json::to_string(&actual()).unwrap();
    let mut low = 0;
    let mut high = ValidationRules::baseline().maximum_frozen_bytes;
    while high - low > 1 {
        let mid = low + (high - low) / 2;
        match verify_value(&text, mid, &|| Ok(())) {
            Ok(()) => low = mid,
            Err(e) => {
                assert_eq!(e.code(), "capacity_exceeded");
                high = mid;
            }
        }
    }
    verify_value(&text, low, &|| Ok(())).unwrap();
    for n in [low + 1, usize::MAX] {
        assert_eq!(
            verify_value(&text, n, &|| Ok(())).unwrap_err().code(),
            "capacity_exceeded"
        );
    }
}
#[test]
fn malformed_non_integer_and_trailing_documents_are_rejected() {
    for text in ["{", "[] trailing", "1.5", "{\"counts\":1e10}", "null"] {
        assert_eq!(
            verify_value(&text.to_owned(), 0, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}
#[test]
fn cancellation_during_decode_hashing_and_after_comparison_is_observed() {
    let text = serde_json::to_string(&actual()).unwrap();
    let calls = AtomicUsize::new(0);
    verify_value(&text, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let total = calls.load(Ordering::SeqCst);
    assert!(total > 20);
    for stop in [1, total / 2, total] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            verify_value(&text, 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) + 1 == stop {
                    Err(DomainError::new("cancelled", "saved_input", "synthetic").into())
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "cancelled"
        );
        assert_eq!(calls.load(Ordering::SeqCst), stop);
    }
}
