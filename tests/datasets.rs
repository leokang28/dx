mod common;
use dx::{
    application::{datasets::*, ingestion::ingest_one},
    domain::record::{Operation, Provenance},
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use std::collections::BTreeSet;
use uuid::Uuid;
#[sqlx::test]
async fn uncommitted_version_cannot_enter_captured_membership(pool: PgPool) {
    use dx::domain::policy::{content_hash, raw_hash};
    let store = PgStore::for_fixtures(pool.clone());
    ingest_one(&store, common::news("1")).await.unwrap();
    let mut writer = pool.begin().await.unwrap();
    let source_id = Uuid::new_v4();
    let revision_id = Uuid::new_v4();
    let record = common::news("2");
    sqlx::query(
        "INSERT INTO fact_version(
            id,source_version_id,source,fact_kind,logical_fact_id,source_revision_key,
            parser_version,provenance_kind,raw_media_type,raw_payload,raw_hash,content_hash,
            source_order,source_order_evidence,operation,version_published_at,
            publication_trusted,first_seen_trusted,ingested_at,normalized_evidence
         ) VALUES($1,$2,'TEST.news','news','TEST.article','2','test-v1','synthetic',
            'text/plain',$3,$4,$5,2,'fixture','upsert',$6,true,false,$7,$8)",
    )
    .bind(revision_id)
    .bind(source_id)
    .bind(&record.raw_payload.text)
    .bind(raw_hash(record.raw_payload.text.as_bytes()))
    .bind(content_hash(&record).unwrap())
    .bind(record.times.version_published_at.at())
    .bind(record.times.ingested_at)
    .bind(serde_json::to_value(&record).unwrap())
    .execute(&mut *writer)
    .await
    .unwrap();
    let request = SealRequest {
        policies: common::policies(),
        provenance: Provenance::Synthetic,
        expected_members: None,
    };
    let captured = store.seal(request.clone()).await.unwrap();
    assert_eq!(captured.member_count, 1);
    writer.commit().await.unwrap();
    assert_eq!(store.dataset(captured.id).await.unwrap().member_count, 1);
    assert_eq!(store.seal(request).await.unwrap().member_count, 2);
}
#[sqlx::test]
async fn sealed_membership_survives_backfill_and_refuses_omitted_tombstone(pool: PgPool) {
    let store = PgStore::for_fixtures(pool.clone());
    let first = ingest_one(&store, common::news("1")).await.unwrap();
    let request = SealRequest {
        policies: common::policies(),
        provenance: Provenance::Synthetic,
        expected_members: None,
    };
    let old = store.seal(request.clone()).await.unwrap();
    assert_eq!(old.member_count, 1);
    let mut retract = common::news("2");
    retract.operation = Operation::Retract;
    retract.retraction_reason = Some("fixture".into());
    let new = ingest_one(&store, retract).await.unwrap();
    let mut omission = request.clone();
    omission.expected_members = Some(BTreeSet::from([first.revision_id]));
    assert_eq!(
        store.seal(omission).await.unwrap_err().code(),
        "incomplete_version_chain"
    );
    assert!(
        sqlx::query(
            "UPDATE dataset_manifest SET member_ids=array_append(member_ids,$2) WHERE id=$1"
        )
        .bind(old.id)
        .bind(new.revision_id)
        .execute(&pool)
        .await
        .is_err()
    );
    assert!(
        sqlx::query("DELETE FROM dataset_manifest WHERE id=$1")
            .bind(old.id)
            .execute(&pool)
            .await
            .is_err()
    );
    assert_eq!(
        store.dataset(old.id).await.unwrap().content_hash,
        old.content_hash
    );
    assert_eq!(store.seal(request).await.unwrap().member_count, 2);
}
