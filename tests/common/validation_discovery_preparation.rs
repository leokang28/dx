//! Original Summary evidence uses the same existing complete source and bounded read port.
use dx::{
    application::{
        error::AppError,
        validation_discovery::ValidationDiscoveryAudit,
        validation_discovery_preparation::{
            ValidationDiscoveryPreparation, prepare_validation_discovery,
        },
        validation_input_reads::ValidationInputReader,
        validation_statistics_encoding::ValidationStatisticsEncoding,
        validation_statistics_inputs::{
            ValidationStatisticsInputQuery, ValidationStatisticsInputReader,
            ValidationStatisticsInputRepository,
        },
        validation_statistics_registration::{
            ValidationStatisticsQuery, ValidationStatisticsUsage,
        },
        validation_work_plan::{ValidationStatisticsPlan, ValidationStatisticsWork},
    },
    domain::{policy::content_hash, validation_rules::ValidationRules},
    infrastructure::facts::PgStore,
};
use serde_json::Value;
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::sync::Arc;
use uuid::Uuid;

pub(super) async fn verify(
    pool: &PgPool,
    id: Uuid,
    encoding: Arc<ValidationStatisticsEncoding>,
    plan: Arc<ValidationStatisticsPlan>,
    reserved: usize,
) {
    let pool = pool.clone();
    tokio::spawn(
        async move { Box::pin(verify_inner(&pool, id, &encoding, &plan, reserved)).await },
    )
    .await
    .unwrap();
}

struct Case<'a> {
    id: Uuid,
    encoding: &'a ValidationStatisticsEncoding,
    plan: &'a ValidationStatisticsPlan,
    reserved: usize,
    usage: ValidationStatisticsUsage,
}
impl Case<'_> {
    fn query(&self) -> ValidationDiscoveryPreparation<'_> {
        ValidationDiscoveryPreparation {
            protocol_id: self.id,
            source_index: 0,
            plan: self.plan,
            encoding: self.encoding,
            previous_usage: self.usage,
            reserved_bytes: self.reserved,
            timeout_seconds: 300,
        }
    }
}
async fn snapshot(pool: &PgPool, id: Uuid) -> Value {
    sqlx::query_scalar("SELECT jsonb_build_object('parent',(SELECT to_jsonb(j) FROM m1_job j WHERE id=$1),'plan',(SELECT to_jsonb(p) FROM validation_statistics_plan p WHERE job_id=$1),'receipts',(SELECT jsonb_agg(to_jsonb(r) ORDER BY ordinal) FROM validation_statistics_receipt r WHERE job_id=$1),'evaluation_sources',(SELECT count(*) FROM validation_evaluation_source WHERE job_id=$1))")
        .bind(id).fetch_one(pool).await.unwrap()
}

