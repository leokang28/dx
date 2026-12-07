//! Synthetic real M0–M4 products; schema facts do not grant child ownership or research eligibility.
use super::*;
use dx::application::{
    comparison_queries::{ComparisonQueryRepository, ComparisonReadContext, ComparisonViewRequest},
    comparison_runs::ComparisonRepository,
    research_runs::ResearchRepository,
    validation_manifest::{
        ValidationManifest, ValidationModelAlternative, ValidationScenario, ValidationScenarioKind,
    },
    validation_parent_plan::ValidationParentPlan,
    validation_protocol::ValidationProtocolRequest,
    validation_sources::{ValidationComparisonTemplate, ValidationSourceSelection},
};
use dx::domain::{
    comparison_rules::ComparisonThreshold,
    research_request::{ResearchComparison, ResearchRunRequest},
    validation_scope::{ValidationComponent, ValidationFold},
};
use serde_json::{Value, json};
use sqlx::{AssertSqlSafe, Postgres, Transaction};
use std::collections::BTreeMap;

fn value(v: &impl serde::Serialize) -> Value {
    serde_json::to_value(v).unwrap()
}

pub(super) async fn ready(
    pool: &PgPool,
) -> (
    PgStore,
    Uuid,
    ValidationProtocolRequest,
    ComparisonReadContext,
) {
    let pool = pool.clone();
    tokio::spawn(async move {
        let (store, mut comparison) = super::comparison_registration::ready(&pool).await;
        let research = store
            .research_registration(comparison.original.job_id)
            .await
            .unwrap()
            .request;
        comparison.retry.lease_seconds = 300;
        let id = store.create_comparison_job(&comparison).await.unwrap().id;
        let (_sender, stop) = watch::channel(false);
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
            .await
            .unwrap();
        assert_eq!(store.m1_job(id).await.unwrap().state, "succeeded");
        let view = store
            .comparison_view(&ComparisonViewRequest {
                job_id: id,
                read_as_of: sqlx::query_scalar("SELECT clock_timestamp()")
                    .fetch_one(&pool)
                    .await
                    .unwrap(),
                through_units: None,
            })
            .await
            .unwrap();
        let manifest_id = sqlx::query_scalar("SELECT manifest_id FROM m1_job WHERE id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap();
        let source = |mut research: ResearchRunRequest, key: &str| {
            research.intent_key = format!("synthetic-schema-{key}-research");
            ValidationSourceSelection::RegisteredRun {
                research: Box::new(research),
                research_build_fingerprint: dx::BUILD_FINGERPRINT.into(),
                comparison: Box::new(ValidationComparisonTemplate {
                    intent_key: format!("synthetic-schema-{key}-comparison"),
                    score_threshold: comparison.score_threshold.clone(),
                    outcome_event: comparison.outcome_event.clone(),
                    rules: comparison.rules.clone(),
                    retry: comparison.retry.clone(),
                }),
                comparison_build_fingerprint: dx::BUILD_FINGERPRINT.into(),
            }
        };
        let mut window = research.clone();
        window.partitions.train.start -= chrono::Duration::days(1);
        let manifest = ValidationManifest {
            target: research.target.clone(),
            track: research.track,
            components: ValidationComponent::ALL,
            folds: vec![ValidationFold {
                fold_id: "fold".into(),
                partitions: research.partitions.clone(),
            }],
            final_holdout_fold_id: "fold".into(),
            scenarios: vec![
                ValidationScenario {
                    scenario_id: "main".into(),
                    fold_id: "fold".into(),
                    evaluation: ValidationScenarioKind::Main {
                        source: Box::new(source(research, "main")),
                    },
                },
                ValidationScenario {
                    scenario_id: "threshold".into(),
                    fold_id: "fold".into(),
                    evaluation: ValidationScenarioKind::Threshold {
                        main_scenario_id: "main".into(),
                        score_threshold: ComparisonThreshold {
                            comparison: ResearchComparison::Ge,
                            threshold: "0.6".into(),
                        },
                    },
                },
                ValidationScenario {
                    scenario_id: "window".into(),
                    fold_id: "fold".into(),
                    evaluation: ValidationScenarioKind::TrainingWindow {
                        main_scenario_id: "main".into(),
                        partitions: window.partitions.clone(),
                        source: Box::new(source(window, "window")),
                    },
                },
                ValidationScenario {
                    scenario_id: "alternative".into(),
                    fold_id: "fold".into(),
                    evaluation: ValidationScenarioKind::ModelVersion {
                        main_scenario_id: "main".into(),
                        alternative: ValidationModelAlternative::NoAlternativeSelected {},
                    },
                },
            ],
        };
        let request = super::validation_planning_inventory::protocol(&manifest)
            .normalized()
            .unwrap();
        (store, manifest_id, request, view.context)
    })
    .await
    .unwrap()
}

pub(super) async fn alternate_review(
    store: &PgStore,
    pool: &PgPool,
    original: Uuid,
) -> ComparisonReadContext {
    let (store, pool) = (store.clone(), pool.clone());
    tokio::spawn(async move {
        let mut request = store
            .comparison_registration(original)
            .await
            .unwrap()
            .request()
            .clone();
        request.intent_key = "synthetic-schema-alternate-review".into();
        let id = store.create_comparison_job(&request).await.unwrap().id;
        let (_sender, stop) = watch::channel(false);
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(id))
            .await
            .unwrap();
        assert_eq!(store.m1_job(id).await.unwrap().state, "succeeded");
        store
            .comparison_view(&ComparisonViewRequest {
                job_id: id,
                read_as_of: sqlx::query_scalar("SELECT clock_timestamp()")
                    .fetch_one(&pool)
                    .await
                    .unwrap(),
                through_units: None,
            })
            .await
            .unwrap()
            .context
    })
    .await
    .unwrap()
}

