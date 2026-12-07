//! Actual competing Starts reuse the existing frozen source data and original read path.
use chrono::{DateTime, Duration, Utc};
use dx::{
    application::{
        error::AppError,
        validation_first_evaluation::{
            ValidationFirstAction, ValidationFirstEvaluationQuery,
            ValidationFirstEvaluationRepository,
        },
        validation_first_record::ValidationFirstScan,
        validation_manifest::{ValidationModelAlternative, ValidationScenarioKind},
        validation_observation_scope::ValidationObservationKey,
        validation_protocol::ValidationProtocolRequest,
        validation_registration::{
            ValidationRegistrationRepository, ValidationRegistrationRequest,
        },
        validation_registration_scope::{
            ValidationRegistrationScopeQuery, ValidationRegistrationScopeRepository,
        },
        validation_sources::ValidationSourceSelection,
    },
    domain::validation_holdout::ValidationHoldoutReason,
    infrastructure::facts::PgStore,
};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, PgPool, postgres::PgPoolOptions};
use std::{
    collections::BTreeSet,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration as Wait,
};
use tokio::sync::Notify;
use uuid::Uuid;

pub(super) async fn state(pool: &PgPool, id: Uuid) -> Vec<Value> {
    let mut all = Vec::new();
    for table in [
        "validation_observation_inventory",
        "validation_observation_source",
        "validation_observation",
        "validation_holdout_scan",
        "validation_holdout_start",
        "validation_exposure_source",
        "validation_exposure_use",
        "validation_exposure_overlap",
        "validation_holdout_child",
    ] {
        let rows: Vec<Value> = sqlx::query_scalar(AssertSqlSafe(format!("SELECT to_jsonb(t) FROM {table} t WHERE job_id=$1 ORDER BY to_jsonb(t)::text COLLATE \"C\"")))
            .bind(id).fetch_all(pool).await.unwrap();
        all.push(json!(rows));
    }
    all
}

// Start currently completes three real read transactions: original registration,
// original scopes, then the complete history snapshot. Gate release of that last
// connection, before the short write transaction can acquire it. SQL/results are
// unchanged. If that ordering changes, the required stale-version rejection below
// fails rather than allowing a freshly scanned history to masquerade as this race.
pub(super) struct PreparedGate {
    pub(super) pool: PgPool,
    pub(super) reached: Arc<Notify>,
    pub(super) release: Arc<Notify>,
    pub(super) commits: Arc<AtomicUsize>,
}
impl PreparedGate {
    pub(super) async fn new(observer: &PgPool) -> Self {
        let reached = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let commits = Arc::new(AtomicUsize::new(0));
        let (ready, open, count, observer_pool) = (
            reached.clone(),
            release.clone(),
            commits.clone(),
            observer.clone(),
        );
        let pool = PgPoolOptions::new().max_connections(1).acquire_timeout(Wait::from_secs(300))
            .after_release(move |_, _| {
                let (ready, open, count, observer) =
                    (ready.clone(), open.clone(), count.clone(), observer_pool.clone());
                Box::pin(async move {
                    if count.load(Ordering::SeqCst) < 3 {
                        let committed: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE datname=current_database() AND application_name='dx-first-prepared-race' AND state='idle' AND query='COMMIT')")
                            .fetch_one(&observer).await?;
                        if committed && count.fetch_add(1, Ordering::SeqCst) == 2 {
                            ready.notify_one();
                            open.notified().await;
                        }
                    }
                    Ok(true)
                })
            })
            .connect_with((*observer.connect_options()).clone().application_name("dx-first-prepared-race"))
            .await.unwrap();
        Self {
            pool,
            reached,
            release,
            commits,
        }
    }
}
impl Drop for PreparedGate {
    fn drop(&mut self) {
        self.release.notify_one();
    }
}

