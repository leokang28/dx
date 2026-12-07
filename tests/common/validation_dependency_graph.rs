//! Reuse the actual complete inventory, with no new upstream or SQLx fixture.
use dx::{
    application::{
        validation_dependency_graph::prepare_validation_dependency_graph,
        validation_dependency_inventory::ValidationDependencyInventory,
    },
    domain::{
        error::DomainError, policy::content_hash, research_partitions::ResearchStage,
        validation_dependency_scopes::ValidationDependencyShare,
    },
};
use std::{
    collections::BTreeSet,
    sync::atomic::{AtomicUsize, Ordering},
};

pub(super) fn assert_graph(
    inventory: &ValidationDependencyInventory<'_>,
    source: &dx::application::validation_dependencies::ValidationDependencySource<'_>,
    reserved: usize,
) {
    let before = content_hash(inventory).unwrap();
    let calls = AtomicUsize::new(0);
    let output = prepare_validation_dependency_graph(inventory, reserved, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    assert!(std::ptr::eq(output.inventory(), inventory));
    assert_observation_scope(&output, reserved);
    super::validation_rolling_audit::assert_single_source(&output, source, reserved);
    let graph = output.graph();
    let scopes = output.scopes();
    assert_eq!(graph.registered_samples, inventory.registered_samples());
    assert_eq!(
        scopes.all_registered.physical_rows,
        inventory.registered_samples()
    );
    assert_eq!(
        scopes.all_registered.representative_rows,
        inventory.registered_samples()
    );
    assert_eq!(scopes.all_registered.duplicate_rows, 0);
    assert_eq!(graph.source_groups.len(), inventory.sources().len());
    assert!(scopes.reference_visits > graph.reference_visits);
    assert_eq!(inventory.sources().len(), 1); // Existing main/cutoff/unselected fixture.
    let publication = &inventory.sources()[0];
    let facts = inventory
        .projection(publication.scenario_id)
        .unwrap()
        .unwrap()
        .facts();
    let mapping = &graph.source_groups[publication.source_hash];
    assert_eq!(mapping.len(), facts.groups.len());
    assert_eq!(graph.groups.len(), facts.groups.len());
    for (index, original) in facts.groups.iter().enumerate() {
        let global = &graph.groups[mapping[index]];
        assert_eq!(global.nodes.len(), 1);
        assert_eq!(global.nodes[0].source_hash, publication.source_hash);
        assert_eq!(
            global.nodes[0].original_group_id,
            original.original_group_id
        );
        assert_eq!(global.registered_samples, original.sample_indices.len());
    }
    let all_largest = facts.groups.iter().map(|g| g.sample_indices.len()).max();
    assert_eq!(
        scopes.all_registered.largest_group_share,
        all_largest.map(|n| ValidationDependencyShare {
            numerator: n,
            denominator: facts.rows.len()
        })
    );
    let test: Vec<_> = facts
        .rows
        .iter()
        .filter(|r| r.isolation.stage == Some(ResearchStage::Test))
        .collect();
    let unique: BTreeSet<_> = test.iter().map(|r| &r.observation_id).collect();
    assert_eq!(scopes.main_test.physical_rows, test.len());
    assert_eq!(scopes.main_test.representative_rows, unique.len());
    assert_eq!(scopes.main_test.duplicate_rows, test.len() - unique.len());
    assert_eq!(
        &scopes.main_test,
        output.scenario_test("main").unwrap().unwrap()
    );
    assert!(std::ptr::eq(
        output.scenario_test("main").unwrap().unwrap(),
        output.scenario_test("cutoff").unwrap().unwrap()
    ));
    assert!(output.scenario_test("alternative").unwrap().is_none());
    assert!(output.scenario_test("missing").is_err());
    for row in &facts.rows {
        let expected = test
            .iter()
            .find(|r| r.observation_id == row.observation_id)
            .filter(|_| row.isolation.stage == Some(ResearchStage::Test));
        let representative = scopes.main_representatives[0][row.ordinal];
        assert_eq!(
            representative.map(|r| r.ordinal),
            expected.map(|r| r.ordinal)
        );
        assert!(representative.is_none_or(|r| r.source_index == 0));
        assert_eq!(
            scopes.source_test_representatives[0][row.ordinal],
            expected.map(|r| r.ordinal)
        );
    }
    let count = calls.load(Ordering::SeqCst);
    for stop in [0, count / 2, count - 1] {
        let at = AtomicUsize::new(0);
        assert_eq!(
            prepare_validation_dependency_graph(
                inventory,
                reserved + output.retained_bytes(),
                &|| {
                    if at.fetch_add(1, Ordering::SeqCst) == stop {
                        Err(DomainError::new("cancelled", "synthetic", "cancelled").into())
                    } else {
                        Ok(())
                    }
                }
            )
            .err()
            .unwrap()
            .code(),
            "cancelled"
        );
    }
    assert_eq!(
        prepare_validation_dependency_graph(inventory, usize::MAX, &|| Ok(()))
            .err()
            .unwrap()
            .code(),
        "capacity_exceeded"
    );
    let again =
        prepare_validation_dependency_graph(inventory, reserved + output.retained_bytes(), &|| {
            Ok(())
        })
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&output).unwrap(),
        serde_json::to_vec(&again).unwrap()
    );
    assert_eq!(content_hash(inventory).unwrap(), before);
}