#[derive(Clone)]
pub(super) struct Registration {
    pub(super) payload: Value,
    pub(super) plan: Value,
}
impl Registration {
    fn new(request: &ValidationProtocolRequest, key: &str) -> Self {
        let mut request = request.clone();
        request.intent_key = format!("synthetic-schema-parent-{key}");
        let request = request.normalized().unwrap();
        let plan =
            ValidationParentPlan::new(&request, dx::BUILD_FINGERPRINT, 0, 0, &|| Ok(())).unwrap();
        Self {
            payload: value(&request),
            plan: value(&plan),
        }
    }
    fn sources(&self) -> i32 {
        self.plan["stages"].as_array().unwrap().len() as i32 - 1
    }
}

#[derive(Clone, Copy, Default)]
pub(super) enum Fault {
    #[default]
    None,
    MissingIntent,
    MissingScenario,
    MissingStatistics,
    MissingChild,
    ImmediateSourceFk,
    ChildBuild,
    ChildBody,
    ExtraReviewChild,
}

pub(super) async fn insert(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    manifest: Uuid,
    r: &Registration,
    fault: Fault,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) VALUES($1,'research_validation',$2,$3,$4,$5,$6,$7,clock_timestamp()+interval '1 hour')")
        .bind(id).bind(r.payload["intent_key"].as_str().unwrap()).bind(r.plan["protocol_hash"].as_str().unwrap())
        .bind(manifest).bind(&r.payload["retry"]).bind(r.plan["build_fingerprint"].as_str().unwrap()).bind(r.sources()+1).execute(&mut **tx).await?;
    if matches!(fault, Fault::MissingIntent) {
        return Ok(());
    }
    sqlx::query("INSERT INTO validation_intent(job_id,protocol_hash,payload,parent_plan,plan_hash,expected_scenarios,expected_sources,coordination_units,statistics_capacity) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
        .bind(id).bind(r.plan["protocol_hash"].as_str().unwrap()).bind(&r.payload).bind(&r.plan)
        .bind(r.plan["content_hash"].as_str().unwrap()).bind(r.payload["manifest"]["scenarios"].as_array().unwrap().len() as i32)
        .bind(r.sources()).bind(r.plan["coordination_units_upper_bound"].as_i64().unwrap() as i32)
        .bind(r.plan["statistics_unit_capacity"].as_i64().unwrap() as i32).execute(&mut **tx).await?;
    for (n, s) in r.payload["manifest"]["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        if matches!(fault, Fault::MissingScenario) && s["scenario_id"] == "alternative" {
            continue;
        }
        let mapped = &r.plan["scenarios"][n]["binding"];
        sqlx::query("INSERT INTO validation_scenario(job_id,ordinal,scenario_id,fold_id,kind,binding,source_ordinal,main_scenario_id,declaration) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)")
            .bind(id).bind(n as i32).bind(s["scenario_id"].as_str().unwrap()).bind(s["fold_id"].as_str().unwrap())
            .bind(s["evaluation"]["kind"].as_str().unwrap()).bind(mapped["kind"].as_str().unwrap())
            .bind(mapped["source_index"].as_i64().map(|x| x as i32)).bind(s["evaluation"]["main_scenario_id"].as_str()).bind(s)
            .execute(&mut **tx).await?;
    }
    if matches!(fault, Fault::ImmediateSourceFk) {
        sqlx::query("SET CONSTRAINTS validation_scenario_source_fk IMMEDIATE")
            .execute(&mut **tx)
            .await?;
    }
    for s in r.plan["stages"].as_array().unwrap() {
        if matches!(fault, Fault::MissingStatistics) && s["work"]["kind"] == "statistics" {
            continue;
        }
        let work = &s["work"];
        let reference = work["coordination"]["comparison"]["job_id"]
            .as_str()
            .map(|v| v.parse::<Uuid>().unwrap());
        sqlx::query("INSERT INTO validation_stage(job_id,ordinal,kind,scenario_id,source_mode,referenced_comparison_id,content_hash,content) VALUES($1,$2,$3,$4,$5,$6,$7,$8)")
            .bind(id).bind(s["ordinal"].as_i64().unwrap() as i32).bind(work["kind"].as_str().unwrap())
            .bind(work["scenario_id"].as_str()).bind(work["coordination"]["mode"].as_str()).bind(reference)
            .bind(s["content_hash"].as_str().unwrap()).bind(s).execute(&mut **tx).await?;
    }
    for (n, s) in r.payload["manifest"]["scenarios"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
    {
        if r.plan["scenarios"][n]["binding"]["kind"] != "actual" {
            continue;
        }
        let source = if s["evaluation"]["kind"] == "model_version" {
            &s["evaluation"]["alternative"]["source"]
        } else {
            &s["evaluation"]["source"]
        };
        if source["mode"] != "registered_run" && !matches!(fault, Fault::ExtraReviewChild) {
            continue;
        }
        for (kind, body_key, build_key) in [
            (
                "research_experiment",
                "research",
                "research_build_fingerprint",
            ),
            (
                "research_comparison",
                "comparison",
                "comparison_build_fingerprint",
            ),
        ] {
            if matches!(fault, Fault::MissingChild) && n == 0 && kind == "research_comparison" {
                continue;
            }
            let mut body = source[body_key].clone();
            let mut build = source[build_key]
                .as_str()
                .unwrap_or(dx::BUILD_FINGERPRINT)
                .to_owned();
            if matches!(fault, Fault::ExtraReviewChild) {
                body = json!({"intent_key":"synthetic-forbidden-review-child"});
            }
            if matches!(fault, Fault::ChildBuild) {
                build = "a".repeat(64);
            }
            if matches!(fault, Fault::ChildBody) {
                body["extra"] = json!(true);
            }
            sqlx::query("INSERT INTO validation_child_reservation(job_id,source_ordinal,kind,intent_key,build_fingerprint,declaration,reserved_at) VALUES($1,$2,$3,$4,$5,$6,'1970-01-01T00:00:00Z')")
                .bind(id).bind(r.plan["scenarios"][n]["binding"]["source_index"].as_i64().unwrap() as i32).bind(kind)
                .bind(body["intent_key"].as_str().unwrap()).bind(build).bind(&body).execute(&mut **tx).await?;
        }
    }
    Ok(())
}