pub(super) fn query(job_id: Uuid) -> ValidationFirstEvaluationQuery {
    ValidationFirstEvaluationQuery {
        job_id,
        action: ValidationFirstAction::Start,
        reserved_bytes: 0,
        previous_source_bytes: 0,
        previous_visits: 0,
        timeout_seconds: 300,
    }
}
pub(super) async fn revision(pool: &PgPool) -> i64 {
    sqlx::query_scalar("SELECT revision FROM validation_history_revision WHERE singleton")
        .fetch_one(pool)
        .await
        .unwrap()
}
fn window(
    request: &mut ValidationProtocolRequest,
    start: Option<DateTime<Utc>>,
    end: Option<DateTime<Utc>>,
) {
    let change = |p: &mut dx::domain::research_request::ResearchPartitions| {
        if let Some(start) = start {
            p.test.start = start;
        }
        if let Some(end) = end {
            p.test.end = end;
        }
    };
    for fold in &mut request.manifest.folds {
        change(&mut fold.partitions);
    }
    for scenario in &mut request.manifest.scenarios {
        let source = match &mut scenario.evaluation {
            ValidationScenarioKind::Main { source } => Some(source),
            ValidationScenarioKind::TrainingWindow {
                source, partitions, ..
            } => {
                change(partitions);
                Some(source)
            }
            ValidationScenarioKind::ModelVersion {
                alternative: ValidationModelAlternative::Selected { source },
                ..
            } => Some(source),
            _ => None,
        };
        if let Some(source) = source
            && let ValidationSourceSelection::RegisteredRun { research, .. } = source.as_mut()
        {
            change(&mut research.partitions);
        }
    }
}

