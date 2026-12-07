mod common;
use dx::{
    application::direct_inputs::*,
    domain::{
        direct_inputs::*,
        news_input::{NewsKey, NewsReadRequest},
        policy::content_hash,
        time::Mode,
    },
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;

fn fixture(n: usize) -> (InputPlan, CapturedUnit) {
    let scope = InputScope::News(NewsReadRequest {
        from: "2026-11-16T00:00:00Z".parse().unwrap(),
        to: "2026-11-17T00:00:00Z".parse().unwrap(),
        as_of: "2026-11-18T00:00:00Z".parse().unwrap(),
    });
    let plan = InputPlan {
        version: "direct-plan-v1".into(),
        as_of: scope.as_of(),
        mode: Mode::Exploratory,
        units: vec![scope.clone()],
    };
    let members = (0..n)
        .map(|i| InputMember {
            key: InputKey::News(NewsKey {
                published_at: "2026-11-16T01:00:00Z".parse().unwrap(),
                public_id: format!("article-{i:06}"),
            }),
            source_content_hash: content_hash(&i).unwrap(),
            rejection: if i == 1 {
                Some(dx::domain::error::DomainError::invalid(
                    "title",
                    "missing title",
                ))
            } else {
                None
            },
        })
        .collect::<Vec<_>>();
    let rejected = usize::from(n > 1);
    let metadata = UnitMetadata {
        scope,
        projection_version: "news-business-v1".into(),
        parser_version: "news-direct-v1".into(),
        started_at: "2026-11-18T00:00:00Z".parse().unwrap(),
        first_read_at: "2026-11-18T00:00:01Z".parse().unwrap(),
        scanned: n,
        accepted: n - rejected,
        rejected,
        source_scan_hash: content_hash(&members).unwrap(),
    };
    (plan, CapturedUnit { metadata, members })
}

#[sqlx::test(migrations = false)]
async fn additive_migration_preserves_existing_m0_and_repeats(pool: PgPool) {
    let dir = std::env::temp_dir().join(format!("dx-old-migrations-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    for entry in
        std::fs::read_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations"))
            .unwrap()
    {
        let entry = entry.unwrap();
        let name = entry.file_name();
        let text = name.to_str().unwrap();
        if text.ends_with(".sql") && text.split('_').next().unwrap().parse::<i64>().unwrap() <= 14 {
            std::fs::copy(entry.path(), dir.join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(dir.as_path())
        .await
        .unwrap()
        .run(&pool)
        .await
        .unwrap();
    let store = PgStore::for_fixtures(pool.clone());
    let old = dx::application::ingestion::ingest_one(&store, common::news("1"))
        .await
        .unwrap();
    use dx::application::replay::JobRepository;
    let old_job = common::create_job(&store, "pre-m1-upgrade").await;
    let old_frozen = content_hash(&old_job.frozen).unwrap();
    dx::infrastructure::database::MIGRATOR
        .run(&pool)
        .await
        .unwrap();
    dx::infrastructure::database::MIGRATOR
        .run(&pool)
        .await
        .unwrap();
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM fact_revision WHERE id=$1)")
        .bind(old.revision_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(exists);
    let preserved = store.job(old_job.id).await.unwrap();
    assert_eq!(preserved.state, "queued");
    assert_eq!(content_hash(&preserved.frozen).unwrap(), old_frozen);
    let (plan, _) = fixture(0);
    store.create_manifest("upgrade-proof", &plan).await.unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[sqlx::test]
async fn references_enforce_idempotency_complete_units_and_immutable_seals(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let (plan, capture) = fixture(2050);
    let manifest = store.create_manifest("daily-1", &plan).await.unwrap();
    assert_eq!(
        manifest.id,
        store.create_manifest("daily-1", &plan).await.unwrap().id
    );
    let mut changed = plan.clone();
    changed.mode = Mode::HistoricalPublic;
    assert_eq!(
        store
            .create_manifest("daily-1", &changed)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        store.seal_manifest(manifest.id).await.unwrap_err().code(),
        "incomplete_input"
    );
    let unit = store.start_unit(manifest.id, 0, &capture).await.unwrap();
    store
        .stage_page(unit, 0, &capture.members[..1024])
        .await
        .unwrap();
    store
        .stage_page(unit, 0, &capture.members[..1024])
        .await
        .unwrap();
    let mut changed = capture.members[..1024].to_vec();
    changed[0].source_content_hash = content_hash(&"different").unwrap();
    assert_eq!(
        store
            .stage_page(unit, 0, &changed)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert!(store.seal_unit(unit).await.is_err());
    assert!(
        sqlx::query(
            "UPDATE direct_input_unit SET state='sealed',content_hash=repeat('a',64) WHERE id=$1"
        )
        .bind(unit)
        .execute(&pool)
        .await
        .is_err()
    );
    for (i, page) in capture.members.chunks(1024).enumerate().skip(1) {
        store.stage_page(unit, i, page).await.unwrap();
    }
    let hash = store.seal_unit(unit).await.unwrap();
    assert_eq!(hash, store.seal_unit(unit).await.unwrap());
    let stored = store.sealed_unit(manifest.id, 0).await.unwrap().unwrap();
    assert_eq!(stored.capture.members, capture.members);
    let sealed = store.seal_manifest(manifest.id).await.unwrap();
    assert!(sealed.sealed);
    assert_eq!(
        sealed.content_hash,
        store.seal_manifest(manifest.id).await.unwrap().content_hash
    );
    assert!(
        sqlx::query(
            "UPDATE direct_input_member SET source_content_hash=repeat('b',64) WHERE unit_id=$1"
        )
        .bind(unit)
        .execute(&pool)
        .await
        .is_err()
    );
    assert!(
        sqlx::query("DELETE FROM direct_input_manifest WHERE id=$1")
            .bind(manifest.id)
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(store.start_unit(manifest.id, 0, &capture).await.is_err());
    let fact_count: i64 = sqlx::query_scalar("SELECT count(*) FROM source_fact_version")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(fact_count, 0);
}

#[sqlx::test]
async fn failed_attempt_is_not_resumed_and_empty_success_is_explicit(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let (plan, capture) = fixture(2);
    let manifest = store.create_manifest("retry", &plan).await.unwrap();
    let failed = store.start_unit(manifest.id, 0, &capture).await.unwrap();
    store.stage_page(failed, 0, &capture.members).await.unwrap();
    store.fail_unit(failed).await.unwrap();
    assert!(store.seal_unit(failed).await.is_err());
    assert!(store.sealed_unit(manifest.id, 0).await.unwrap().is_none());
    let replacement = persist_unit(&store, manifest.id, 0, &capture)
        .await
        .unwrap();
    assert_ne!(failed, replacement);
    store.seal_manifest(manifest.id).await.unwrap();
    let (plan, empty) = fixture(0);
    let manifest = store.create_manifest("empty", &plan).await.unwrap();
    persist_unit(&store, manifest.id, 0, &empty).await.unwrap();
    assert!(store.seal_manifest(manifest.id).await.unwrap().sealed);
}

#[sqlx::test]
async fn app_role_cannot_bypass_sealed_input_guards(pool: PgPool) {
    sqlx::raw_sql("CREATE ROLE dx_direct_test LOGIN PASSWORD 'fixture-password'; GRANT USAGE ON SCHEMA public TO dx_direct_test; GRANT SELECT,INSERT,UPDATE,DELETE ON ALL TABLES IN SCHEMA public TO dx_direct_test").execute(&pool).await.unwrap();
    let options = (*pool.connect_options())
        .clone()
        .username("dx_direct_test")
        .password("fixture-password");
    let app = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    let store = PgStore::new(app.clone());
    let (plan, capture) = fixture(0);
    let manifest = store.create_manifest("role", &plan).await.unwrap();
    persist_unit(&store, manifest.id, 0, &capture)
        .await
        .unwrap();
    store.seal_manifest(manifest.id).await.unwrap();
    assert!(sqlx::query("UPDATE direct_input_manifest SET sealed=false,content_hash=NULL,sealed_at=NULL WHERE id=$1").bind(manifest.id).execute(&app).await.is_err());
    assert!(
        sqlx::query("TRUNCATE direct_input_member")
            .execute(&app)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("ALTER TABLE direct_input_manifest DISABLE TRIGGER ALL")
            .execute(&app)
            .await
            .is_err()
    );
    app.close().await;
}