async fn register(
    pool: &PgPool,
    manifest: Uuid,
    r: &Registration,
    fault: Fault,
) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await?;
    if let Err(e) = insert(&mut tx, id, manifest, r, fault).await {
        tx.rollback().await?;
        return Err(e);
    }
    tx.commit().await?;
    Ok(id)
}

fn code(error: sqlx::Error, expected: &str) {
    assert_eq!(
        error.as_database_error().and_then(|e| e.code()).as_deref(),
        Some(expected),
        "{error}"
    );
}
async fn rejected(pool: &PgPool, manifest: Uuid, r: &Registration, fault: Fault, expected: &str) {
    code(
        register(pool, manifest, r, fault).await.unwrap_err(),
        expected,
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM m1_job WHERE intent_key=$1")
        .bind(r.payload["intent_key"].as_str().unwrap())
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(count, 0, "rejected registration left a parent");
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM m1_intent_reservation WHERE intent_key=$1"
        )
        .bind(r.payload["intent_key"].as_str().unwrap())
        .fetch_one(pool)
        .await
        .unwrap(),
        0,
        "rejected registration left a generic parent intent reservation"
    );
    // Table names below are fixed test-owned literals.
    for table in [
        "validation_intent",
        "validation_scenario",
        "validation_stage",
        "validation_child_reservation",
    ] {
        let count: i64 = sqlx::query_scalar(AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
            .fetch_one(pool)
            .await
            .unwrap();
        assert_eq!(count, 0, "rejected registration left {table}");
    }
}

