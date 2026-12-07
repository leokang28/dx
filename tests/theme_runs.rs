mod common;
#[path = "common/m1.rs"]
mod m1;
use dx::{
    application::{daily_report::ReportRepository, direct_inputs::*, m1_worker::*, theme_runs::*},
    domain::{daily_report::CandidateReport, m1_job::M1Commit, theme_result::*},
    infrastructure::facts::PgStore,
};
use sqlx::{PgPool, Row};
use tokio::sync::watch;
use uuid::Uuid;

async fn fixture(pool: &PgPool) -> (PgStore, CandidateReport, ThemeRunRequest) {
    let (store, sources, request) = m1::fixture(pool).await;
    let job = store.create_report_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &sources, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let report = store.sealed_report(job.id).await.unwrap();
    let request=serde_json::from_value(serde_json::json!({"intent_key":"theme-evidence","report_id":report.id,
        "context":{"as_of":report.as_of,"mode":report.mode,"input_manifest_id":report.input_manifest_id}})).unwrap();
    (store, report, request)
}
fn commit(id: Uuid, output: &ThemeOutputManifest) -> M1Commit {
    M1Commit::ThemeRun {
        id,
        output: Box::new(output.clone()),
    }
}
// A finishing heartbeat can briefly hold the row while the worker releases it.
// SKIP LOCKED legitimately returns no claim; the production loop polls as well.
async fn claim_released(store: &PgStore, id: Uuid) -> dx::domain::m1_job::M1Lease {
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if let Some(lease) = store.claim_m1(Some(id)).await.unwrap() {
                return lease;
            }
            assert_eq!(store.m1_job(id).await.unwrap().state, "queued");
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("released queued job becomes claimable")
}
async fn stage(store: &PgStore, id: Uuid, prepared: &PreparedTheme) {
    for page in prepared.observations.chunks(128) {
        store.stage_theme_observations(id, page).await.unwrap();
    }
    for page in prepared.links.chunks(128) {
        store.stage_theme_links(id, page).await.unwrap();
    }
}
struct NoSource;
impl DirectSource for NoSource {
    async fn capture(
        &self,
        _: &dx::domain::direct_inputs::InputScope,
    ) -> dx::application::error::Result<dx::domain::direct_inputs::CapturedUnit> {
        panic!("M2 must use frozen local inputs")
    }
    async fn reread(&self, _: &StoredUnit) -> dx::application::error::Result<SourceValues> {
        panic!("M2 must use frozen local inputs")
    }
}

#[sqlx::test]
async fn cli_creates_and_reads_frozen_evidence_without_source_credentials(pool: PgPool) {
    use sqlx::ConnectOptions;
    use std::process::Command;
    let (store, report, request) = fixture(&pool).await;
    let path = std::env::temp_dir().join(format!("dx-theme-{}.json", Uuid::new_v4()));
    std::fs::write(&path, serde_json::to_vec(&request).unwrap()).unwrap();
    let invoke = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_dx"))
            .env(
                "DATABASE_URL",
                pool.connect_options().to_url_lossy().as_str(),
            )
            .current_dir(std::env::temp_dir())
            .args(args)
            .output()
            .unwrap()
    };
    let queued = invoke(&["theme-links", path.to_str().unwrap()]);
    assert!(
        queued.status.success(),
        "{}",
        String::from_utf8_lossy(&queued.stderr)
    );
    let queued: serde_json::Value = serde_json::from_slice(&queued.stdout).unwrap();
    let id = queued["job"]["id"].as_str().unwrap();
    assert_eq!(queued["job"]["state"], "queued");
    assert!(queued["result"].is_null());
    let as_of = report.as_of.to_rfc3339();
    let manifest = report.input_manifest_id.to_string();
    let args = [
        "theme-result",
        id,
        "--as-of",
        &as_of,
        "--mode",
        "exploratory",
        "--input-manifest-id",
        &manifest,
    ];
    assert!(!invoke(&args).status.success());
    let done = invoke(&["theme-links", path.to_str().unwrap(), "--run"]);
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let done: serde_json::Value = serde_json::from_slice(&done.stdout).unwrap();
    assert_eq!(done["job"]["state"], "succeeded");
    assert_eq!(
        done["result"]["summary"]["business"]["status"],
        "unavailable"
    );
    let result = invoke(&args);
    assert!(result.status.success());
    let result: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(done["result"], result);
    let mut wrong = args;
    wrong[5] = "historical_public";
    assert!(!invoke(&wrong).status.success());
    let repeat = invoke(&["theme-links", path.to_str().unwrap(), "--run"]);
    assert!(repeat.status.success());
    let repeated: serde_json::Value = serde_json::from_slice(&repeat.stdout).unwrap();
    assert_eq!(repeated["result"]["content_hash"], result["content_hash"]);
    let mut cancelled = request;
    cancelled.intent_key = "cli-cancelled".into();
    let job = store.create_theme_job(&cancelled).await.unwrap();
    store.cancel_m1(job.id).await.unwrap();
    std::fs::write(&path, serde_json::to_vec(&cancelled).unwrap()).unwrap();
    let cancelled = invoke(&["theme-links", path.to_str().unwrap(), "--run"]);
    assert!(!cancelled.status.success());
    assert!(!String::from_utf8_lossy(&cancelled.stderr).contains("postgres://"));
    std::fs::remove_file(path).unwrap();
}