async fn verify_inner(
    pool: &PgPool,
    id: Uuid,
    encoding: &ValidationStatisticsEncoding,
    plan: &ValidationStatisticsPlan,
    reserved: usize,
) {
    let before = snapshot(pool, id).await;
    let one = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let store = PgStore::for_fixtures(one.clone());
    let mut case = Case {
        id,
        encoding,
        plan,
        reserved: reserved + 4 * serde_json::to_vec(&before).unwrap().len(),
        usage: ValidationStatisticsUsage {
            source_bytes: 17,
            reference_visits: encoding.reference_visits().max(plan.reference_visits()),
            workspace_peak_bytes: 65536,
        },
    };
    let reader = store
        .statistics_validation_inputs(
            ValidationStatisticsInputQuery {
                statistics: ValidationStatisticsQuery {
                    protocol_id: id,
                    expected: encoding,
                    reserved_bytes: case.reserved + plan.retained_bytes() + 65536,
                    previous_source_bytes: case.usage.source_bytes,
                    previous_visits: case.usage.reference_visits,
                    timeout_seconds: 300,
                },
                source_index: 0,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let input = reader.input();
    let inputs = input.inputs();
    let original = inputs.original();
    let request = inputs.registration().document().request();
    let expected = ValidationDiscoveryAudit::bind(
        &request.manifest,
        inputs.scenario_id(),
        original.origin(),
        original.summary(),
        &request.rules,
        case.reserved
            + encoding.retained_bytes()
            + plan.retained_bytes()
            + reader.statistics().retained_bytes()
            + inputs.registration().retained_bytes()
            + serde_json::to_vec(original.research()).unwrap().len()
            + 65536,
        &|| input.check(),
    )
    .unwrap();
    let expected: Value = serde_json::to_value(expected).unwrap();
    let durable = reader.statistics().durable_usage();
    let read = reader.close().await.unwrap();
    let read_delta = read.source_bytes - case.usage.source_bytes;
    case.reserved += 4 * serde_json::to_vec(&expected).unwrap().len();
    let actual = Box::pin(prepare_validation_discovery(&store, case.query(), &|| {
        Ok(())
    }))
    .await
    .unwrap();
    let body: Value = serde_json::from_str(actual.content()).unwrap();
    assert_eq!(body["version"], "m4-validation-discovery-preparation-v1");
    assert_eq!(body["identity"]["protocol_id"], id.to_string());
    assert_eq!(body["identity"]["source_index"], 0);
    assert_eq!(body["statistics_hash"], encoding.content_hash());
    assert_eq!(body["plan_hash"], plan.content_hash());
    assert_eq!(body["original_policy"], expected);
    assert_eq!(actual.protocol_id(), id);
    assert_eq!(actual.source_index(), 0);
    assert_eq!(actual.statistics_hash(), encoding.content_hash());
    assert_eq!(actual.plan_hash(), plan.content_hash());
    assert_eq!(actual.discovery_hash(), expected["content_hash"]);
    assert_eq!(
        actual.registered_samples(),
        expected["original_counts"]["registered"].as_u64().unwrap() as usize
    );
    let unit = plan
        .units()
        .iter()
        .find(|u| {
            matches!(
                u.work,
                ValidationStatisticsWork::SourceComplete { source_index: 0 }
            )
        })
        .unwrap();
    assert_eq!(actual.unit_ordinal(), unit.ordinal);
    assert_eq!(actual.unit_hash(), unit.content_hash);
    assert_eq!(body["unit_hash"], unit.content_hash);
    assert_eq!(actual.content_hash(), content_hash(&body).unwrap());
    assert!(actual.retained_bytes() >= actual.content().len());
    assert_eq!(
        actual.usage().source_bytes,
        case.usage.source_bytes.max(durable.source_bytes) + read_delta
    );
    case.usage = actual.usage();
    case.reserved += actual.retained_bytes() + 4 * serde_json::to_vec(&body).unwrap().len();
    let repeated = Box::pin(prepare_validation_discovery(&store, case.query(), &|| {
        Ok(())
    }))
    .await
    .unwrap();
    assert_eq!(repeated.content(), actual.content());
    assert_eq!(repeated.content_hash(), actual.content_hash());
    assert_eq!(
        repeated.usage().source_bytes,
        actual.usage().source_bytes + read_delta
    );
    assert!(repeated.usage().reference_visits > actual.usage().reference_visits);
    if actual.registered_samples() == 0 {
        for timeout in [0, 301] {
            let mut q = case.query();
            q.timeout_seconds = timeout;
            assert_eq!(
                prepare_validation_discovery(&store, q, &|| Ok(()))
                    .await
                    .unwrap_err()
                    .code(),
                "context_conflict"
            );
        }
        let mut q = case.query();
        q.source_index = usize::MAX;
        assert_eq!(
            prepare_validation_discovery(&store, q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        let mut q = case.query();
        q.reserved_bytes = ValidationRules::baseline().maximum_frozen_bytes;
        assert_eq!(
            prepare_validation_discovery(&store, q, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        assert_eq!(
            prepare_validation_discovery(&store, case.query(), &|| Err(AppError::WorkTimeout))
                .await
                .unwrap_err()
                .code(),
            "work_timeout"
        );
    }
    assert_eq!(snapshot(pool, id).await, before);
    assert_eq!(one.size(), 1);
    one.close().await;
    eprintln!(
        "actual discovery preparation: {} original samples, complete detection/delay/unknown evidence and canonical replay preserved; no source completion granted",
        actual.registered_samples()
    );
}