type Snapshot = BTreeMap<String, (i64, Vec<String>)>;
async fn old_rows(pool: &PgPool) -> Snapshot {
    let tables: Vec<(String,i64)> = sqlx::query_as("SELECT c.relname,c.oid::bigint FROM pg_class c JOIN pg_namespace n ON c.relnamespace=n.oid WHERE n.nspname='public' AND c.relkind='r' AND c.relname<>'_sqlx_migrations' AND c.relname NOT LIKE 'validation_%' ORDER BY c.relname")
        .fetch_all(pool).await.unwrap();
    let mut snapshot = BTreeMap::new();
    for (name, oid) in tables {
        assert!(name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'));
        // The catalog identifier is restricted above and quoted; no user input enters SQL.
        let rows = sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT to_jsonb(t)::text FROM \"{name}\" t ORDER BY to_jsonb(t)::text COLLATE \"C\""
        )))
        .fetch_all(pool)
        .await
        .unwrap();
        snapshot.insert(name, (oid, rows));
    }
    snapshot
}

#[sqlx::test(migrations = false)]
async fn validation_schema_atomic_complete_inventory_constraints_and_immutable_facts(pool: PgPool) {
    // This test pins the already accepted declaration-only schema38 contract.
    migrate_through(&pool, 38).await;
    let (store, manifest, request, review) = ready(&pool).await;
    let alternate = alternate_review(&store, &pool, review.job_id).await;
    super::validation_retrospective_sources::assert_protocol(
        &pool, &store, &request, &review, &alternate,
    )
    .await;
    let before = old_rows(&pool).await;
    let r = Registration::new(&request, "registered");
    for fault in [
        Fault::MissingIntent,
        Fault::MissingScenario,
        Fault::MissingStatistics,
        Fault::MissingChild,
        Fault::ChildBuild,
        Fault::ChildBody,
    ] {
        rejected(&pool, manifest, &r, fault, "23514").await;
    }
    rejected(&pool, manifest, &r, Fault::ImmediateSourceFk, "23503").await;
    for change in 0..8 {
        let mut wrong = r.clone();
        match change {
            0 => wrong.payload["protocol_version"] = json!("unknown"),
            1 => wrong.plan["build_fingerprint"] = json!("a".repeat(64)),
            2 => wrong.plan["statistics_unit_capacity"] = json!(1024),
            3 => wrong.plan["stages"][0]["work"]["actions"]
                .as_array_mut()
                .unwrap()
                .swap(0, 1),
            4 => {
                wrong.plan["stages"][0]["work"]["actions"][0]["work_key"] =
                    wrong.plan["registration"]["work_key"].clone()
            }
            5 => wrong.plan["scenarios"][1]["binding"]["source_index"] = json!(1),
            6 => wrong.plan["scenarios"][3]["binding"] = json!({"kind":"actual","source_index":0}),
            7 => {
                wrong.plan["stages"][0]["work"]["coordination"]["research_intent_key"] =
                    json!("synthetic-other-child")
            }
            _ => unreachable!(),
        }
        rejected(&pool, manifest, &wrong, Fault::None, "23514").await;
    }
    let mut review_request = request.clone();
    review_request
        .manifest
        .scenarios
        .retain(|s| !matches!(s.scenario_id.as_str(), "window" | "selected"));
    review_request.manifest.scenarios[0].evaluation = ValidationScenarioKind::Main {
        source: Box::new(ValidationSourceSelection::RetrospectiveReview {
            comparison: review.clone(),
        }),
    };
    review_request
        .release
        .required_scenario_ids
        .retain(|s| !matches!(s.as_str(), "window" | "selected"));
    // Existing results may be selected for review; schema storage grants no algorithm difference.
    review_request.manifest.scenarios.push(ValidationScenario {
        scenario_id: "selected".into(),
        fold_id: "fold".into(),
        evaluation: ValidationScenarioKind::ModelVersion {
            main_scenario_id: "main".into(),
            alternative: ValidationModelAlternative::Selected {
                source: Box::new(ValidationSourceSelection::RetrospectiveReview {
                    comparison: alternate.clone(),
                }),
            },
        },
    });
    review_request
        .release
        .required_scenario_ids
        .push("selected".into());
    let review_registration = Registration::new(&review_request, "review");
    rejected(
        &pool,
        manifest,
        &review_registration,
        Fault::ExtraReviewChild,
        "23514",
    )
    .await;
    let mut missing = review_request.clone();
    if let ValidationScenarioKind::Main { source } = &mut missing.manifest.scenarios[0].evaluation
        && let ValidationSourceSelection::RetrospectiveReview { comparison } = source.as_mut()
    {
        comparison.job_id = Uuid::new_v4();
    }
    rejected(
        &pool,
        manifest,
        &Registration::new(&missing, "missing-reference"),
        Fault::None,
        "23503",
    )
    .await;

    let start: chrono::DateTime<chrono::Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
        .fetch_one(&pool)
        .await
        .unwrap();
    let id = register(&pool, manifest, &r, Fault::None).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, Value>("SELECT payload FROM validation_intent WHERE job_id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        r.payload
    );
    assert_eq!(
        sqlx::query_scalar::<_, Value>("SELECT parent_plan FROM validation_intent WHERE job_id=$1")
            .bind(id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        r.plan
    );
    assert_eq!(
        sqlx::query_scalar::<_, Value>(
            "SELECT declaration FROM validation_scenario WHERE job_id=$1 ORDER BY ordinal"
        )
        .bind(id)
        .fetch_all(&pool)
        .await
        .unwrap(),
        r.payload["manifest"]["scenarios"]
            .as_array()
            .unwrap()
            .clone()
    );
    assert_eq!(
        sqlx::query_scalar::<_, Value>(
            "SELECT content FROM validation_stage WHERE job_id=$1 ORDER BY ordinal"
        )
        .bind(id)
        .fetch_all(&pool)
        .await
        .unwrap(),
        r.plan["stages"].as_array().unwrap().clone()
    );
    let children:Vec<(String,Value,chrono::DateTime<chrono::Utc>)>=sqlx::query_as("SELECT kind,declaration,reserved_at FROM validation_child_reservation WHERE job_id=$1 ORDER BY source_ordinal,kind").bind(id).fetch_all(&pool).await.unwrap();
    assert_eq!(children.len(), 4);
    for (index, (kind, body, at)) in children.iter().enumerate() {
        let scenario = [0, 2][index / 2];
        let evaluation = &r.payload["manifest"]["scenarios"][scenario]["evaluation"];
        let source = &evaluation["source"];
        assert_eq!(
            body,
            &source[if kind == "research_experiment" {
                "research"
            } else {
                "comparison"
            }]
        );
        assert!(*at >= start, "reservation was backdated");
    }
    assert_eq!(store.m1_job(id).await.unwrap().total_units, 3);
    assert!(
        store.claim_m1(Some(id)).await.unwrap().is_none(),
        "ordinary worker claimed validation parent"
    );
    // Table names below are fixed test-owned literals.
    for table in [
        "validation_intent",
        "validation_scenario",
        "validation_stage",
        "validation_child_reservation",
    ] {
        for statement in [
            format!("UPDATE {table} SET job_id=job_id WHERE job_id=$1"),
            format!("DELETE FROM {table} WHERE job_id=$1"),
        ] {
            code(
                sqlx::query(AssertSqlSafe(statement))
                    .bind(id)
                    .execute(&pool)
                    .await
                    .unwrap_err(),
                "55000",
            );
        }
    }
    let duplicate = Registration::new(&request, "duplicate-children");
    code(
        register(&pool, manifest, &duplicate, Fault::None)
            .await
            .unwrap_err(),
        "23505",
    );
    let review_id = register(&pool, manifest, &review_registration, Fault::None)
        .await
        .unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM validation_child_reservation WHERE job_id=$1"
        )
        .bind(review_id)
        .fetch_one(&pool)
        .await
        .unwrap(),
        0
    );
    assert_eq!(sqlx::query_scalar::<_,Uuid>("SELECT referenced_comparison_id FROM validation_stage WHERE job_id=$1 AND kind='source' ORDER BY ordinal").bind(review_id).fetch_all(&pool).await.unwrap(),vec![review.job_id,alternate.job_id]);
    let after = old_rows(&pool).await;
    for (name, (oid, rows)) in &before {
        assert_eq!(after[name].0, *oid);
        if matches!(name.as_str(), "m1_job" | "m1_intent_reservation") {
            assert_eq!(
                after[name].1.len(),
                rows.len() + 2,
                "unexpected parent, child or intent reservation"
            );
            for row in rows {
                assert!(after[name].1.contains(row), "old {name} row changed");
            }
            let additions: Vec<Value> = after[name]
                .1
                .iter()
                .filter(|r| !rows.contains(r))
                .map(|r| serde_json::from_str(r).unwrap())
                .collect();
            assert_eq!(additions.len(), 2);
            for row in additions {
                assert!(
                    row["intent_key"] == r.payload["intent_key"]
                        || row["intent_key"] == review_registration.payload["intent_key"]
                );
                if name == "m1_intent_reservation" {
                    assert!(row["history_parent_id"].is_null());
                } else {
                    assert!(row["id"] == value(&id) || row["id"] == value(&review_id));
                }
            }
        } else {
            assert_eq!(&after[name].1, rows, "old {name} changed");
        }
    }
    eprintln!(
        "complete registered/review inventories; all {} old tables and {} rows retained",
        before.len(),
        before.values().map(|(_, r)| r.len()).sum::<usize>()
    );
}