#[sqlx::test]
async fn optional_business_dataset_persists_only_eligible_frozen_relations(pool: PgPool) {
    use dx::{
        application::{
            datasets::{DatasetRepository, SealRequest},
            ingestion::ingest_one,
        },
        domain::{record::*, time::Mode},
    };
    let (_, report, mut request) = fixture(&pool).await;
    let store = PgStore::for_fixtures(pool.clone());
    for (key, kind) in [
        ("business", RelationKind::Business),
        ("concept", RelationKind::Concept),
    ] {
        let mut record = common::news("1");
        record.source = "TEST.reference".into();
        record.logical_fact_id = format!("TEST.{key}");
        record.fact = Payload::SecurityRelation(Relation {
            security_id: "TEST.000001.SZ".into(),
            target: "synthetic business".into(),
            relation_type: kind,
            validity: Validity {
                valid_from: report.as_of - chrono::Duration::days(1),
                valid_to: None,
            },
            evidence_revision_id: None,
            source_evidence: "synthetic filing".into(),
        });
        ingest_one(&store, record).await.unwrap();
    }
    let dataset = store
        .seal(SealRequest {
            policies: common::policies(),
            provenance: Provenance::Synthetic,
            expected_members: None,
        })
        .await
        .unwrap();
    let mut context = common::context(dataset.id, &report.as_of.to_rfc3339());
    context.mode = Mode::Exploratory;
    request.business_context = Some(context);
    let job = store.create_theme_job(&request).await.unwrap();
    let prepared = project_theme(&store, &request).await.unwrap();
    assert_eq!(prepared.output.summary.counts.business_links, 1);
    assert_eq!(prepared.output.summary.business.non_business_relations, 1);
    assert_eq!(
        prepared.output.summary.business.provenance,
        Some(Provenance::Synthetic)
    );
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &NoSource, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let link: serde_json::Value = sqlx::query_scalar(
        "SELECT content FROM theme_link WHERE run_id=$1 AND link_kind='fundamental_link'",
    )
    .bind(job.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(link["evidence"]["dataset_id"], dataset.id.to_string());
    assert_eq!(link["provenance"], "synthetic");
    assert_eq!(link["security_id"], "TEST.000001.SZ");
    assert_eq!(
        store
            .theme_run(job.id)
            .await
            .unwrap()
            .content_hash
            .as_deref(),
        Some(prepared.output.content_hash.as_str())
    );
}

#[sqlx::test]
async fn fixed_requests_batches_and_complete_hashes_are_required(pool: PgPool) {
    let (store, report, request) = fixture(&pool).await;
    let job = store.create_theme_job(&request).await.unwrap();
    assert_eq!(job.id, store.create_theme_job(&request).await.unwrap().id);
    let mut changed = request.clone();
    changed.retry.max_attempts += 1;
    assert_eq!(
        store.create_theme_job(&changed).await.unwrap_err().code(),
        "context_conflict"
    );
    changed = request.clone();
    changed.context.as_of += chrono::Duration::seconds(1);
    assert_eq!(
        store.create_theme_job(&changed).await.unwrap_err().code(),
        "context_conflict"
    );
    let prepared = project_theme(&store, &request).await.unwrap();
    assert_eq!(prepared.output.summary.counts.news_observations, 5);
    assert_eq!(prepared.output.summary.counts.unmapped_news, 2);
    assert!(prepared.output.summary.counts.news_links >= 3);
    assert_eq!(prepared.output.summary.counts.business_links, 0);
    assert_eq!(
        serde_json::to_value(&prepared.output.summary.business.status).unwrap(),
        "unavailable"
    );
    assert!(prepared.observations.iter().any(|o|matches!(&o.content,ThemeObservation::News{observation,..} if observation.observed_at>report.as_of)));
    store
        .start_theme_run(job.id, &prepared.output)
        .await
        .unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    assert_eq!(
        store
            .commit_m1(&lease, commit(job.id, &prepared.output))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let first = &prepared.observations[..1];
    store.stage_theme_observations(job.id, first).await.unwrap();
    store.stage_theme_observations(job.id, first).await.unwrap();
    let mut changed = first[0].clone();
    let ThemeObservation::News { observation, .. } = &mut changed.content else {
        panic!("news fixture");
    };
    observation.description.push_str(" changed");
    assert_eq!(
        store
            .stage_theme_observations(job.id, &[changed])
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert!(store.stage_theme_observations(job.id, &[]).await.is_err());
    assert!(
        store
            .stage_theme_observations(job.id, &vec![first[0].clone(); 129])
            .await
            .is_err()
    );
    stage(&store, job.id, &prepared).await;
    store
        .stage_theme_links(job.id, &prepared.links[..1])
        .await
        .unwrap();
    let mut corrupted = prepared.output.clone();
    corrupted.link_hashes.clear();
    assert!(
        store
            .commit_m1(&lease, commit(job.id, &corrupted))
            .await
            .is_err()
    );
    assert!(!store.theme_run(job.id).await.unwrap().sealed);
    assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 0);
    assert_eq!(
        store
            .commit_m1(&lease, commit(job.id, &prepared.output))
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let run = store.theme_run(job.id).await.unwrap();
    assert!(run.sealed);
    assert_eq!(
        run.content_hash.as_deref(),
        Some(prepared.output.content_hash.as_str())
    );
    assert!(store.stage_theme_observations(job.id, first).await.is_err());
    let result: Uuid = sqlx::query_scalar(
        "SELECT theme_run_id FROM m1_committed_unit WHERE job_id=$1 AND ordinal=0",
    )
    .bind(job.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(result, job.id);
    assert_eq!(
        store
            .commit_m1(&lease, commit(job.id, &prepared.output))
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    let mut independent = request.clone();
    independent.intent_key = "independent-repeat".into();
    let second = store.create_theme_job(&independent).await.unwrap();
    assert_ne!(job.id, second.id);
    let repeat = prepare_theme(&store, second.id).await.unwrap();
    assert_eq!(prepared.output.content_hash, repeat.content_hash);
    assert_eq!(
        store.sealed_report(report.id).await.unwrap().content_hash,
        report.content_hash
    );
    // Equal counts cannot replace the frozen output identities or hashes.
    independent.intent_key = "different-link-same-count".into();
    let bad = store.create_theme_job(&independent).await.unwrap();
    store
        .start_theme_run(bad.id, &prepared.output)
        .await
        .unwrap();
    store
        .stage_theme_observations(bad.id, &prepared.observations)
        .await
        .unwrap();
    let mut replaced = prepared.links.clone();
    let mut evidence = replaced[0].evidence.clone();
    evidence.limitations.push("additional_limitation".into());
    let observation = prepared
        .observations
        .iter()
        .find(|o| o.id == replaced[0].observation_id)
        .unwrap();
    replaced[0] = ThemeLinkRow::new(observation, evidence).unwrap();
    store.stage_theme_links(bad.id, &replaced).await.unwrap();
    let lease = store.claim_m1(Some(bad.id)).await.unwrap().unwrap();
    assert_eq!(
        store
            .commit_m1(&lease, commit(bad.id, &prepared.output))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert!(!store.theme_run(bad.id).await.unwrap().sealed);
    assert_eq!(store.m1_job(bad.id).await.unwrap().checkpoint, 0);
}

#[sqlx::test]
async fn shutdown_during_staging_releases_job_without_publishing(pool: PgPool) {
    let (store, _, request) = fixture(&pool).await;
    let job = store.create_theme_job(&request).await.unwrap();
    let prepared = project_theme(&store, &request).await.unwrap();
    store
        .start_theme_run(job.id, &prepared.output)
        .await
        .unwrap();
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM theme_evidence_run WHERE id=$1 FOR UPDATE")
        .bind(job.id)
        .fetch_one(&mut *blocker)
        .await
        .unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let worker_store = store.clone();
    let (sender, stop) = watch::channel(false);
    let worker =
        tokio::spawn(async move { run_m1_owned(&worker_store, &NoSource, lease, stop).await });
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let waiting: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock' AND query LIKE 'SELECT id FROM theme_evidence_run WHERE id=$1 AND NOT sealed%')").fetch_one(&pool).await.unwrap();
            if waiting { break; }
            tokio::task::yield_now().await;
        }
    }).await.expect("worker reaches blocked staging");
    sender.send(true).unwrap();
    let released = tokio::time::timeout(std::time::Duration::from_secs(3), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(released.state, "queued");
    assert_eq!(released.checkpoint, 0);
    assert!(!store.theme_run(job.id).await.unwrap().sealed);
    blocker.rollback().await.unwrap();
    let lease = claim_released(&store, job.id).await;
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &NoSource, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
}

#[sqlx::test]
async fn restart_takeover_cancellation_and_shutdown_preserve_publication_fence(pool: PgPool) {
    let (store, _report, request) = fixture(&pool).await;
    let job = store.create_theme_job(&request).await.unwrap();
    let (a, b) = tokio::join!(store.claim_m1(Some(job.id)), store.claim_m1(Some(job.id)));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(usize::from(a.is_some()) + usize::from(b.is_some()), 1);
    let old = a.or(b).unwrap();
    let prepared = project_theme(&store, &request).await.unwrap();
    store
        .start_theme_run(job.id, &prepared.output)
        .await
        .unwrap();
    store
        .stage_theme_observations(job.id, &prepared.observations[..1])
        .await
        .unwrap();
    let recorded: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT recorded_at FROM theme_observation WHERE run_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query("UPDATE m1_job SET lease_until=clock_timestamp()-interval '1 second' WHERE id=$1")
        .bind(job.id)
        .execute(&pool)
        .await
        .unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    assert!(lease.job.generation > old.job.generation);
    assert_eq!(
        store
            .commit_m1(&old, commit(job.id, &prepared.output))
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert!(!store.theme_run(job.id).await.unwrap().sealed);
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &NoSource, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    assert_eq!(
        store
            .theme_run(job.id)
            .await
            .unwrap()
            .content_hash
            .as_deref(),
        Some(prepared.output.content_hash.as_str())
    );
    let kept: chrono::DateTime<chrono::Utc> =
        sqlx::query_scalar("SELECT recorded_at FROM theme_observation WHERE run_id=$1 AND id=$2")
            .bind(job.id)
            .bind(&prepared.observations[0].id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(recorded, kept);
    assert!(store.claim_m1(Some(job.id)).await.unwrap().is_none());
    let attempts =
        sqlx::query("SELECT outcome FROM m1_attempt WHERE job_id=$1 ORDER BY generation")
            .bind(job.id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        attempts
            .iter()
            .map(|r| r.get::<String, _>("outcome"))
            .collect::<Vec<_>>(),
        ["lease_expired", "succeeded"]
    );
    let mut request = request;
    request.intent_key = "cancel-theme".into();
    let cancelled = store.create_theme_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(cancelled.id)).await.unwrap().unwrap();
    let output = prepare_theme(&store, cancelled.id).await.unwrap();
    store.cancel_m1(cancelled.id).await.unwrap();
    assert_eq!(
        store
            .commit_m1(&lease, commit(cancelled.id, &output))
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert!(!store.theme_run(cancelled.id).await.unwrap().sealed);
    assert_eq!(store.m1_job(cancelled.id).await.unwrap().checkpoint, 0);
    request.intent_key = "shutdown-theme".into();
    let shutdown = store.create_theme_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(shutdown.id)).await.unwrap().unwrap();
    let (_sender, stop) = watch::channel(true);
    assert_eq!(
        run_m1_owned(&store, &NoSource, lease, stop)
            .await
            .unwrap()
            .state,
        "queued"
    );
    assert!(store.theme_run(shutdown.id).await.is_err());
    let lease = claim_released(&store, shutdown.id).await;
    let (_sender, stop) = watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &NoSource, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
}
