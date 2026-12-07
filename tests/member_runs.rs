mod common;
#[path = "common/m1.rs"]
mod m1;
use dx::{
    application::{
        daily_report::ReportRepository, m1_worker::*, member_inputs::load_member_inputs,
        member_runs::*, theme_runs::*,
    },
    domain::{
        daily_report::ReportReadContext, m1_job::M1Commit, member_request::MemberRunRequest,
        member_result::MemberOutputManifest, member_rules::MemberRules,
        theme_result::ThemeRunRequest,
    },
    infrastructure::facts::PgStore,
};
use sqlx::{PgPool, Row};
use uuid::Uuid;

async fn fixture(pool: &PgPool, unmapped: bool) -> (PgStore, MemberRunRequest) {
    let (store, sources, r) = m1::fixture(pool).await;
    let job = store.create_report_job(&r).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &sources, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let report = store.sealed_report(job.id).await.unwrap();
    let theme:ThemeRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"synthetic-theme","report_id":report.id,"context":{"as_of":report.as_of,"mode":report.mode,"input_manifest_id":report.input_manifest_id}})).unwrap();
    let prepared = project_theme(&store, &theme).await.unwrap();
    let job = store.create_theme_job(&theme).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    let theme_id = prepared
        .observations
        .iter()
        .find(|o| prepared.links.iter().all(|l| l.observation_id != o.id) == unmapped)
        .unwrap()
        .theme_id
        .clone();
    let request:MemberRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"synthetic-members","evidence_run_id":job.id,"theme_id":theme_id,
        "freeze_report_id":report.id,"evaluation_report_id":report.id,"evaluation_context":ReportReadContext { as_of:report.as_of,mode:report.mode,input_manifest_id:report.input_manifest_id },
        "previous_member_run_id":null,"rules":MemberRules::baseline(),"numeric_environment":env!("DX_NUMERIC_ENV")})).unwrap();
    (store, request)
}
fn commit(id: Uuid, output: &MemberOutputManifest) -> M1Commit {
    M1Commit::MemberRun {
        id,
        output: Box::new(output.clone()),
    }
}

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
    .expect("released job can be claimed after finishing heartbeat")
}
#[sqlx::test]
async fn member_worker_recovers_partial_staging_and_fences_old_and_cancelled_owners(pool: PgPool) {
    let (store, request) = fixture(&pool, false).await;
    let prepared = project_members(
        &request,
        &load_member_inputs(&store, &request).await.unwrap(),
        || None,
    )
    .unwrap();
    let job = store.create_member_job(&request).await.unwrap();
    let (a, b) = tokio::join!(store.claim_m1(Some(job.id)), store.claim_m1(Some(job.id)));
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_eq!(usize::from(a.is_some()) + usize::from(b.is_some()), 1);
    let old = a.or(b).unwrap();
    store
        .start_member_run(job.id, &prepared.output)
        .await
        .unwrap();
    store
        .stage_member_observations(job.id, &prepared.rows.observations[..1])
        .await
        .unwrap();
    let recorded: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
        "SELECT recorded_at FROM member_source_observation WHERE run_id=$1 LIMIT 1",
    )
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
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    assert_eq!(
        store.member_run(job.id).await.unwrap().content_hash,
        Some(prepared.output.content_hash.clone())
    );
    let kept: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
        "SELECT recorded_at FROM member_source_observation WHERE run_id=$1 LIMIT 1",
    )
    .bind(job.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(recorded, kept);
    assert!(store.claim_m1(Some(job.id)).await.unwrap().is_none());
    let mut cancelled = request.clone();
    cancelled.intent_key = "synthetic-cancelled-members".into();
    let job = store.create_member_job(&cancelled).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    stage_members(&store, job.id, &prepared).await.unwrap();
    assert_eq!(store.cancel_m1(job.id).await.unwrap().state, "cancelled");
    assert_eq!(
        store
            .commit_m1(&lease, commit(job.id, &prepared.output))
            .await
            .unwrap_err()
            .code(),
        "ownership_lost"
    );
    assert!(!store.member_run(job.id).await.unwrap().sealed);
    let mut stopped = request;
    stopped.intent_key = "synthetic-stopped-members".into();
    let job = store.create_member_job(&stopped).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let (_sender, stop) = tokio::sync::watch::channel(true);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "queued"
    );
    let lease = claim_released(&store, job.id).await;
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
}