fn assert_observation_scope(
    graph: &dx::application::validation_dependency_graph::ValidationCompleteDependencyGraph<'_, '_>,
    reserved: usize,
) {
    use dx::application::validation_observation_scope::{
        ValidationObservationOverlapKind, compare_validation_test_observations,
        prepare_validation_test_observations,
    };
    let before = content_hash(graph).unwrap();
    let make =
        |visits, reserved, check: &(dyn Fn() -> dx::application::error::Result<()> + Sync)| {
            prepare_validation_test_observations(graph, visits, reserved, check)
        };
    let visits = graph.scopes().reference_visits;
    let result = make(visits, reserved, &|| Ok(())).unwrap();
    assert_eq!(result.dependency_graph_hash(), graph.content_hash());
    assert_eq!(
        result.original_inventory_hash(),
        graph.inventory().content_hash()
    );
    assert_eq!(result.sources().len(), 1);
    let scope = result.scenario_test("main").unwrap().unwrap();
    assert!(std::ptr::eq(
        scope,
        result.scenario_test("cutoff").unwrap().unwrap()
    ));
    assert!(std::ptr::eq(scope, result.final_test()));
    assert!(result.scenario_test("alternative").unwrap().is_none());
    assert!(result.scenario_test("missing").is_err());
    assert_eq!(
        scope.physical_rows(),
        graph.scopes().main_test.physical_rows
    );
    assert_eq!(
        scope.observations().len(),
        graph.scopes().main_test.representative_rows
    );
    assert_eq!(
        scope.observation_scope_hash(),
        result.main_test().observation_scope_hash()
    );
    assert_eq!(
        scope.observation_scope_hash(),
        result.all_test().observation_scope_hash()
    );
    let overlap = compare_validation_test_observations(
        scope,
        result.main_test(),
        result.reference_visits(),
        reserved + graph.retained_bytes() + result.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(overlap.shared, scope.observations());
    assert_eq!(
        overlap.kind,
        if scope.observations().is_empty() {
            ValidationObservationOverlapKind::EmptyScope
        } else {
            ValidationObservationOverlapKind::Overlap
        }
    );
    let again = make(
        result.reference_visits() + 7,
        reserved + result.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&again).unwrap()
    );
    assert!(make(visits - 1, reserved, &|| Ok(())).is_err());
    assert!(make(visits, usize::MAX, &|| Ok(())).is_err());
    assert!(
        make(
            dx::domain::validation_rules::ValidationRules::baseline().maximum_visits,
            reserved,
            &|| Ok(())
        )
        .is_err()
    );
    let calls = AtomicUsize::new(0);
    make(visits, reserved, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        make(visits, reserved, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == last {
                Err(dx::application::error::AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    assert_eq!(before, content_hash(graph).unwrap());
}

// Reuse an already published small source; only its new research/comparison children are added.
// No second M0-M3 fixture or SQLx test is created for positive Test membership.
pub(super) async fn assert_nonempty_test_scope(
    pool: &sqlx::PgPool,
    store: &dx::infrastructure::facts::PgStore,
    old: &dx::application::comparison_runs::ComparisonRegistration,
) {
    use super::*;
    use dx::application::{
        comparison_model_restoration::restore_comparison_models,
        comparison_queries::{ComparisonQueryRepository, ComparisonViewRequest},
        comparison_runs::ComparisonRepository,
        research_runs::ResearchRepository,
        validation_dependencies::ValidationDependencySource,
        validation_evaluation_source::ValidationEvaluationSource,
    };
    let previous = serde_json::to_vec(old).unwrap();
    let original_id = old.header().original().context.job_id;
    let original = store.research_registration(original_id).await.unwrap();
    let old_research = serde_json::to_vec(&original).unwrap();
    let mut request = original.request.clone();
    request.intent_key = "synthetic-observation-nonempty-test".into();
    // The existing source lies in Calibration; shift the fixed windows before registration.
    // Original immutable research and comparison records remain unchanged.
    for partition in [
        &mut request.partitions.train,
        &mut request.partitions.tune,
        &mut request.partitions.calibration,
        &mut request.partitions.test,
    ] {
        partition.start -= chrono::Duration::days(10);
        partition.end -= chrono::Duration::days(10);
        partition.label_read_as_of -= chrono::Duration::days(10);
    }
    let research = store.create_research_job(&request).await.unwrap();
    let full = super::comparison_samples::finish(store, research.id).await;
    let count = full.counts.stages[&ResearchStage::Test].registered;
    assert!(
        count > 0,
        "actual original Test rows required, not just a nonempty source"
    );
    assert_eq!(count, full.counts.registered);
    let mut compare = super::comparison_samples::request(&full);
    compare.intent_key = "synthetic-observation-test-comparison".into();
    compare.retry.lease_seconds = 300;
    let job = store.create_comparison_job(&compare).await.unwrap();
    let (_sender, stop) = watch::channel(false);
    run_m1_worker(store, &FrozenEvidenceOnly, stop, true, Some(job.id))
        .await
        .unwrap();
    assert_eq!(store.m1_job(job.id).await.unwrap().state, "succeeded");
    let reg = store.comparison_registration(job.id).await.unwrap();
    let models = restore_comparison_models(store, &reg, 0, &|| Ok(()))
        .await
        .unwrap();
    let view = store
        .comparison_view(&ComparisonViewRequest {
            job_id: job.id,
            read_as_of: chrono::DateTime::from_timestamp_micros(
                chrono::Utc::now().timestamp_micros(),
            )
            .unwrap(),
            through_units: None,
        })
        .await
        .unwrap();
    assert!(!view.partial);
    let origin = store.comparison_fixed_origin(&view.context).await.unwrap();
    let manifest = super::validation_evaluation::manifest(&view, false);
    let source = ValidationEvaluationSource::bind(
        &manifest,
        "main",
        &origin,
        &models,
        &dx::domain::validation_rules::ValidationRules::baseline(),
        0,
        &|| Ok(()),
    )
    .unwrap();
    let registered = store.research_registration(research.id).await.unwrap();
    let dependencies =
        ValidationDependencySource::bind(&source, &registered, 0, &|| Ok(())).unwrap();
    assert_eq!(dependencies.preparation().samples.len(), count);
    assert!(
        dependencies
            .preparation()
            .isolation
            .samples
            .iter()
            .all(|s| s.stage == Some(ResearchStage::Test))
    );
    let facts = super::comparison_worker::facts(pool, job.id).await;
    super::validation_dependency_inventory::assert_inventory(
        &source,
        &registered,
        &dependencies,
        &origin,
        &models,
    );
    assert_registration_scope_before_children(
        pool,
        store,
        &manifest,
        &source,
        &registered,
        &dependencies,
        count,
    )
    .await;
    // GDB located the default-stack overflow in the nested late-comparison fixture.
    // Poll it independently so the two large fixture frames do not accumulate.
    let rolling_pool = pool.clone();
    let rolling_store = store.clone();
    tokio::spawn(async move {
        super::validation_rolling_audit::assert_rolling_pair(
            &rolling_pool,
            &rolling_store,
            &reg,
            &view,
            &models,
        )
        .await;
    })
    .await
    .unwrap();
    assert_eq!(super::comparison_worker::facts(pool, job.id).await, facts);
    assert_eq!(
        serde_json::to_vec(&store.comparison_registration(old.job_id()).await.unwrap()).unwrap(),
        previous
    );
    assert_eq!(
        serde_json::to_vec(&store.research_registration(original_id).await.unwrap()).unwrap(),
        old_research
    );
}

async fn assert_registration_scope_before_children(
    pool: &sqlx::PgPool,
    store: &dx::infrastructure::facts::PgStore,
    manifest: &dx::application::validation_manifest::ValidationManifest,
    source: &dx::application::validation_evaluation_source::ValidationEvaluationSource<'_>,
    original: &dx::application::research_runs::ResearchRegistration,
    dependencies: &dx::application::validation_dependencies::ValidationDependencySource<'_>,
    expected: usize,
) {
    use dx::application::{
        validation_dependency_inventory::ValidationDependencyCollector,
        validation_dependency_projection::project_validation_dependencies,
        validation_observation_scope::prepare_validation_test_observations,
        validation_registration::{
            ValidationRegistrationRepository, ValidationRegistrationRequest,
        },
        validation_registration_scope::{
            ValidationRegistrationScopeQuery, ValidationRegistrationScopeRepository,
        },
    };
    let mut collector = ValidationDependencyCollector::new(manifest, 0, &|| Ok(())).unwrap();
    collector
        .accept(
            source,
            project_validation_dependencies(
                dependencies,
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
    assert!(expected > 0);
    assert_eq!(reference.main_test().physical_rows(), expected);
    let mut fresh = super::validation_registered_sources::protocol(&original.request);
    fresh.intent_key.push_str("-nonempty-scopes");
    let mut review = super::validation_planning_inventory::protocol(manifest);
    review.intent_key.push_str("-nonempty-scopes-review");
    review.retry.unit_timeout_seconds = 300;
    review.retry.progress_timeout_seconds = 360;
    let expected_keys = reference.main_test().observations().to_vec();
    let expected_hash = reference.main_test().observation_scope_hash().to_owned();
    drop(reference);
    drop(graph);
    drop(inventory);
    drop(collector);
    let (store, pool) = (store.clone(), pool.clone());
    tokio::spawn(async move {
    for request in [fresh, review] {
        let registered = store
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
        for child in registered.children() {
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM m1_job WHERE intent_key=$1")
                    .bind(child.intent_key())
                    .fetch_one(&pool)
                    .await
                    .unwrap(),
                0,
                "scope requires child execution"
            );
        }
        let scopes = store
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
        assert_eq!(
            scopes.main_test().observations(),
            expected_keys.as_slice()
        );
        assert_eq!(
            scopes.main_test().observation_scope_hash(),
            expected_hash.as_str()
        );
        for s in scopes.sources() {
            assert_eq!(s.purpose_counts(), &[0, 0, 0, expected, 0]);
            assert_eq!(s.test().physical_rows(), expected);
            assert_eq!(
                s.test().observations(),
                expected_keys.as_slice()
            );
        }
        assert_eq!(
            scopes.all_test().physical_rows(),
            expected * scopes.sources().len()
        );
        let scopes = super::validation_preparation_storage::observations::exercise(pool.clone(), scopes).await;
        println!(
            "nonempty original scopes: {} Test rows/source, {} sources; complete graph identity and pre-child path agree",
            expected,
            scopes.sources().len()
        );
    }
    }).await.unwrap();
}
