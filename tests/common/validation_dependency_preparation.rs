//! Fixed dependency work consumes the existing full plan and source fixtures.
use dx::{
    application::{
        error::AppError,
        validation_dependency_preparation::{
            ValidationDependencyPreparation, prepare_validation_dependencies,
        },
        validation_statistics_encoding::ValidationStatisticsEncoding,
        validation_statistics_registration::ValidationStatisticsUsage,
        validation_work_plan::{ValidationStatisticsPlan, ValidationStatisticsWork},
    },
    domain::{policy::content_hash, validation_rules::ValidationRules},
    infrastructure::facts::PgStore,
};
use serde_json::Value;
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{sync::Arc, time::Instant};
use uuid::Uuid;

#[path = "validation_failure_budget_floor.rs"]
mod failure_budget;

pub(super) async fn verify_in_database(
    pool: &PgPool,
    id: Uuid,
    encoding: Arc<ValidationStatisticsEncoding>,
    plan: Arc<ValidationStatisticsPlan>,
    reserved: usize,
) {
    let options = pool.connect_options().as_ref().clone();
    tokio::spawn(async move {
        let one = PgPoolOptions::new()
            .max_connections(1)
            .connect_with(options.options([("default_transaction_read_only", "on")]))
            .await
            .unwrap();
        let store = PgStore::for_fixtures(one.clone());
        Box::pin(verify(&store, id, &encoding, &plan, reserved)).await;
        one.close().await;
    })
    .await
    .unwrap();
}