#[sqlx::test]
async fn member_worker_shutdown_during_actual_staging_lock_releases_and_resumes(pool: PgPool) {
    let (store, request) = fixture(&pool, false).await;
    let prepared = project_members(
        &request,
        &load_member_inputs(&store, &request).await.unwrap(),
        || None,
    )
    .unwrap();
    let job = store.create_member_job(&request).await.unwrap();
    store
        .start_member_run(job.id, &prepared.output)
        .await
        .unwrap();
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM theme_member_run WHERE id=$1 FOR UPDATE")
        .bind(job.id)
        .fetch_one(&mut *blocker)
        .await
        .unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let worker_store = store.clone();
    let (sender, stop) = tokio::sync::watch::channel(false);
    let worker =
        tokio::spawn(
            async move { run_m1_owned(&worker_store, &FrozenEvidenceOnly, lease, stop).await },
        );
    tokio::time::timeout(std::time::Duration::from_secs(5),async {
        loop { let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND wait_event_type='Lock' AND query LIKE 'SELECT id FROM theme_member_run WHERE id=$1 AND NOT sealed%')").fetch_one(&pool).await.unwrap();
            if waiting { break; }tokio::task::yield_now().await;
        }
    }).await.expect("worker reaches real staging lock");
    sender.send(true).unwrap();
    let released = tokio::time::timeout(std::time::Duration::from_secs(3), worker)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(released.state, "queued");
    assert_eq!(released.checkpoint, 0);
    assert!(!store.member_run(job.id).await.unwrap().sealed);
    blocker.rollback().await.unwrap();
    let lease = claim_released(&store, job.id).await;
    let (_sender, stop) = tokio::sync::watch::channel(false);
    assert_eq!(
        run_m1_owned(&store, &FrozenEvidenceOnly, lease, stop)
            .await
            .unwrap()
            .state,
        "succeeded"
    );
}