#[sqlx::test(migrations = false)]
async fn validation_schema_upgrade_keeps_all_old_rows_tables_and_repeated_migrations(pool: PgPool) {
    migrate_through(&pool, 37).await;
    let (store, manifest, request, _) = ready(&pool).await;
    let before = old_rows(&pool).await;
    assert!(!before["comparison_intent"].1.is_empty());
    assert!(store.ready().await.is_err());
    migrate_through(&pool, 38).await;
    assert_eq!(
        old_rows(&pool).await,
        before,
        "schema37 to38 changed old rows"
    );
    let migrations: Vec<String> = sqlx::query_scalar(
        "SELECT to_jsonb(m)::text FROM _sqlx_migrations m WHERE version<=38 ORDER BY version",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    let legacy = Registration::new(&request, "legacy-upgrade");
    let legacy_id = register(&pool, manifest, &legacy, Fault::None)
        .await
        .unwrap();
    let before39 = old_rows(&pool).await;
    migrate_through(&pool, 39).await;
    assert_eq!(old_rows(&pool).await, before39);
    // A complete, actual schema39 preparation also survives the next additive upgrade.
    let mut prepared_request = request.clone();
    prepared_request.intent_key.push_str("-schema39");
    for scenario in &mut prepared_request.manifest.scenarios {
        if let ValidationScenarioKind::Main { source }
        | ValidationScenarioKind::TrainingWindow { source, .. } = &mut scenario.evaluation
            && let ValidationSourceSelection::RegisteredRun {
                research,
                comparison,
                ..
            } = source.as_mut()
        {
            research.intent_key.push_str("-schema39");
            comparison.intent_key.push_str("-schema39");
        }
    }
    // Preserve real nonempty Test observation rows across schema40→41, using the
    // existing source; no extra M0–M3 or research/comparison execution is needed.
    let shift = |p: &mut dx::domain::research_request::ResearchPartitions| {
        for part in [&mut p.train, &mut p.tune, &mut p.calibration, &mut p.test] {
            part.start -= chrono::Duration::days(10);
            part.end -= chrono::Duration::days(10);
            part.label_read_as_of -= chrono::Duration::days(10);
        }
    };
    for fold in &mut prepared_request.manifest.folds {
        shift(&mut fold.partitions);
    }
    for scenario in &mut prepared_request.manifest.scenarios {
        match &mut scenario.evaluation {
            ValidationScenarioKind::Main { source } => {
                if let ValidationSourceSelection::RegisteredRun { research, .. } = source.as_mut() {
                    shift(&mut research.partitions);
                }
            }
            ValidationScenarioKind::TrainingWindow {
                partitions, source, ..
            } => {
                shift(partitions);
                if let ValidationSourceSelection::RegisteredRun { research, .. } = source.as_mut() {
                    shift(&mut research.partitions);
                }
            }
            _ => {}
        }
    }
    let upgrade_store = store.clone();
    let prepared_id = tokio::spawn(async move {
        use dx::application::validation_registration::{
            ValidationRegistrationRepository, ValidationRegistrationRequest,
        };
        upgrade_store
            .create_validation_job(
                ValidationRegistrationRequest {
                    request: &prepared_request,
                    reserved_bytes: 0,
                    previous_source_bytes: 0,
                    previous_visits: 0,
                },
                &|| Ok(()),
            )
            .await
            .unwrap()
            .job()
            .id
    })
    .await
    .unwrap();
    let preparation_before: Vec<Value> =
        sqlx::query_scalar("SELECT to_jsonb(p) FROM validation_preparation p ORDER BY job_id")
            .fetch_all(&pool)
            .await
            .unwrap();
    let anchors_before: Vec<Value> = sqlx::query_scalar(
        "SELECT to_jsonb(p) FROM validation_preparation_source p ORDER BY job_id,ordinal",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(preparation_before.len(), 1);
    assert!(!anchors_before.is_empty());
    let migration39: Value =
        sqlx::query_scalar("SELECT to_jsonb(m) FROM _sqlx_migrations m WHERE version=39")
            .fetch_one(&pool)
            .await
            .unwrap();
    migrate_through(&pool, 40).await;
    let scope_pool = pool.clone();
    let (scope_before, scopes) = tokio::spawn(async move {
        use dx::application::validation_registration::{
            ValidationRegistrationQuery, ValidationRegistrationRepository,
        };
        use dx::application::validation_registration_scope::{
            ValidationRegistrationScopeQuery, ValidationRegistrationScopeRepository,
        };
        let scope_store = PgStore::for_fixtures(scope_pool.clone());
        let r = scope_store
            .validation_registration(
                ValidationRegistrationQuery {
                    job_id: prepared_id,
                    reserved_bytes: 0,
                    previous_source_bytes: 0,
                    previous_visits: 0,
                    timeout_seconds: 300,
                },
                &|| Ok(()),
            )
            .await
            .unwrap();
        let scopes = scope_store
            .validation_registration_scopes(
                ValidationRegistrationScopeQuery {
                    registration: &r,
                    reserved_bytes: 0,
                    previous_source_bytes: r.source_bytes_used(),
                    previous_visits: r.reference_visits(),
                    timeout_seconds: 300,
                },
                &|| Ok(()),
            )
            .await
            .unwrap();
        assert!(scopes.all_test().physical_rows() > 0);
        let rows = super::validation_preparation_storage::observations::store_for_upgrade(
            &scope_pool,
            &scopes,
        )
        .await;
        assert!(!rows[2].is_empty());
        (rows, scopes)
    })
    .await
    .unwrap();
    let migration40: Value =
        sqlx::query_scalar("SELECT to_jsonb(m) FROM _sqlx_migrations m WHERE version=40")
            .fetch_one(&pool)
            .await
            .unwrap();
    migrate_through(&pool, 41).await;
    for table in [
        "validation_holdout_start",
        "validation_exposure_source",
        "validation_exposure_use",
        "validation_exposure_overlap",
        "validation_holdout_child",
    ] {
        assert_eq!(
            sqlx::query_scalar::<_, i64>(AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(&pool)
                .await
                .unwrap(),
            0,
            "schema41 fabricated old history"
        );
    }
    // A real nonempty schema41 history survives the revision upgrade without getting a new clock.
    let holdout_before =
        super::validation_preparation_storage::holdout::store_for_upgrade(&pool, &scopes).await;
    assert!(!holdout_before[0].is_empty() && !holdout_before[3].is_empty());
    let migration41: Value =
        sqlx::query_scalar("SELECT to_jsonb(m) FROM _sqlx_migrations m WHERE version=41")
            .fetch_one(&pool)
            .await
            .unwrap();
    migrate_through(&pool, 42).await;
    let migration42: Value =
        sqlx::query_scalar("SELECT to_jsonb(m) FROM _sqlx_migrations m WHERE version=42")
            .fetch_one(&pool)
            .await
            .unwrap();
    let before = old_rows(&pool).await;
    let validation_before = validation_rows(&pool).await;
    let job_before: Value = sqlx::query_scalar("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
        .bind(legacy_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    for _ in 0..2 {
        dx::infrastructure::database::MIGRATOR
            .run(&pool)
            .await
            .unwrap();
    }
    store.ready().await.unwrap();
    assert_eq!(
        old_rows(&pool).await,
        before,
        "upgrade changed complete old rows or table identities"
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>(
            "SELECT to_jsonb(m)::text FROM _sqlx_migrations m WHERE version<=38 ORDER BY version"
        )
        .fetch_all(&pool)
        .await
        .unwrap(),
        migrations
    );
    assert_eq!(validation_rows(&pool).await, validation_before);
    assert_eq!(
        sqlx::query_scalar::<_, Value>("SELECT to_jsonb(j) FROM m1_job j WHERE id=$1")
            .bind(legacy_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
        job_before
    );
    // No fabricated preparation or timestamp is added to the schema38 legacy parent.
    use dx::application::validation_registration::{
        ValidationRegistrationQuery, ValidationRegistrationRepository,
    };
    let error = store
        .validation_registration(
            ValidationRegistrationQuery {
                job_id: legacy_id,
                reserved_bytes: 0,
                previous_source_bytes: 0,
                previous_visits: 0,
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap_err();
    assert_eq!(error.code(), "context_conflict");
    assert!(
        matches!(error, dx::application::error::AppError::Domain(e) if e.field == "validation_registration_missing_preparation")
    );
    let request: ValidationProtocolRequest =
        serde_json::from_value(legacy.payload.clone()).unwrap();
    let error = store
        .create_validation_job(
            dx::application::validation_registration::ValidationRegistrationRequest {
                request: &request,
                reserved_bytes: 0,
                previous_source_bytes: 0,
                previous_visits: 0,
            },
            &|| Ok(()),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error,dx::application::error::AppError::Domain(e) if e.field=="validation_registration_missing_preparation")
    );
    assert_eq!(validation_rows(&pool).await, validation_before);
    assert_eq!(
        sqlx::query_scalar::<_, Value>(
            "SELECT to_jsonb(p) FROM validation_preparation p ORDER BY job_id"
        )
        .fetch_all(&pool)
        .await
        .unwrap(),
        preparation_before
    );
    assert_eq!(
        sqlx::query_scalar::<_, Value>(
            "SELECT to_jsonb(p) FROM validation_preparation_source p ORDER BY job_id,ordinal"
        )
        .fetch_all(&pool)
        .await
        .unwrap(),
        anchors_before
    );
    assert_ne!(prepared_id, legacy_id);
    assert_eq!(
        sqlx::query_scalar::<_, Value>(
            "SELECT to_jsonb(m) FROM _sqlx_migrations m WHERE version=39"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        migration39
    );
    assert_eq!(
        super::validation_preparation_storage::observations::upgrade_rows(&pool, prepared_id).await,
        scope_before
    );
    assert_eq!(
        sqlx::query_scalar::<_, Value>(
            "SELECT to_jsonb(m) FROM _sqlx_migrations m WHERE version=40"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        migration40
    );
    println!(
        "schema40 complete scopes preserved: {} source anchors, {} actual observation keys; no history or first evaluation fabricated",
        scope_before[1].len(),
        scope_before[2].len()
    );
    let mut upgraded_holdout =
        super::validation_preparation_storage::holdout::rows(&pool, prepared_id).await;
    for row in &mut upgraded_holdout[0] {
        assert_eq!(
            row.as_object_mut().unwrap().remove("scan_hash"),
            Some(Value::Null)
        );
    }
    assert_eq!(
        upgraded_holdout, holdout_before,
        "all original columns must retain their complete values"
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM validation_holdout_scan")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM validation_holdout_start WHERE scan_hash IS NOT NULL"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, Value>(
            "SELECT to_jsonb(m) FROM _sqlx_migrations m WHERE version=42"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        migration42
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT revision FROM validation_history_revision WHERE singleton"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        0,
        "upgrade baseline is not a backfilled exposure history"
    );
    assert_eq!(
        sqlx::query_scalar::<_, Value>(
            "SELECT to_jsonb(m) FROM _sqlx_migrations m WHERE version=41"
        )
        .fetch_one(&pool)
        .await
        .unwrap(),
        migration41
    );
    eprintln!(
        "schema37→38→39→40→41→42→43 repeated upgrade with legacy and complete validation: {} original tables, {} complete original rows unchanged; complete prior holdout/clock preserved",
        before.len(),
        before.values().map(|(_, r)| r.len()).sum::<usize>()
    );
    super::validation_preparation_storage::reservation_scopes::exercise(pool, scopes, true).await;
}

pub(super) async fn migrate_through(pool: &PgPool, version: usize) {
    let dir =
        std::env::temp_dir().join(format!("dx-validation-schema{version}-{}", Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    for entry in std::fs::read_dir("migrations").unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if name.to_str().unwrap()[..4].parse::<usize>().unwrap() <= version {
            std::fs::copy(entry.path(), dir.join(name)).unwrap();
        }
    }
    sqlx::migrate::Migrator::new(dir.as_path())
        .await
        .unwrap()
        .run(pool)
        .await
        .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

async fn validation_rows(pool: &PgPool) -> BTreeMap<String, (i64, Vec<String>)> {
    let mut rows = BTreeMap::new();
    for table in [
        "validation_intent",
        "validation_scenario",
        "validation_stage",
        "validation_child_reservation",
    ] {
        let oid: i64 =
            sqlx::query_scalar("SELECT oid::bigint FROM pg_class WHERE oid=to_regclass($1)")
                .bind(table)
                .fetch_one(pool)
                .await
                .unwrap();
        let values = sqlx::query_scalar(AssertSqlSafe(format!(
            "SELECT to_jsonb(t)::text FROM {table} t ORDER BY to_jsonb(t)::text COLLATE \"C\""
        )))
        .fetch_all(pool)
        .await
        .unwrap();
        rows.insert(table.into(), (oid, values));
    }
    rows
}