pub(super) async fn exercise(
    pool: &PgPool,
    left: ValidationProtocolRequest,
    mut right: ValidationProtocolRequest,
    original: &[ValidationObservationKey],
) {
    let phase_clock = std::time::Instant::now();
    println!("competition phase: begin pid={}", std::process::id());
    let dates: Vec<_> = original
        .iter()
        .map(|k| k.session_date)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    assert!(
        dates.len() >= 2,
        "actual source must contain two distinct protected dates"
    );
    let midnight =
        |date: chrono::NaiveDate| date.and_hms_opt(0, 0, 0).unwrap().and_utc() - Duration::hours(8);
    // A proper subset has a different complete scope hash, but still competes
    // for its shared observations. Reuse the actual two-day source rather than
    // rebuilding upstream merely to create a third date.
    window(&mut right, Some(midnight(dates[1])), None);
    let store = PgStore::for_fixtures(pool.clone());
    let mut parents = Vec::new();
    let mut scopes = Vec::new();
    for request in [&left, &right] {
        let registered = store
            .create_validation_job(
                ValidationRegistrationRequest {
                    request,
                    reserved_bytes: 0,
                    previous_source_bytes: 0,
                    previous_visits: 0,
                },
                &|| Ok(()),
            )
            .await
            .unwrap();
        let scope = store
            .validation_registration_scopes(
                ValidationRegistrationScopeQuery {
                    registration: &registered,
                    reserved_bytes: 0,
                    previous_source_bytes: registered.source_bytes_used(),
                    previous_visits: registered.reference_visits(),
                    timeout_seconds: 300,
                },
                &|| Ok(()),
            )
            .await
            .unwrap();
        parents.push(registered.job().id);
        scopes.push(scope.all_test().observations().to_vec());
    }
    let shared: Vec<_> = scopes[0]
        .iter()
        .filter(|k| scopes[1].contains(k))
        .cloned()
        .collect();
    assert!(!shared.is_empty() && shared.len() < scopes[0].len());
    assert_eq!(shared, scopes[1]);
    assert!(
        scopes
            .iter()
            .all(|s| s.iter().all(|k| original.contains(k)))
    );
    println!(
        "competition phase: actual parent registration/scopes ready {:.3}s",
        phase_clock.elapsed().as_secs_f64()
    );
    let (left_id, right_id) = (parents[0], parents[1]);
    let before = revision(pool).await;
    let untouched = state(pool, right_id).await;
    assert!(
        untouched
            .iter()
            .all(|rows| rows.as_array().unwrap().is_empty())
    );
    let gate = PreparedGate::new(pool).await;
    let reader = PgStore::for_fixtures(gate.pool.clone());
    let mut pending = tokio::spawn(async move {
        reader
            .validation_first_evaluation(query(right_id), &|| Ok(()))
            .await
    });
    tokio::select! {
        _ = gate.reached.notified() => {},
        result = &mut pending => panic!("competing Start ended before prepared snapshot gate: {}", result.unwrap().map(|_| "unexpected success".to_owned()).unwrap_or_else(|e| e.code().to_owned())),
        _ = tokio::time::sleep(Wait::from_secs(300)) => panic!("prepared snapshot gate not reached"),
    }
    println!(
        "competition phase: right full scan gated {:.3}s",
        phase_clock.elapsed().as_secs_f64()
    );
    assert_eq!(gate.commits.load(Ordering::SeqCst), 3);
    assert_eq!(revision(pool).await, before);
    assert_eq!(state(pool, right_id).await, untouched);
    let winner_started = std::time::Instant::now();
    println!(
        "competition phase: left Start begins {:.3}s",
        phase_clock.elapsed().as_secs_f64()
    );
    let winner = store
        .validation_first_evaluation(query(left_id), &|| Ok(()))
        .await;
    println!(
        "competition phase: left Start ended {:.3}s; elapsed {:.3}s; result={}",
        phase_clock.elapsed().as_secs_f64(),
        winner_started.elapsed().as_secs_f64(),
        winner.as_ref().map(|_| "ok").unwrap_or_else(|e| e.code())
    );
    let winner = winner.unwrap();
    let saved = state(pool, left_id).await;
    assert_eq!(revision(pool).await, before + 1);
    assert!(
        !winner.record().ledger().content()["uses"]
            .as_array()
            .unwrap()
            .iter()
            .any(|u| u["reservation_job_id"] == right_id.to_string())
    );
    let winner_reserved_at = winner.record().clocks().reserved_at();
    drop(winner);
    gate.release.notify_one();
    let failure = pending.await.unwrap().unwrap_err();
    assert!(
        matches!(failure, AppError::Storage { ref code, .. } if code == "40001"),
        "{failure:?}"
    );
    gate.pool.close().await;
    assert_eq!(state(pool, right_id).await, untouched);
    assert_eq!(state(pool, left_id).await, saved);
    assert_eq!(revision(pool).await, before + 1);
    println!(
        "competition phase: right stale rejected; retry begins {:.3}s",
        phase_clock.elapsed().as_secs_f64()
    );
    let retry = store
        .validation_first_evaluation(query(right_id), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(revision(pool).await, before + 2);
    let uses = retry.record().ledger().content()["uses"]
        .as_array()
        .unwrap();
    let matching: Vec<_> = uses
        .iter()
        .enumerate()
        .filter(|(_, u)| u["reservation_job_id"] == left_id.to_string())
        .collect();
    assert_eq!(matching.len(), 1);
    let (index, reservation) = matching[0];
    assert_eq!(reservation["facts"]["kind"], "evaluation_reservation");
    assert_eq!(reservation["facts"]["shared_observations"], shared.len());
    assert_eq!(
        reservation["observations"],
        serde_json::to_value(&shared).unwrap()
    );
    assert_eq!(reservation["facts"]["used_at"], json!(winner_reserved_at));
    assert!(
        retry
            .assessment()
            .rules()
            .reasons
            .contains(&ValidationHoldoutReason::CompetingReservation { record: index })
    );
    let ValidationFirstScan::Recorded { document, .. } = retry.record().scan() else {
        panic!("actual scan required")
    };
    assert!(
        document.content()["snapshot_read_at"]
            .as_str()
            .unwrap()
            .parse::<DateTime<Utc>>()
            .unwrap()
            >= winner_reserved_at
    );
    assert_eq!(state(pool, left_id).await, saved);
    println!(
        "actual different-parent competition: {}/{} complete Test observations, {} shared; stale Start rejected40001 with no partial rows/revision, full rescan preserved winning reservation and original first",
        scopes[0].len(),
        scopes[1].len(),
        shared.len()
    );
}