#[sqlx::test]
async fn member_staging_is_idempotent_and_seals_only_exact_complete_output(pool: PgPool) {
    let (store, request) = fixture(&pool, false).await;
    let input = load_member_inputs(&store, &request).await.unwrap();
    let prepared = project_members(&request, &input, || None).unwrap();
    assert!(!prepared.rows.members.is_empty());
    let (a, b) = tokio::join!(
        store.create_member_job(&request),
        store.create_member_job(&request)
    );
    let job = a.unwrap();
    assert_eq!(job.id, b.unwrap().id);
    let mut different = request.clone();
    different.retry.max_attempts += 1;
    assert!(store.create_member_job(&different).await.is_err());
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    let started = store
        .start_member_run(job.id, &prepared.output)
        .await
        .unwrap();
    assert!(started.validate_read(&request.evaluation_context).is_err());
    assert!(
        store
            .commit_m1(&lease, commit(job.id, &prepared.output))
            .await
            .is_err()
    );
    assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 0);
    for _ in 0..2 {
        store
            .stage_member_observations(job.id, &prepared.rows.observations)
            .await
            .unwrap();
        store
            .stage_member_pool(job.id, &prepared.rows.frozen)
            .await
            .unwrap();
    }
    let mut wrong_links = prepared.rows.links.clone();
    wrong_links[0].source_hash = "f".repeat(64);
    assert!(
        store
            .stage_member_links(job.id, &wrong_links)
            .await
            .is_err()
    );
    store
        .stage_member_links(job.id, &prepared.rows.links)
        .await
        .unwrap();
    store
        .stage_member_results(job.id, &prepared.rows.members)
        .await
        .unwrap();
    store
        .stage_member_results(job.id, &prepared.rows.members)
        .await
        .unwrap();
    let mut changed = prepared.rows.members.clone();
    changed[0].reasons.push("changed_synthetic_result".into());
    assert!(store.stage_member_results(job.id, &changed).await.is_err());
    let completed = store
        .commit_m1(&lease, commit(job.id, &prepared.output))
        .await
        .unwrap();
    assert_eq!(completed.state, "succeeded");
    assert_eq!(completed.checkpoint, 1);
    let sealed = store.member_run(job.id).await.unwrap();
    sealed.validate_read(&request.evaluation_context).unwrap();
    assert_eq!(
        sealed.content_hash.as_deref(),
        Some(prepared.output.content_hash.as_str())
    );
    let receipt =
        sqlx::query("SELECT member_run_id,generation FROM m1_committed_unit WHERE job_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(receipt.get::<Uuid, _>("member_run_id"), job.id);
    assert!(
        store
            .stage_member_results(job.id, &prepared.rows.members)
            .await
            .is_err()
    );
    let mut repeated = request.clone();
    repeated.intent_key = "synthetic-independent-intent".into();
    let second = store.create_member_job(&repeated).await.unwrap();
    let second_output = project_members(
        &repeated,
        &load_member_inputs(&store, &repeated).await.unwrap(),
        || None,
    )
    .unwrap();
    assert_eq!(
        prepared.output.content_hash,
        second_output.output.content_hash
    );
    stage_members(&store, second.id, &second_output)
        .await
        .unwrap();
    let lease = store.claim_m1(Some(second.id)).await.unwrap().unwrap();
    store
        .commit_m1(&lease, commit(second.id, &second_output.output))
        .await
        .unwrap();
    assert_eq!(
        store
            .sealed_report(request.freeze_report_id)
            .await
            .unwrap()
            .content_hash,
        input.freeze.content_hash
    );
    assert_eq!(
        store
            .theme_run(request.evidence_run_id)
            .await
            .unwrap()
            .content_hash,
        input.source.content_hash
    );
}

#[sqlx::test]
async fn equal_count_different_member_content_cannot_be_published(pool: PgPool) {
    let (store, request) = fixture(&pool, false).await;
    let prepared = project_members(
        &request,
        &load_member_inputs(&store, &request).await.unwrap(),
        || None,
    )
    .unwrap();
    let job = store.create_member_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    store
        .start_member_run(job.id, &prepared.output)
        .await
        .unwrap();
    store
        .stage_member_observations(job.id, &prepared.rows.observations)
        .await
        .unwrap();
    store
        .stage_member_pool(job.id, &prepared.rows.frozen)
        .await
        .unwrap();
    store
        .stage_member_links(job.id, &prepared.rows.links)
        .await
        .unwrap();
    let mut wrong = prepared.rows.members.clone();
    wrong[0].reasons.push("same_count_different_payload".into());
    store.stage_member_results(job.id, &wrong).await.unwrap();
    assert!(
        store
            .commit_m1(&lease, commit(job.id, &prepared.output))
            .await
            .is_err()
    );
    assert!(!store.member_run(job.id).await.unwrap().sealed);
    let receipts: i64 =
        sqlx::query_scalar("SELECT count(*) FROM m1_committed_unit WHERE job_id=$1")
            .bind(job.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(receipts, 0);
    assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 0);
    let mut corrupted = prepared.output.clone();
    corrupted.summary.counts.core += 1;
    assert!(store.start_member_run(job.id, &corrupted).await.is_err());
}

