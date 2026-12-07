//! Actual threshold failure reuses the original terminal source, plan and physical fixture.
use super::*;
use dx::application::{
    validation_failed_source_preparation::PreparedValidationFailedSource,
    validation_threshold_preparation::{
        ValidationThresholdPreparation, prepare_validation_threshold_failure,
    },
    validation_work_plan::ValidationStatisticsWork,
};

fn query<'a>(
    case: &'a Case<'_>,
    unit: usize,
    usage: ValidationStatisticsUsage,
    reserved: usize,
) -> ValidationThresholdPreparation<'a> {
    ValidationThresholdPreparation {
        protocol_id: case.id,
        scenario_id: "threshold",
        unit_ordinal: unit,
        plan: case.plan,
        encoding: case.encoding,
        previous_usage: usage,
        reserved_bytes: reserved,
        timeout_seconds: 300,
    }
}

pub(super) async fn verify(
    store: &PgStore,
    case: &Case<'_>,
    original: &Value,
    first: &PreparedValidationFailedSource,
) {
    let started = Instant::now();
    let units: Vec<_> = case
        .plan
        .units()
        .iter()
        .filter(|u| {
            matches!(
                u.work,
                ValidationStatisticsWork::ThresholdFailedSource {
                    source_index: 0,
                    ..
                }
            )
        })
        .collect();
    assert_eq!(units.len(), 1);
    let unit = units[0];
    let result = Box::pin(prepare_validation_threshold_failure(
        store,
        query(case, unit.ordinal, first.usage(), case.reserved),
        &|| Ok(()),
    ))
    .await
    .unwrap();
    assert_eq!(result.protocol_id(), case.id);
    assert_eq!(result.scenario_id(), "threshold");
    assert_eq!(result.source_index(), first.source_index());
    assert_eq!(result.unit_ordinal(), unit.ordinal);
    assert_eq!(result.unit_hash(), unit.content_hash);
    assert_eq!(result.failure_hash(), first.failure_hash());
    assert!(result.usage().source_bytes > first.usage().source_bytes);
    assert!(result.usage().reference_visits > first.usage().reference_visits);
    let content = result.content().to_owned();
    let root = result.content_hash().to_owned();
    let usage = result.usage();
    let body: Value = serde_json::from_str(&content).unwrap();
    assert_eq!(
        body["failure"], *original,
        "all original terminal fields, error, time and missing predictions stay complete"
    );
    assert_eq!(body["unit"], serde_json::to_value(unit).unwrap());
    assert_eq!(body["scope"]["scenario"]["scenario_id"], "threshold");
    assert_eq!(body["failure"]["scenario_id"], "main");
    let mut products = vec![body["scope"]["scope_product_index"].as_u64().unwrap() as usize];
    products.extend(
        body["scope"]["contrasts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["product_index"].as_u64().unwrap() as usize),
    );
    products.sort_unstable();
    assert_eq!(
        products, unit.products,
        "all original directed contrasts and scope obligation preserved"
    );
    for key in ["registered_samples", "pages", "detection", "delay"] {
        assert!(body.get(key).is_none());
    }
    assert_eq!(content_hash(&body).unwrap(), root);
    drop(body);
    drop(result);
    let extra = case.reserved + content.capacity() + root.capacity();
    let repeated = Box::pin(prepare_validation_threshold_failure(
        store,
        query(case, unit.ordinal, usage, extra),
        &|| Ok(()),
    ))
    .await
    .unwrap();
    assert_eq!(repeated.content(), content);
    assert_eq!(repeated.content_hash(), root);
    assert!(repeated.usage().source_bytes > usage.source_bytes);
    assert!(repeated.usage().reference_visits > usage.reference_visits);
    let usage = repeated.usage();
    drop(repeated);
    // Original non-threshold failure is a distinct work unit, even for the same source.
    let wrong = Box::pin(prepare_validation_threshold_failure(
        store,
        query(case, first.unit_ordinal(), usage, extra),
        &|| Ok(()),
    ))
    .await
    .err()
    .unwrap();
    assert!(
        matches!(wrong,AppError::Domain(ref d) if d.field=="validation_threshold_failure_unit"),
        "{wrong:?}"
    );
    let mut q = query(case, unit.ordinal, usage, extra);
    q.previous_usage.source_bytes = ValidationRules::baseline().maximum_source_bytes - 1;
    let over = Box::pin(prepare_validation_threshold_failure(store, q, &|| Ok(())))
        .await
        .err()
        .unwrap();
    assert_eq!(over.code(), "capacity_exceeded");
    eprintln!(
        "actual fixed threshold failure: original source kind/state/body, complete declared products, higher-cost canonical repeat, distinct original unit and cumulative budget verified; elapsed={:.3}s",
        started.elapsed().as_secs_f64()
    );
}
