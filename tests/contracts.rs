use dx::domain::{record::*, time::*};
use serde_json::json;

pub fn news_fixture() -> NormalizedRecord {
    serde_json::from_value(json!({
        "schema_version":"normalized-0.1", "source":"TEST.news", "logical_fact_id":"TEST.article.1",
        "source_revision_key":"1", "source_order":1, "source_order_evidence":"TEST.fixture",
        "parser_version":"test-v1", "operation":"upsert", "retraction_reason":null,
        "times": {
            "version_published_at":{"status":"trusted","at":"2026-01-05T01:00:00Z","evidence":"TEST.fixture"},
            "version_first_seen_at":{"status":"missing","reason":"not provided"},
            "ingested_at":"2026-01-05T01:01:00Z"
        },
        "raw_payload":{"media_type":"text/plain", "text":"synthetic original article"},
        "provenance_kind":"synthetic", "fact_kind":"news",
        "payload":{"title":"synthetic test", "body":"revision one", "title_only":false,
            "body_version_id":"TEST.body.1", "backfilled":false,"url":null,"url_missing_reason":"fixture",
            "original_published_at":{"status":"missing","reason":"not provided"},
            "event_time":{"status":"missing","reason":"not provided"}}
    })).unwrap()
}

#[test]
fn normalized_contract_preserves_evidence_and_missing_states() {
    let record = news_fixture();
    record.validate().unwrap();
    assert_eq!(
        serde_json::from_value::<NormalizedRecord>(serde_json::to_value(&record).unwrap()).unwrap(),
        record
    );
    assert!(matches!(
        record.times.version_first_seen_at,
        TimeEvidence::Missing { .. }
    ));
    let mut bad = record.clone();
    bad.source.clear();
    assert!(bad.validate().is_err());
    bad = record.clone();
    bad.provenance_kind = Provenance::Source;
    assert!(bad.validate().is_err());
    bad = record.clone();
    bad.operation = Operation::Retract;
    assert!(bad.validate().is_err());
    bad = record.clone();
    bad.source_order_evidence = None;
    assert!(bad.validate().is_err());
    bad = record.clone();
    bad.raw_payload.text.clear();
    assert!(bad.validate().is_err());
    if let Payload::News(n) = &mut bad.fact {
        n.body = None;
    }
    assert!(bad.fact.validate().is_err());
    let mut json = serde_json::to_value(record).unwrap();
    json["times"]["ingested_at"] = json!("2026-01-05T01:01:00");
    assert!(serde_json::from_value::<NormalizedRecord>(json).is_err());
}

#[test]
fn typed_capabilities_and_unknown_security_states() {
    let security: Security = serde_json::from_value(json!({"security_id":"TEST.security", "code":"TEST.000001", "exchange":"TEST.exchange", "security_type":"stock", "board":null, "listed":null, "st":null, "suspended":null, "regime_reference":null, "validity":{"valid_from":"2026-01-01T00:00:00Z", "valid_to":null}})).unwrap();
    security.validate().unwrap();
    assert_eq!(security.st, None);
    let mut capability = Capability {
        name: "historical_news".into(),
        status: CapabilityStatus::Unverified,
        evidence: String::new(),
        limitations: vec![],
    };
    capability.validate().unwrap();
    capability.status = CapabilityStatus::Supported;
    assert!(capability.validate().is_err());
}