#[sqlx::test]
async fn unmapped_discovery_is_a_sealed_empty_success(pool: PgPool) {
    let (store, request) = fixture(&pool, true).await;
    let prepared = project_members(
        &request,
        &load_member_inputs(&store, &request).await.unwrap(),
        || None,
    )
    .unwrap();
    assert!(prepared.rows.members.is_empty());
    assert_eq!(prepared.rows.observations.len(), 1);
    let job = store.create_member_job(&request).await.unwrap();
    stage_members(&store, job.id, &prepared).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    store
        .commit_m1(&lease, commit(job.id, &prepared.output))
        .await
        .unwrap();
    let out = store.member_run(job.id).await.unwrap();
    assert!(out.sealed);
    assert_eq!(out.expected_members, 0);
}

#[sqlx::test]
async fn member_cli_generates_frozen_request_runs_without_sources_and_requires_context(
    pool: PgPool,
) {
    use sqlx::ConnectOptions;
    use std::process::Command;
    let (store, request) = fixture(&pool, false).await;
    let rules = Command::new(env!("CARGO_BIN_EXE_dx"))
        .env_remove("DATABASE_URL")
        .current_dir(std::env::temp_dir())
        .arg("member-rules")
        .output()
        .unwrap();
    assert!(rules.status.success());
    let rules: serde_json::Value = serde_json::from_slice(&rules.stdout).unwrap();
    assert_eq!(rules["rule_hash"], request.rules.content_hash().unwrap());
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
    let evidence = request.evidence_run_id.to_string();
    let freeze = request.freeze_report_id.to_string();
    let evaluation = request.evaluation_report_id.to_string();
    let generated = invoke(&[
        "member-request",
        "--intent-key",
        "synthetic-cli-members",
        "--evidence-run-id",
        &evidence,
        "--theme-id",
        &request.theme_id,
        "--freeze-report-id",
        &freeze,
        "--evaluation-report-id",
        &evaluation,
    ]);
    assert!(
        generated.status.success(),
        "{}",
        String::from_utf8_lossy(&generated.stderr)
    );
    let generated_request: MemberRunRequest = serde_json::from_slice(&generated.stdout).unwrap();
    assert_eq!(
        generated_request.business_hash().unwrap(),
        request.business_hash().unwrap()
    );
    assert!(!String::from_utf8_lossy(&generated.stdout).contains("postgres://"));
    let path = std::env::temp_dir().join(format!("dx-member-cli-{}.json", Uuid::new_v4()));
    std::fs::write(&path, &generated.stdout).unwrap();
    let queued = invoke(&["members", path.to_str().unwrap()]);
    assert!(queued.status.success());
    let queued: serde_json::Value = serde_json::from_slice(&queued.stdout).unwrap();
    let id = queued["job"]["id"].as_str().unwrap();
    let as_of = request.evaluation_context.as_of.to_rfc3339();
    let manifest = request.evaluation_context.input_manifest_id.to_string();
    let args = [
        "member-result",
        id,
        "--as-of",
        &as_of,
        "--mode",
        "exploratory",
        "--input-manifest-id",
        &manifest,
    ];
    assert!(!invoke(&args).status.success());
    let done = invoke(&["members", path.to_str().unwrap(), "--run"]);
    assert!(
        done.status.success(),
        "{}",
        String::from_utf8_lossy(&done.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&done.stdout).unwrap();
    assert_eq!(result["job"]["state"], "succeeded");
    assert!(result["result"]["sealed"].as_bool().unwrap());
    let read = invoke(&args);
    assert!(read.status.success());
    let read: serde_json::Value = serde_json::from_slice(&read.stdout).unwrap();
    assert_eq!(read["content_hash"], result["result"]["content_hash"]);
    let repeated = invoke(&["members", path.to_str().unwrap(), "--run"]);
    assert!(repeated.status.success());
    assert!(
        !invoke(&[
            "member-result",
            id,
            "--as-of",
            "2000-01-01T00:00:00Z",
            "--mode",
            "exploratory",
            "--input-manifest-id",
            &manifest
        ])
        .status
        .success()
    );
    let mut cancelled = generated_request;
    cancelled.intent_key = "synthetic-cli-cancelled".into();
    let job = store.create_member_job(&cancelled).await.unwrap();
    store.cancel_m1(job.id).await.unwrap();
    std::fs::write(&path, serde_json::to_vec(&cancelled).unwrap()).unwrap();
    assert!(
        !invoke(&["members", path.to_str().unwrap(), "--run"])
            .status
            .success()
    );
    std::fs::remove_file(path).unwrap();
}

#[sqlx::test]
async fn completed_responsive_result_seals_but_partial_control_cannot_publish(pool: PgPool) {
    // Synthetic storage contract fixture. Statistical correctness is covered by member_null tests.
    use dx::domain::{
        member_pools::{Confirmation, ConfirmationBasis},
        member_result::MemberCounts,
        member_state::MemberRole,
    };
    let (store, request) = fixture(&pool, false).await;
    let mut prepared = project_members(
        &request,
        &load_member_inputs(&store, &request).await.unwrap(),
        || None,
    )
    .unwrap();
    let member = &mut prepared.rows.members[0];
    member.membership = MemberRole::Responsive;
    member.valid_from = Some(request.evaluation_context.as_of);
    member.confirmations = vec![Confirmation {
        confirmed_at: request.evaluation_context.as_of,
        basis: ConfirmationBasis::Responsive {
            validation_hash: "a".repeat(64),
            session_date: request.evaluation_context.as_of.date_naive(),
        },
    }];
    member.core = None;
    let response = member.response.as_mut().unwrap();
    response.passed = true;
    response.max_statistic_tail = Some("0.001".into());
    response.observation.status = "qualified".into();
    response.observation.complete_observations = 20;
    response.observation.correlation = Some("0.9".into());
    let mut summary = prepared.output.summary.clone();
    summary.counts = MemberCounts::from_rows(&prepared.rows.members);
    summary.null.status = "complete".into();
    summary.null.completed = 999;
    let output = MemberOutputManifest::new(
        &request,
        &prepared.rows,
        prepared.output.frozen_context.clone(),
        summary.clone(),
    )
    .unwrap();
    prepared.output = output;
    let job = store.create_member_job(&request).await.unwrap();
    let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
    stage_members(&store, job.id, &prepared).await.unwrap();
    assert_eq!(
        store
            .commit_m1(&lease, commit(job.id, &prepared.output))
            .await
            .unwrap()
            .state,
        "succeeded"
    );
    assert!(store.member_run(job.id).await.unwrap().sealed);
    for (suffix, status, completed) in [
        ("partial", "incomplete", 998),
        ("false-complete", "complete", 998),
        ("false-status", "incomplete", 999),
    ] {
        let mut partial_request = request.clone();
        partial_request.intent_key = format!("synthetic-null-{suffix}");
        summary.null.status = status.into();
        summary.null.completed = completed;
        prepared.output = MemberOutputManifest::new(
            &partial_request,
            &prepared.rows,
            prepared.output.frozen_context.clone(),
            summary.clone(),
        )
        .unwrap();
        let job = store.create_member_job(&partial_request).await.unwrap();
        let lease = store.claim_m1(Some(job.id)).await.unwrap().unwrap();
        stage_members(&store, job.id, &prepared).await.unwrap();
        let err = store
            .commit_m1(&lease, commit(job.id, &prepared.output))
            .await
            .unwrap_err();
        let dx::application::error::AppError::Storage { code, retryable } = err else {
            panic!("expected SQL constraint rejection");
        };
        assert_eq!(code, "23514");
        assert!(!retryable);
        assert!(!store.member_run(job.id).await.unwrap().sealed);
        assert_eq!(store.m1_job(job.id).await.unwrap().checkpoint, 0);
        let receipts: i64 =
            sqlx::query_scalar("SELECT count(*) FROM m1_committed_unit WHERE job_id=$1")
                .bind(job.id)
                .fetch_one(&pool)
                .await
                .unwrap();
        assert_eq!(receipts, 0);
    }
}
