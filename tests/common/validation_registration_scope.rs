//! One shared original, actual read-only single-connection scope preparation for both modes.
use super::*;
use dx::application::{
    comparison_queries::ComparisonReadContext,
    validation_comparison_original::{
        ValidationComparisonOriginalQuery, ValidationComparisonOriginalRepository,
    },
    validation_dependencies::ValidationDependencySource,
    validation_dependency_graph::prepare_validation_dependency_graph,
    validation_dependency_inventory::ValidationDependencyCollector,
    validation_dependency_projection::project_validation_dependencies,
    validation_evaluation_source::ValidationEvaluationSource,
    validation_observation_scope::prepare_validation_test_observations,
    validation_registration::ValidationRegistration,
    validation_registration_scope::{
        ValidationRegistrationScopeQuery, ValidationRegistrationScopeRepository,
    },
};
use dx::domain::validation_rules::ValidationRules;
use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

fn query(r: &ValidationRegistration, reserved: usize) -> ValidationRegistrationScopeQuery<'_> {
    ValidationRegistrationScopeQuery {
        registration: r,
        reserved_bytes: reserved,
        previous_source_bytes: r.source_bytes_used(),
        previous_visits: r.reference_visits(),
        timeout_seconds: 300,
    }
}
pub(super) async fn exercise(
    pool: PgPool,
    one: PgPool,
    r: ValidationRegistration,
    context: ComparisonReadContext,
    reserved: usize,
) {
    tokio::spawn(async move { inner(&pool, &one, &r, &context, reserved).await })
        .await
        .unwrap();
}
async fn inner(
    pool: &PgPool,
    one: &PgPool,
    r: &ValidationRegistration,
    context: &ComparisonReadContext,
    reserved: usize,
) {
    let store = PgStore::for_fixtures(one.clone());
    let before = super::writes::rows(pool).await;
    let result = store
        .validation_registration_scopes(query(r, reserved), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(result.protocol_id(), r.job().id);
    assert_eq!(
        result.protocol_hash(),
        r.document().parent().protocol_hash()
    );
    assert_eq!(result.scenarios(), r.document().parent().scenarios());
    assert_eq!(result.sources().len() + 1, r.job().total_units);
    assert!(result.source_bytes_used() > r.source_bytes_used());
    assert!(result.reference_visits() > r.reference_visits());
    assert!(std::ptr::eq(
        result.scenario_test("main").unwrap().unwrap(),
        result.scenario_test("threshold").unwrap().unwrap()
    ));
    assert!(result.scenario_test("alternative").unwrap().is_none());
    assert!(result.scenario_test("missing").is_err());
    assert_eq!(
        result.final_test().observation_scope_hash(),
        result.main_test().observation_scope_hash()
    );
    for source in result.sources() {
        assert_eq!(
            source.source_index_hash(),
            r.document().content()["sources"][source.source_index()]["source_index_hash"]
                .as_str()
                .unwrap()
        );
        assert_eq!(source.purpose_counts()[3], source.test().physical_rows());
    }
    // Independently use the already accepted complete-evaluation/dependency graph path.
    let original = store
        .validation_comparison_original(
            ValidationComparisonOriginalQuery {
                context,
                reserved_bytes: reserved + r.retained_bytes() + result.retained_bytes(),
                previous_source_bytes: 0,
                previous_visits: 0,
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let mut manifest = r.document().request().manifest.clone();
    manifest
        .scenarios
        .retain(|s| !matches!(s.evaluation, ValidationScenarioKind::TrainingWindow { .. }));
    let main = manifest
        .scenarios
        .iter_mut()
        .find(|s| matches!(s.evaluation, ValidationScenarioKind::Main { .. }))
        .unwrap();
    main.evaluation = ValidationScenarioKind::Main {
        source: Box::new(ValidationSourceSelection::RetrospectiveReview {
            comparison: context.clone(),
        }),
    };
    use dx::application::comparison_runs::ComparisonRepository;
    let comparison_registration = store.comparison_registration(context.job_id).await.unwrap();
    let models = dx::application::comparison_model_restoration::restore_comparison_models(
        &store,
        &comparison_registration,
        0,
        &|| Ok(()),
    )
    .await
    .unwrap();
    let source = ValidationEvaluationSource::bind(
        &manifest,
        "main",
        original.origin(),
        &models,
        &ValidationRules::baseline(),
        0,
        &|| Ok(()),
    )
    .unwrap();
    let dependencies =
        ValidationDependencySource::bind(&source, original.research(), 0, &|| Ok(())).unwrap();
    let mut collector = ValidationDependencyCollector::new(&manifest, 0, &|| Ok(())).unwrap();
    collector
        .accept(
            &source,
            project_validation_dependencies(
                &dependencies,
                collector.retained_bytes().unwrap(),
                &|| Ok(()),
            )
            .unwrap(),
            0,
            &|| Ok(()),
        )
        .unwrap();
    let inventory = collector.finish(0, &|| Ok(())).unwrap();
    let graph = prepare_validation_dependency_graph(&inventory, 0, &|| Ok(())).unwrap();
    let reference = prepare_validation_test_observations(
        &graph,
        graph.scopes().reference_visits,
        0,
        &|| Ok(()),
    )
    .unwrap();
    for projected in result.sources() {
        assert_eq!(
            projected.test().observations(),
            reference.main_test().observations()
        );
        assert_eq!(
            projected.test().physical_rows(),
            reference.main_test().physical_rows()
        );
        assert_eq!(
            projected.test().observation_scope_hash(),
            reference.main_test().observation_scope_hash()
        );
    }
    assert_eq!(
        result.main_test().observation_scope_hash(),
        reference.main_test().observation_scope_hash()
    );
    let all_physical = result
        .sources()
        .iter()
        .map(|s| s.test().physical_rows())
        .sum::<usize>();
    assert_eq!(result.all_test().physical_rows(), all_physical);
    assert_eq!(
        result.all_test().observations(),
        reference.all_test().observations()
    );
    println!(
        "actual registration scopes: {} sources, {} Test rows, {} unique observations; original evaluation graph agrees",
        result.sources().len(),
        all_physical,
        result.all_test().observations().len()
    );
    drop(reference);
    drop(graph);
    drop(inventory);
    drop(collector);
    drop(dependencies);
    drop(source);
    drop(models);
    drop(comparison_registration);
    drop(original);
    if result.sources().len() > 1 {
        concurrent_sources(pool, one, &store, r, reserved, &result, context).await;
        exact_budget(&store, r, reserved, &result).await;
    }
    let result = super::observations::exercise(pool.clone(), result).await;
    let first = serde_json::to_vec(&result).unwrap();
    let held = result.retained_bytes();
    drop(result);
    let again = store
        .validation_registration_scopes(query(r, reserved + held), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(serde_json::to_vec(&again).unwrap(), first);
    drop(again);
    for case in 0..5 {
        let mut q = query(r, reserved);
        let rules = ValidationRules::baseline();
        match case {
            0 => q.reserved_bytes = rules.maximum_frozen_bytes,
            1 => q.previous_source_bytes = rules.maximum_source_bytes,
            2 => q.previous_visits = rules.maximum_visits,
            3 => q.previous_source_bytes = 0,
            _ => q.previous_visits = 0,
        }
        let e = store
            .validation_registration_scopes(q, &|| Ok(()))
            .await
            .unwrap_err();
        assert_eq!(
            e.code(),
            if case < 3 {
                "capacity_exceeded"
            } else {
                "context_conflict"
            }
        );
    }
    let mut invalid = query(r, reserved);
    invalid.timeout_seconds = 0;
    assert_eq!(
        store
            .validation_registration_scopes(invalid, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(super::writes::rows(pool).await, before);
    interrupted(pool, one, &store, r, reserved).await;
    assert_eq!(
        super::writes::rows(pool).await,
        before,
        "scope reads changed durable registration/child facts"
    );
    let (parent,day,content):(Uuid,i32,Value)=sqlx::query_as("SELECT parent_id,day_index,content FROM theme_history_day ORDER BY parent_id,day_index LIMIT 1").fetch_one(pool).await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role='replica'")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_history_day SET content=jsonb_set(content,'{synthetic_corruption}','true'::jsonb) WHERE parent_id=$1 AND day_index=$2").bind(parent).bind(day).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let changed = store
        .validation_registration_scopes(query(r, reserved), &|| Ok(()))
        .await;
    if r.children().is_empty() {
        // A retrospective original owns its frozen research source. It must not substitute
        // the now-corrupt earlier M3 source for that complete saved body.
        assert_eq!(serde_json::to_vec(&changed.unwrap()).unwrap(), first);
    } else {
        assert!(
            changed.is_err(),
            "new-run actual source corruption was accepted"
        );
    }
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role='replica'")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_history_day SET content=$3 WHERE parent_id=$1 AND day_index=$2")
        .bind(parent)
        .bind(day)
        .bind(&content)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, Value>(
            "SELECT content FROM theme_history_day WHERE parent_id=$1 AND day_index=$2"
        )
        .bind(parent)
        .bind(day)
        .fetch_one(pool)
        .await
        .unwrap(),
        content
    );
    if r.children().is_empty() {
        let original_id: Uuid =
            sqlx::query_scalar("SELECT original_job_id FROM comparison_intent WHERE job_id=$1")
                .bind(context.job_id)
                .fetch_one(pool)
                .await
                .unwrap();
        let original: Value =
            sqlx::query_scalar("SELECT frozen_input FROM research_intent WHERE job_id=$1")
                .bind(original_id)
                .fetch_one(pool)
                .await
                .unwrap();
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role='replica'")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE research_intent SET frozen_input=jsonb_set(frozen_input,'{source,counts,registered_samples}',to_jsonb((frozen_input#>>'{source,counts,registered_samples}')::int+1)) WHERE job_id=$1").bind(original_id).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        assert!(
            store
                .validation_registration_scopes(query(r, reserved), &|| Ok(()))
                .await
                .is_err(),
            "same-root frozen source corruption accepted"
        );
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role='replica'")
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("UPDATE research_intent SET frozen_input=$2 WHERE job_id=$1")
            .bind(original_id)
            .bind(&original)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, Value>(
                "SELECT frozen_input FROM research_intent WHERE job_id=$1"
            )
            .bind(original_id)
            .fetch_one(pool)
            .await
            .unwrap(),
            original
        );
    } else {
        old_build(pool, &store, r).await;
    }
    println!("scope original-body corruption and frozen-original recovery boundary verified");
}
async fn interrupted(
    pool: &PgPool,
    one: &PgPool,
    store: &PgStore,
    r: &ValidationRegistration,
    reserved: usize,
) {
    let backend: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(one)
        .await
        .unwrap();
    let mut lock = pool.begin().await.unwrap();
    sqlx::query("LOCK TABLE m1_job IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *lock)
        .await
        .unwrap();
    let cancelled = AtomicBool::new(false);
    let check = || {
        if cancelled.load(Ordering::SeqCst) {
            Err(
                dx::domain::error::DomainError::new("cancelled", "synthetic_scope", "cancelled")
                    .into(),
            )
        } else {
            Ok(())
        }
    };
    let read = store.validation_registration_scopes(query(r, reserved), &check);
    let observe = async {
        tokio::time::timeout(Duration::from_secs(2),async {
            loop {
                let waiting:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE pid=$1 AND wait_event_type='Lock')").bind(backend).fetch_one(pool).await.unwrap();
                if waiting {break;}tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.expect("scope reader did not reach database lock");
        cancelled.store(true, Ordering::SeqCst);
    };
    let (error, ()) = tokio::time::timeout(Duration::from_secs(3), async {
        tokio::join!(read, observe)
    })
    .await
    .unwrap();
    assert_eq!(error.unwrap_err().code(), "cancelled");
    let mut q = query(r, reserved);
    q.timeout_seconds = 1;
    assert_eq!(
        store
            .validation_registration_scopes(q, &|| Ok(()))
            .await
            .unwrap_err()
            .code(),
        "work_timeout"
    );
    lock.rollback().await.unwrap();
    sqlx::query("SELECT 1").execute(one).await.unwrap();
}

// A synthetic compatible old build retains the same physical source bodies and row semantics.
// Only build-bound request/history roots change; the actual reader must reproduce those originals.
async fn old_build(pool: &PgPool, store: &PgStore, r: &ValidationRegistration) {
    use dx::{
        application::{
            research_inputs::{ResearchHistoryIndex, ResearchSourceRepository},
            validation_parent_plan::ValidationParentPlan,
        },
        domain::policy::content_hash,
    };
    let old = "d".repeat(64);
    assert_ne!(old, dx::BUILD_FINGERPRINT);
    let current = store
        .validation_registration_scopes(query(r, 0), &|| Ok(()))
        .await
        .unwrap();
    let mut request = r.document().request().clone();
    request.intent_key.push_str("-old-build");
    for s in &mut request.manifest.scenarios {
        if let ValidationScenarioKind::Main { source }
        | ValidationScenarioKind::TrainingWindow { source, .. } = &mut s.evaluation
        {
            let ValidationSourceSelection::RegisteredRun {
                research,
                research_build_fingerprint,
                comparison,
                comparison_build_fingerprint,
            } = source.as_mut()
            else {
                unreachable!()
            };
            research.intent_key.push_str("-old-build");
            comparison.intent_key.push_str("-old-build");
            *research_build_fingerprint = old.clone();
            *comparison_build_fingerprint = old.clone();
        }
    }
    let parent = ValidationParentPlan::new(&request, &old, 0, 0, &|| Ok(())).unwrap();
    let mut body = r.document().content().clone();
    body["request"] = json!(request);
    body["parent"] = json!(parent);
    let mut index = 0;
    for scenario in &request.manifest.scenarios {
        let source = match &scenario.evaluation {
            ValidationScenarioKind::Main { source }
            | ValidationScenarioKind::TrainingWindow { source, .. } => source,
            _ => continue,
        };
        let ValidationSourceSelection::RegisteredRun { research, .. } = source.as_ref() else {
            unreachable!()
        };
        let mut original = store.research_source_index(research).await.unwrap();
        original.capabilities.history =
            ResearchHistoryIndex::from_views(research, &original.histories, &old).unwrap();
        original.capabilities.content_hash =
            original.capabilities.fingerprint(&research.rules).unwrap();
        original.outcomes.request_hash = research.business_hash(&old).unwrap();
        original.outcomes.history_index_hash = original.capabilities.history.content_hash.clone();
        original.outcomes.content_hash = original.outcomes.fingerprint(research).unwrap();
        original.content_hash = original.fingerprint(research).unwrap();
        original.validate(research, &old).unwrap();
        body["sources"][index]["source_index_hash"] = json!(original.content_hash);
        body["sources"][index]["capabilities"] = json!(original.capabilities);
        body["sources"][index]["selection_hash"] = json!(content_hash(source).unwrap());
        index += 1;
    }
    body["content_hash"] = json!("");
    body["content_hash"] = json!(content_hash(&(&body["version"], &body)).unwrap());
    let bytes = serde_json::to_vec(&body).unwrap().len();
    let id = Uuid::new_v4();
    let mut tx = pool.begin().await.unwrap();
    super::super::validation_schema::insert(
        &mut tx,
        id,
        serde_json::from_value(body["sources"][0]["first_manifest_id"].clone()).unwrap(),
        &super::super::validation_schema::Registration {
            payload: body["request"].clone(),
            plan: body["parent"].clone(),
        },
        super::super::validation_schema::Fault::None,
    )
    .await
    .unwrap();
    sqlx::query("INSERT INTO validation_preparation(job_id,storage_version,source_mode,content_hash,canonical_bytes,content) VALUES($1,$2,'registered_run',$3,$4,$5)").bind(id).bind(VALIDATION_PREPARATION_STORAGE_VERSION).bind(body["content_hash"].as_str().unwrap()).bind(bytes as i32).bind(&body).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO validation_preparation_source(job_id,ordinal,first_manifest_id,source_index_hash) SELECT $1,(e.n-1)::int,(e.v->>'first_manifest_id')::uuid,e.v->>'source_index_hash' FROM jsonb_array_elements($2::jsonb->'sources') WITH ORDINALITY e(v,n)").bind(id).bind(&body).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let recovered = super::reads::read(store, id).await.unwrap();
    assert_eq!(recovered.document().parent().build_fingerprint(), old);
    let actual = store
        .validation_registration_scopes(query(&recovered, current.retained_bytes()), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(
        actual.all_test().observations(),
        current.all_test().observations()
    );
    assert_eq!(
        actual.all_test().observation_scope_hash(),
        current.all_test().observation_scope_hash()
    );
    assert_ne!(actual.protocol_hash(), current.protocol_hash());
    for (a, b) in actual.sources().iter().zip(current.sources()) {
        assert_ne!(a.source_index_hash(), b.source_index_hash());
        assert_eq!(a.purpose_counts(), b.purpose_counts());
    }
    println!(
        "compatible original build scopes reproduce frozen source roots without rebasing to current build"
    );
}

// Commit while the first source is blocked, after its RR snapshot has been established.
// Every remaining source must use that same snapshot, even when it rereads the changed body.
pub(crate) async fn concurrent_sources(
    pool: &PgPool,
    one: &PgPool,
    store: &PgStore,
    r: &ValidationRegistration,
    reserved: usize,
    expected: &dx::application::validation_registration_scope::ValidationRegistrationScopes,
    context: &ComparisonReadContext,
) {
    assert!(expected.sources().len() > 1);
    let review = r.children().is_empty();
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(one)
        .await
        .unwrap();
    let (id, ordinal, content): (Uuid, i32, Value) = if review {
        sqlx::query_as("SELECT job_id,ordinal,content FROM comparison_input WHERE job_id=$1 ORDER BY ordinal LIMIT 1")
            .bind(context.job_id).fetch_one(pool).await.unwrap()
    } else {
        sqlx::query_as("SELECT parent_id,day_index,content FROM theme_history_day ORDER BY parent_id,day_index LIMIT 1")
            .fetch_one(pool).await.unwrap()
    };
    let relation = if review {
        "comparison_input"
    } else {
        "theme_history_day"
    };
    let mut writer = pool.begin().await.unwrap();
    sqlx::query(if review {
        "LOCK TABLE comparison_input IN ACCESS EXCLUSIVE MODE"
    } else {
        "LOCK TABLE theme_history_day IN ACCESS EXCLUSIVE MODE"
    })
    .execute(&mut *writer)
    .await
    .unwrap();
    let write = async {
        tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let blocked: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pg_locks l JOIN pg_stat_activity a USING(pid) WHERE l.pid=$1 AND l.locktype='relation' AND l.relation=$2::text::regclass AND NOT l.granted AND a.wait_event_type='Lock' AND cardinality(pg_blocking_pids(l.pid))>0)")
                    .bind(pid).bind(relation).fetch_one(pool).await.unwrap();
                if blocked { break; }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }).await.expect("scope reader did not reach the actual first-source relation lock");
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *writer)
            .await
            .unwrap();
        sqlx::query(if review {
            "UPDATE comparison_input SET content=jsonb_set(content,'{header_hash}',to_jsonb(repeat('f',64))) WHERE job_id=$1 AND ordinal=$2"
        } else {
            "UPDATE theme_history_day SET content=jsonb_set(content,'{synthetic_corruption}','true'::jsonb) WHERE parent_id=$1 AND day_index=$2"
        }).bind(id).bind(ordinal).execute(&mut *writer).await.unwrap();
        writer.commit().await.unwrap();
    };
    let (during, ()) = tokio::join!(
        store.validation_registration_scopes(
            query(r, reserved + expected.retained_bytes()),
            &|| Ok(())
        ),
        write
    );
    let fresh = store
        .validation_registration_scopes(query(r, reserved + expected.retained_bytes()), &|| Ok(()))
        .await;
    // Restore the original before asserting the reader, including on the old failing implementation.
    let mut restore = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL session_replication_role=replica")
        .execute(&mut *restore)
        .await
        .unwrap();
    sqlx::query(if review {
        "UPDATE comparison_input SET content=$3 WHERE job_id=$1 AND ordinal=$2"
    } else {
        "UPDATE theme_history_day SET content=$3 WHERE parent_id=$1 AND day_index=$2"
    })
    .bind(id)
    .bind(ordinal)
    .bind(content)
    .execute(&mut *restore)
    .await
    .unwrap();
    restore.commit().await.unwrap();
    let during =
        during.expect("scope sources used different snapshots after the first source had started");
    assert_eq!(
        serde_json::to_value(&during).unwrap(),
        serde_json::to_value(expected).unwrap()
    );
    assert!(
        fresh.is_err(),
        "fresh scope read accepted original body corruption"
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SHOW default_transaction_read_only")
            .fetch_one(one)
            .await
            .unwrap(),
        "on"
    );
    println!(
        "complete scope snapshot: {} sources, review={review}, original full scope preserved across a real commit; fresh corruption rejected on one read-only connection",
        expected.sources().len()
    );
}

// Reuse the existing research input and comparison worker; only the second actual
// comparison is additional. The original declaration-only schema38 fixture stays pinned.
pub(super) async fn retrospective_snapshot(
    pool: &PgPool,
    request: &dx::application::validation_protocol::ValidationProtocolRequest,
    main: &ComparisonReadContext,
) {
    let (pool, request, main) = (pool.clone(), request.clone(), main.clone());
    tokio::spawn(async move { retrospective_snapshot_inner(&pool, &request, &main).await })
        .await
        .unwrap();
}
async fn retrospective_snapshot_inner(
    pool: &PgPool,
    request: &dx::application::validation_protocol::ValidationProtocolRequest,
    main: &ComparisonReadContext,
) {
    use dx::application::validation_registration::{
        ValidationRegistrationRepository, ValidationRegistrationRequest,
    };
    let store = PgStore::for_fixtures(pool.clone());
    let alternate =
        super::super::validation_schema::alternate_review(&store, pool, main.job_id).await;
    let mut request = request.clone();
    request.intent_key.push_str("-scope-snapshot");
    request
        .manifest
        .scenarios
        .push(dx::application::validation_manifest::ValidationScenario {
            scenario_id: "snapshot-peer".into(),
            fold_id: request.manifest.final_holdout_fold_id.clone(),
            evaluation: ValidationScenarioKind::ModelVersion {
                main_scenario_id: "main".into(),
                alternative: ValidationModelAlternative::Selected {
                    source: Box::new(ValidationSourceSelection::RetrospectiveReview {
                        comparison: alternate.clone(),
                    }),
                },
            },
        });
    let r = store
        .create_validation_job(
            ValidationRegistrationRequest {
                request: &request,
                reserved_bytes: 0,
                previous_source_bytes: 0,
                previous_visits: 0,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    assert!(r.children().is_empty());
    let one = super::super::comparison_body_queries::readonly(pool).await;
    let reader = PgStore::for_fixtures(one.clone());
    let before = super::writes::rows(pool).await;
    let expected = reader
        .validation_registration_scopes(query(&r, 0), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(expected.sources().len(), 2);
    assert!(
        expected
            .sources()
            .iter()
            .all(|s| s.purpose_counts().iter().sum::<usize>() > 0)
    );
    concurrent_sources(pool, &one, &reader, &r, 0, &expected, &alternate).await;
    exact_budget(&reader, &r, 0, &expected).await;
    assert_eq!(super::writes::rows(pool).await, before);
    one.close().await;
    super::super::validation_statistics_recovery::verify(pool, &request).await;
}

async fn exact_budget(
    store: &PgStore,
    r: &ValidationRegistration,
    reserved: usize,
    expected: &dx::application::validation_registration_scope::ValidationRegistrationScopes,
) {
    let rules = ValidationRules::baseline();
    let bytes = expected.source_bytes_used() - r.source_bytes_used();
    let visits = expected.reference_visits() - r.reference_visits();
    assert!(bytes > 0 && visits > 0);
    let exact = || {
        let mut q = query(r, reserved + expected.retained_bytes());
        q.previous_source_bytes = rules.maximum_source_bytes - bytes;
        q.previous_visits = rules.maximum_visits - visits;
        q
    };
    let result = store
        .validation_registration_scopes(exact(), &|| Ok(()))
        .await
        .unwrap();
    assert_eq!(result.source_bytes_used(), rules.maximum_source_bytes);
    assert_eq!(result.reference_visits(), rules.maximum_visits);
    assert_eq!(result.content_hash(), expected.content_hash());
    drop(result);
    for source_bytes in [true, false] {
        let mut q = exact();
        if source_bytes {
            q.previous_source_bytes += 1;
        } else {
            q.previous_visits += 1;
        }
        assert_eq!(
            store
                .validation_registration_scopes(q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
    }
    println!(
        "complete scope budget: {} sources share exact byte/visit limits; either one-unit excess rejects the whole scope",
        expected.sources().len()
    );
}