pub(super) async fn verify(
    store: &PgStore,
    id: Uuid,
    encoding: &ValidationStatisticsEncoding,
    plan: &ValidationStatisticsPlan,
    reserved: usize,
) {
    let started = Instant::now();
    let unit = plan
        .units()
        .iter()
        .find(|u| matches!(u.work, ValidationStatisticsWork::CompleteDependencies))
        .unwrap();
    let initial = ValidationStatisticsUsage {
        source_bytes: 17,
        reference_visits: encoding.reference_visits().max(plan.reference_visits()),
        workspace_peak_bytes: 65536,
    };
    let query = |previous_usage, reserved_bytes| ValidationDependencyPreparation {
        protocol_id: id,
        plan,
        encoding,
        unit_ordinal: unit.ordinal,
        previous_usage,
        reserved_bytes,
        timeout_seconds: 300,
    };
    let first = Box::pin(prepare_validation_dependencies(
        store,
        query(initial, reserved),
        &|| Ok(()),
    ))
    .await
    .unwrap();
    assert_eq!(first.protocol_id(), id);
    assert_eq!(first.unit_ordinal(), unit.ordinal);
    assert_eq!(first.unit_hash(), unit.content_hash);
    assert_eq!(first.dependency_graph_hash(), plan.dependency_graph_hash());
    assert_eq!(
        first.failed_source_indices(),
        plan.failed_dependency_sources()
    );
    let content = first.content().to_owned();
    let body: Value = serde_json::from_str(&content).unwrap();
    assert_eq!(content_hash(&body).unwrap(), first.content_hash());
    assert_eq!(body["unit"], serde_json::to_value(unit).unwrap());
    assert_eq!(body["binding"]["statistics_hash"], encoding.content_hash());
    assert_eq!(body["binding"]["plan_hash"], plan.content_hash());
    assert_eq!(
        body["binding"]["statistics_generation"],
        first.inputs().statistics().generation()
    );
    assert_eq!(
        body["binding"]["statistics_recorded_at"],
        serde_json::to_value(first.inputs().statistics().recorded_at()).unwrap()
    );
    assert_eq!(
        body["binding"]["protocol_registered_at"],
        serde_json::to_value(first.inputs().statistics().registered_at()).unwrap()
    );
    assert_eq!(
        body["sources"],
        serde_json::to_value(first.inputs().contents()).unwrap()
    );
    let usage = first.usage();
    let durable = first.inputs().statistics().durable_usage();
    assert!(usage.source_bytes > initial.source_bytes.max(durable.source_bytes));
    assert!(usage.reference_visits > initial.reference_visits.max(durable.reference_visits));
    let held =
        reserved + encoding.retained_bytes() + plan.retained_bytes() + content.capacity() * 8;
    let (inputs, graph) = first.into_parts();
    let (rows, failed) = if let Some(state) = graph {
        assert_eq!(body["outcome"]["kind"], "complete");
        let inventory = inputs.inventory(held, &|| Ok(())).unwrap().unwrap();
        let graph = state
            .resume(&inventory, held + inputs.retained_bytes(), &|| Ok(()))
            .unwrap();
        assert_eq!(
            serde_json::to_value(&graph).unwrap(),
            body["outcome"]["graph"]
        );
        assert_eq!(graph.content_hash(), plan.dependency_graph_hash().unwrap());
        assert_eq!(
            graph.scopes().all_registered.physical_rows,
            inventory.registered_samples()
        );
        (inventory.registered_samples(), 0)
    } else {
        assert_eq!(body["outcome"]["kind"], "unavailable");
        assert_eq!(
            body["outcome"]["failed_source_indices"],
            serde_json::to_value(plan.failed_dependency_sources()).unwrap()
        );
        assert!(body["outcome"].get("graph").is_none());
        assert!(inputs.inventory(held, &|| Ok(())).unwrap().is_none());
        assert_eq!(
            inputs.failures().len(),
            plan.failed_dependency_sources().len()
        );
        (0, inputs.failures().len())
    };
    drop(inputs);
    drop(body);
    // Cumulative-floor and rejection checks live on the small original, not every nonempty source.
    if rows == 0 {
        let strong = ValidationStatisticsUsage {
            source_bytes: initial.source_bytes.max(durable.source_bytes),
            reference_visits: initial.reference_visits.max(durable.reference_visits),
            workspace_peak_bytes: initial
                .workspace_peak_bytes
                .max(durable.workspace_peak_bytes),
        };
        if failed == 0 {
            assert!(
                durable.reference_visits > initial.reference_visits,
                "zero fixture must exercise raising the prefix after selection, not just equal prefixes"
            );
        }
        let extra = reserved + content.capacity();
        let repeated = Box::pin(prepare_validation_dependencies(
            store,
            query(strong, extra),
            &|| Ok(()),
        ))
        .await
        .unwrap();
        assert_eq!(repeated.content(), content);
        assert_eq!(
            repeated.usage(),
            usage,
            "raising the historical prefix must retain pre-read selection and read costs"
        );
        drop(repeated);
        let mut wrong = query(usage, extra);
        wrong.unit_ordinal = plan
            .units()
            .iter()
            .find(|u| !matches!(u.work, ValidationStatisticsWork::CompleteDependencies))
            .unwrap()
            .ordinal;
        let error = Box::pin(prepare_validation_dependencies(store, wrong, &|| Ok(())))
            .await
            .err()
            .unwrap();
        assert!(
            matches!(error,AppError::Domain(ref d) if d.field=="validation_dependency_unit_kind"),
            "{error:?}"
        );
        let mut over = query(usage, extra);
        over.previous_usage.source_bytes = ValidationRules::baseline().maximum_source_bytes - 1;
        assert_eq!(
            Box::pin(prepare_validation_dependencies(store, over, &|| Ok(())))
                .await
                .err()
                .unwrap()
                .code(),
            "capacity_exceeded"
        );
        let mut late = query(usage, extra);
        late.previous_usage.reference_visits = ValidationRules::baseline().maximum_visits;
        assert_eq!(
            Box::pin(prepare_validation_dependencies(store, late, &|| Ok(())))
                .await
                .err()
                .unwrap()
                .code(),
            "capacity_exceeded"
        );
        if failed > 0 {
            Box::pin(failure_budget::verify(store, query(initial, extra), strong)).await;
        }
    }
    eprintln!(
        "fixed CompleteDependencies: rows={rows} failed={failed}; full original body/unit/products/clocks, graph transfer and cumulative floor preserved; {:.3}s",
        started.elapsed().as_secs_f64()
    );
}
