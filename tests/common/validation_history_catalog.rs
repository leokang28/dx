//! Verify the complete catalog against actual rows without rebuilding an upstream fixture.
use chrono::{DateTime, Utc};
use dx::application::{
    validation_registration_scope::ValidationRegistrationScopes,
    validation_source_history::{
        ValidationSourceHistory, ValidationSourceHistoryQuery, ValidationSourceHistoryRepository,
    },
};
use dx::infrastructure::facts::PgStore;
use sqlx::{PgPool, Row};
use uuid::Uuid;

pub(crate) async fn assert_catalog(pool: &PgPool, history: &ValidationSourceHistory) {
    let reservations = history.reservations().reservations();
    assert_eq!(history.prior_scans().len(), reservations.len());
    for (proof, reservation) in history.prior_scans().iter().zip(reservations) {
        let row = sqlx::query("SELECT h.content_hash,h.reserved_at,h.scan_hash,s.snapshot_revision,s.snapshot_read_at,s.recorded_at,s.producer_version,s.producer_build_fingerprint FROM validation_holdout_start h LEFT JOIN validation_holdout_scan s USING(job_id) WHERE h.job_id=$1")
            .bind(proof.job_id()).fetch_one(pool).await.unwrap();
        assert_eq!(proof.job_id(), reservation.job_id());
        assert_eq!(proof.protocol_hash(), reservation.scopes().protocol_hash());
        assert_eq!(proof.inventory_hash(), reservation.scopes().content_hash());
        assert_eq!(proof.ledger_hash(), row.get::<String, _>("content_hash"));
        assert_eq!(
            proof.first_evaluation_at(),
            row.get::<DateTime<Utc>, _>("reserved_at")
        );
        let scan_hash: Option<String> = row.get("scan_hash");
        assert_eq!(
            proof.scan().map(|scan| scan.content_hash()),
            scan_hash.as_deref()
        );
        if let Some(scan) = proof.scan() {
            assert_eq!(
                scan.snapshot_revision(),
                row.get::<i64, _>("snapshot_revision")
            );
            assert_eq!(
                scan.snapshot_read_at(),
                row.get::<DateTime<Utc>, _>("snapshot_read_at")
            );
            assert_eq!(
                scan.recorded_at(),
                row.get::<DateTime<Utc>, _>("recorded_at")
            );
            let body = serde_json::to_value(scan).unwrap();
            assert_eq!(
                body["producer_version"],
                row.get::<String, _>("producer_version")
            );
            assert_eq!(
                body["producer_build_fingerprint"],
                row.get::<String, _>("producer_build_fingerprint")
            );
        }
    }
    let expected_ids: Vec<_> = history
        .research()
        .sources()
        .iter()
        .map(|s| s.job_id())
        .chain(
            history
                .comparisons()
                .sources()
                .iter()
                .map(|s| s.context().job_id),
        )
        .chain(
            history
                .reservations()
                .reservations()
                .iter()
                .map(|s| s.job_id()),
        )
        .collect();
    assert_eq!(
        history
            .catalog()
            .iter()
            .map(|s| s.job_id())
            .collect::<Vec<_>>(),
        expected_ids
    );
    let mut receipts = 0;
    let mut empty = 0;
    for (index, source) in history.catalog().iter().enumerate() {
        assert_eq!(source.source_index(), index);
        let row = sqlx::query("SELECT kind,request_hash,build_fingerprint,created_at,checkpoint FROM m1_job WHERE id=$1")
            .bind(source.job_id()).fetch_one(pool).await.unwrap();
        assert_eq!(source.job_kind(), row.get::<String, _>("kind"));
        assert_eq!(source.request_hash(), row.get::<String, _>("request_hash"));
        assert_eq!(
            source.build_fingerprint(),
            row.get::<String, _>("build_fingerprint")
        );
        assert_eq!(
            source.registered_at(),
            row.get::<DateTime<Utc>, _>("created_at")
        );
        assert_eq!(
            source.publications().len(),
            row.get::<i32, _>("checkpoint") as usize
        );
        let expected: Vec<(i32, i64, DateTime<Utc>)> = sqlx::query_as("SELECT ordinal,generation,committed_at FROM m1_committed_unit WHERE job_id=$1 ORDER BY ordinal")
            .bind(source.job_id()).fetch_all(pool).await.unwrap();
        assert_eq!(source.publications().len(), expected.len());
        for (receipt, (ordinal, generation, time)) in source.publications().iter().zip(expected) {
            assert_eq!(
                (
                    receipt.ordinal(),
                    receipt.generation(),
                    receipt.committed_at()
                ),
                (ordinal as usize, generation, time)
            );
        }
        empty += usize::from(source.publications().is_empty());
        receipts += source.publications().len();
        assert!(source.registered_at() <= history.research().snapshot_read_at());
    }
    println!(
        "actual complete history catalog: {} source headers, {receipts} complete physical receipts, {empty} empty sources; original parent build/request and exact clocks match",
        history.catalog().len()
    );
}

pub(crate) async fn across_source_pages(
    pool: &PgPool,
    reader: &PgStore,
    scopes: &ValidationRegistrationScopes,
) {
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
    assert!(history.catalog().len() > 64);
    assert_catalog(pool, &history).await;
    let ids: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM m1_job WHERE kind='research_experiment' ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(
        history
            .catalog()
            .iter()
            .filter(|s| s.job_kind() == "research_experiment")
            .map(|s| s.job_id())
            .collect::<Vec<_>>(),
        ids
    );
}
