mod common;
use dx::{
    application::ingestion::{ImportPage, IngestResult},
    domain::record::Provenance,
};
use sqlx::{ConnectOptions, PgPool};
use std::process::Command;

#[sqlx::test]
async fn file_import_is_idempotent_and_real_capture_cannot_be_backdated(pool: PgPool) {
    let path = std::env::temp_dir().join(format!("dx-import-{}.json", uuid::Uuid::new_v4()));
    let mut page = ImportPage {
        coverage_limitation: None,
        observed_at: Some("2026-01-06T00:00:00Z".parse().unwrap()),
        collection_error: None,
        source: "TEST.news".into(),
        cursor: None,
        next_cursor: None,
        exhausted: true,
        coverage_start: "2026-01-01T00:00:00Z".parse().unwrap(),
        coverage_end: "2026-01-06T00:00:00Z".parse().unwrap(),
        records: vec![serde_json::to_value(common::news("1")).unwrap()],
    };
    std::fs::write(&path, serde_json::to_vec(&page).unwrap()).unwrap();
    let run = |synthetic: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_dx"));
        command
            .env(
                "DATABASE_URL",
                pool.connect_options().to_url_lossy().as_str(),
            )
            .arg("import")
            .arg(&path);
        if synthetic {
            command.arg("--synthetic");
        }
        command.output().unwrap()
    };
    let first = run(true);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let first: IngestResult = serde_json::from_slice(&first.stdout).unwrap();
    let repeated = run(true);
    assert!(repeated.status.success());
    let repeated: IngestResult = serde_json::from_slice(&repeated.stdout).unwrap();
    assert_eq!((first.accepted, repeated.duplicate), (1, 1));
    assert_eq!(first.revision_ids, repeated.revision_ids);
    assert!(!run(false).status.success());
    let mut real = common::news("1");
    real.provenance_kind = Provenance::Source;
    real.source = "provider.news".into();
    real.logical_fact_id = "article-1".into();
    page.source = real.source.clone();
    page.records = vec![serde_json::to_value(real).unwrap()];
    std::fs::write(&path, serde_json::to_vec(&page).unwrap()).unwrap();
    let before: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let output = run(false);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let captured: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
        "SELECT ingested_at FROM source_fact_version WHERE source='provider.news'",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(captured >= before);
    let supplied: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT supplied_ingested_at FROM batch_revision b JOIN fact_revision f ON f.id=b.revision_id JOIN source_fact_version s ON s.id=f.source_version_id WHERE s.source='provider.news'").fetch_one(&pool).await.unwrap();
    assert!(supplied < before);
    let seal = dx::application::datasets::SealRequest {
        policies: common::policies(),
        provenance: Provenance::Synthetic,
        expected_members: None,
    };
    std::fs::write(&path, serde_json::to_vec(&seal).unwrap()).unwrap();
    let seal_command = |synthetic: bool| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_dx"));
        command
            .env(
                "DATABASE_URL",
                pool.connect_options().to_url_lossy().as_str(),
            )
            .arg("seal")
            .arg(&path);
        if synthetic {
            command.arg("--synthetic");
        }
        command.output().unwrap()
    };
    assert!(!seal_command(false).status.success());
    let sealed = seal_command(true);
    assert!(
        sealed.status.success(),
        "{}",
        String::from_utf8_lossy(&sealed.stderr)
    );
    let sealed: dx::application::datasets::Dataset =
        serde_json::from_slice(&sealed.stdout).unwrap();
    assert_eq!(sealed.member_count, 1);
    // Reject oversized input before JSON decoding; sparse file avoids large allocation.
    std::fs::File::create(&path)
        .unwrap()
        .set_len(8 * 1024 * 1024 + 1)
        .unwrap();
    assert!(dx::cli::read_json::<ImportPage>(&path).is_err());
    std::fs::remove_file(path).unwrap();
}
