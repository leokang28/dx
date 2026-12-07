//! Decode an actually committed scan using the original, physically restored ledger bodies.
//! This does not pretend to be the future single-snapshot first-record read port.
use dx::{
    application::{
        validation_registration_scope::ValidationRegistrationScopes,
        validation_scan_document::{
            ValidationScanDocument, ValidationScanDocumentContext, ValidationScanDocumentIdentity,
            ValidationScanPrior,
        },
        validation_source_history::{
            ValidationSourceHistoryQuery, ValidationSourceHistoryRepository,
        },
    },
    infrastructure::facts::PgStore,
};
use serde_json::Value;
use sqlx::{PgPool, Row};
use uuid::Uuid;

pub(crate) async fn assert_stored(pool: &PgPool, scopes: &ValidationRegistrationScopes) {
    let id = scopes.protocol_id();
    let row=sqlx::query("SELECT s.*,s.content::text AS original_text,h.reserved_at AS first_at FROM validation_holdout_scan s JOIN validation_holdout_start h USING(job_id) WHERE s.job_id=$1").bind(id).fetch_one(pool).await.unwrap();
    let text: String = row.get("original_text");
    let original: Value = serde_json::from_str(&text).unwrap();
    // A real later terminal state remains distinct from the original scan diagnostic.
    let changed:Option<Uuid>=sqlx::query_scalar("SELECT j.id FROM validation_exposure_source s JOIN m1_job j ON j.id=s.evidence_job_id WHERE s.job_id=$1 AND j.state='queued' ORDER BY s.ordinal LIMIT 1").bind(id).fetch_optional(pool).await.unwrap();
    if let Some(job) = changed {
        sqlx::query("UPDATE m1_job SET state='cancelled',updated_at=clock_timestamp() WHERE id=$1")
            .bind(job)
            .execute(pool)
            .await
            .unwrap();
    }
    let reader = PgStore::for_fixtures(pool.clone());
    let history = reader
        .validation_source_history(
            ValidationSourceHistoryQuery {
                scopes,
                reserved_bytes: 0,
                previous_source_bytes: scopes.source_bytes_used(),
                previous_visits: scopes.reference_visits(),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let parents = history.reservations().reservations();
    let current = parents.iter().find(|p| p.job_id() == id).unwrap();
    let prior: Vec<_> = original["prior_ledgers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            let prior_id: Uuid = serde_json::from_value(p["job_id"].clone()).unwrap();
            let old = parents.iter().find(|r| r.job_id() == prior_id).unwrap();
            ValidationScanPrior {
                ledger: old.recorded_ledger(),
                first_evaluation_at: old.clocks().reserved_at(),
            }
        })
        .collect();
    let identity = || ValidationScanDocumentIdentity {
        storage_version: row.get("storage_version"),
        content_hash: row.get("content_hash"),
        canonical_bytes: row.get::<i32, _>("canonical_bytes") as usize,
        producer_version: row.get("producer_version"),
        producer_build_fingerprint: row.get("producer_build_fingerprint"),
        snapshot_revision: row.get("snapshot_revision"),
        snapshot_read_at: row.get("snapshot_read_at"),
        recorded_at: row.get("recorded_at"),
        first_evaluation_at: row.get("first_at"),
    };
    assert!(history.research().snapshot_revision() > identity().snapshot_revision);
    let context = || ValidationScanDocumentContext {
        ledger: current.recorded_ledger(),
        children: current.children(),
        prior: &prior,
    };
    let out = ValidationScanDocument::decode(
        text,
        identity(),
        context(),
        history.retained_bytes(),
        history.reference_visits(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(out.content(), &original);
    assert_eq!(serde_json::to_value(&out).unwrap(), original);
    assert!(out.reference_visits() > history.reference_visits());
    assert!(!scopes.all_test().observations().is_empty());
    assert!(!prior.is_empty());
    // The immutable root must detect body corruption even when all storage metadata agrees.
    let mut wrong = original.clone();
    wrong["source_states"][0] = serde_json::json!("changed");
    assert_eq!(
        ValidationScanDocument::decode(
            serde_json::to_string(&wrong).unwrap(),
            identity(),
            context(),
            history.retained_bytes(),
            history.reference_visits(),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
    let after: Value =
        sqlx::query_scalar("SELECT content FROM validation_holdout_scan WHERE job_id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(after, original);
    println!(
        "actual original scan document: {} records, {} prior complete ledgers, nonempty scope; all diagnostics/roots and original cutoff retained after the first commit and later state change, same-root corruption rejected",
        original["records"].as_array().unwrap().len(),
        prior.len()
    );
}
