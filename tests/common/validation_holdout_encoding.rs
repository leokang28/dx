//! Compare canonical save input with the actual complete immutable history.
use dx::application::{
    error::AppError,
    validation_history_complete::ValidationHistory,
    validation_holdout_encoding::{
        VALIDATION_HOLDOUT_LEDGER_VERSION, VALIDATION_HOLDOUT_SCAN_V2, ValidationHoldoutEncoding,
        prepare_validation_holdout_encoding,
    },
    validation_registration_scope::ValidationRegistrationScopes,
};
use dx::domain::{
    policy::content_hash, validation_holdout::ValidationHoldoutUseKind,
    validation_rules::ValidationRules,
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicUsize, Ordering};

fn assert_root(text: &str, expected: &str, version: &str) -> Value {
    let mut value: Value = serde_json::from_str(text).unwrap();
    assert_eq!(value["version"], version);
    assert_eq!(value["content_hash"], expected);
    assert_eq!(text, serde_json::to_string(&value).unwrap());
    value["content_hash"] = json!("");
    assert_eq!(content_hash(&(version, &value)).unwrap(), expected);
    value["content_hash"] = json!(expected);
    value
}
pub(crate) fn assert_encoding(
    history: &ValidationHistory,
    scopes: &ValidationRegistrationScopes,
) -> ValidationHoldoutEncoding {
    let make =
        |reserved, visits, check: &(dyn Fn() -> dx::application::error::Result<()> + Sync)| {
            prepare_validation_holdout_encoding(history, scopes, reserved, visits, check)
        };
    let before = serde_json::to_vec(history).unwrap();
    let calls = AtomicUsize::new(0);
    let out = make(0, history.reference_visits(), &|| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok(())
    })
    .unwrap();
    let last = calls.load(Ordering::Relaxed);
    let seen = AtomicUsize::new(0);
    assert_eq!(
        make(0, history.reference_visits(), &|| {
            if seen.fetch_add(1, Ordering::Relaxed) + 1 == last {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    assert_eq!(
        serde_json::from_str::<Value>(out.inventory()).unwrap(),
        serde_json::to_value(scopes).unwrap()
    );
    let ledger = assert_root(
        out.ledger(),
        out.ledger_hash(),
        VALIDATION_HOLDOUT_LEDGER_VERSION,
    );
    let scan = assert_root(out.scan(), out.scan_hash(), VALIDATION_HOLDOUT_SCAN_V2);
    assert_eq!(
        scan["prior_scans"],
        serde_json::to_value(history.original().prior_scans()).unwrap()
    );
    assert_eq!(
        ledger["identity"]["protocol_id"],
        scopes.protocol_id().to_string()
    );
    assert_eq!(ledger["identity"]["protocol_hash"], scopes.protocol_hash());
    assert_eq!(ledger["identity"]["scope_hash"], history.scope_hash());
    assert_eq!(
        ledger["sources"],
        serde_json::to_value(history.original().catalog()).unwrap()
    );
    assert_eq!(ledger["incomplete_reasons"], json!([]));
    let uses = ledger["uses"].as_array().unwrap();
    assert_eq!(uses.len(), history.uses().len());
    for (encoded, record) in uses.iter().zip(history.uses()) {
        let index = history
            .original()
            .catalog()
            .iter()
            .position(|s| s.job_id() == record.job_id())
            .unwrap();
        assert_eq!(encoded["source_index"], index);
        assert_eq!(
            encoded["facts"],
            serde_json::to_value(record.facts()).unwrap()
        );
        assert_eq!(
            encoded["observations"],
            serde_json::to_value(record.observations()).unwrap()
        );
        assert_eq!(encoded["unknown_reason"], json!(record.unknown_reason()));
        assert_eq!(encoded["evidence_unit"], json!(record.evidence_unit()));
        assert_eq!(
            encoded["reservation_job_id"],
            json!(
                (record.facts().kind == ValidationHoldoutUseKind::EvaluationReservation)
                    .then_some(record.job_id())
            )
        );
    }
    let children = ledger["children"].as_array().unwrap();
    assert_eq!(children.len(), history.children().reservations().len());
    for (row, original) in children.iter().zip(history.children().reservations()) {
        assert_eq!(row["source_ordinal"], original.source_ordinal());
        assert_eq!(row["kind"], original.kind());
        assert_eq!(row["intent_key"], original.intent_key());
        assert_eq!(row["original_reserved_at"], json!(original.reserved_at()));
    }
    assert_eq!(scan["identity"], ledger["identity"]);
    assert_eq!(scan["inventory_hash"], scopes.content_hash());
    assert_eq!(scan["ledger_hash"], out.ledger_hash());
    assert_eq!(scan["producer_build_fingerprint"], dx::BUILD_FINGERPRINT);
    assert_eq!(scan["history_hash"], history.content_hash());
    assert_eq!(
        scan["source_history_hash"],
        history.original().content_hash()
    );
    assert_eq!(scan["snapshot_revision"], history.snapshot_revision());
    assert_eq!(scan["snapshot_read_at"], json!(history.snapshot_read_at()));
    assert_eq!(scan["source_counts"], json!(history.source_counts()));
    assert_eq!(scan["use_counts"], json!(history.use_counts()));
    assert_eq!(scan["internal_scan_complete"], true);
    assert_eq!(scan["external_access_attested"], false);
    assert_eq!(
        scan["records"],
        serde_json::to_value(history.uses()).unwrap()
    );
    assert_eq!(
        scan["children"],
        serde_json::to_value(history.children()).unwrap()
    );
    assert_eq!(
        scan["child_relations"],
        serde_json::to_value(history.child_relations()).unwrap()
    );
    let original = serde_json::to_value(history.original()).unwrap();
    let states: Vec<_> = original["research"]["sources"]
        .as_array()
        .unwrap()
        .iter()
        .chain(original["comparisons"]["sources"].as_array().unwrap())
        .chain(original["reservations"]["reservations"].as_array().unwrap())
        .map(|s| s["state_at_snapshot"].clone())
        .collect();
    assert_eq!(scan["source_states"], json!(states));
    let priors = scan["prior_ledgers"].as_array().unwrap();
    assert_eq!(
        priors.len(),
        history.original().reservations().reservations().len()
    );
    for (saved, original) in priors
        .iter()
        .zip(history.original().reservations().reservations())
    {
        let index = history
            .original()
            .catalog()
            .iter()
            .position(|s| s.job_id() == original.job_id())
            .unwrap();
        assert_eq!(saved["source_index"], index);
        assert_eq!(saved["job_id"], json!(original.job_id()));
        assert_eq!(
            saved["content_hash"],
            original.recorded_ledger().content()["content_hash"]
        );
    }
    let extra = out.reference_visits() - history.reference_visits();
    let max = ValidationRules::baseline();
    let exact = make(0, max.maximum_visits - extra, &|| Ok(())).unwrap();
    assert_eq!(exact.reference_visits(), max.maximum_visits);
    assert_eq!(exact.ledger(), out.ledger());
    assert_eq!(exact.scan(), out.scan());
    assert_eq!(
        make(0, max.maximum_visits - extra + 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        make(0, history.reference_visits() - 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        make(
            max.maximum_frozen_bytes,
            history.reference_visits(),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        make(0, history.reference_visits(), &|| Err(
            AppError::WorkTimeout
        ))
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    let minimum = out.admit_write(0).unwrap();
    assert_eq!(
        out.admit_write(max.maximum_frozen_bytes - minimum).unwrap(),
        max.maximum_frozen_bytes
    );
    assert_eq!(
        out.admit_write(max.maximum_frozen_bytes - minimum + 1)
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(serde_json::to_vec(history).unwrap(), before);
    println!(
        "complete holdout encoding: {:?} sources/uses/children, {} protected observations; all original states/diagnostics/clocks and exact cumulative/write budgets preserved",
        out.counts(),
        history.protected_observations()
    );
    out
}
