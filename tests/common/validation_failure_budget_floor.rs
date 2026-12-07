//! Existing failure work must include its pre-read selection when raising the durable prefix.
use super::*;
use dx::application::{
    validation_failed_source_preparation::{
        ValidationFailedSourcePreparation, prepare_validation_failed_source,
    },
    validation_threshold_preparation::{
        ValidationThresholdPreparation, prepare_validation_threshold_failure,
    },
};

struct Case<'a> {
    store: &'a PgStore,
    request: ValidationDependencyPreparation<'a>,
    source: usize,
    threshold_unit: usize,
    scenario: String,
}
impl Case<'_> {
    async fn measure(
        &self,
        threshold: bool,
        usage: ValidationStatisticsUsage,
        extra: usize,
    ) -> (String, ValidationStatisticsUsage) {
        let q = &self.request;
        if threshold {
            let result = Box::pin(prepare_validation_threshold_failure(
                self.store,
                ValidationThresholdPreparation {
                    protocol_id: q.protocol_id,
                    scenario_id: &self.scenario,
                    unit_ordinal: self.threshold_unit,
                    plan: q.plan,
                    encoding: q.encoding,
                    previous_usage: usage,
                    reserved_bytes: q.reserved_bytes + extra,
                    timeout_seconds: 300,
                },
                &|| Ok(()),
            ))
            .await
            .unwrap();
            (result.content().to_owned(), result.usage())
        } else {
            let result = Box::pin(prepare_validation_failed_source(
                self.store,
                ValidationFailedSourcePreparation {
                    protocol_id: q.protocol_id,
                    source_index: self.source,
                    plan: q.plan,
                    encoding: q.encoding,
                    previous_usage: usage,
                    reserved_bytes: q.reserved_bytes + extra,
                    timeout_seconds: 300,
                },
                &|| Ok(()),
            ))
            .await
            .unwrap();
            (result.content().to_owned(), result.usage())
        }
    }
}

pub(super) async fn verify(
    store: &PgStore,
    request: ValidationDependencyPreparation<'_>,
    strong: ValidationStatisticsUsage,
) {
    let weak = request.previous_usage;
    assert!(
        strong.reference_visits > weak.reference_visits,
        "fixture must actually raise the historical visit prefix"
    );
    let source = request.plan.failed_dependency_sources()[0];
    let (threshold_unit, scope) = request
        .plan
        .units()
        .iter()
        .find_map(|u| match u.work {
            ValidationStatisticsWork::ThresholdFailedSource {
                scope_index,
                source_index,
            } if source_index == source => Some((u.ordinal, scope_index)),
            _ => None,
        })
        .expect("original failure fixture must retain its threshold work");
    let scenario = {
        let body: Value = serde_json::from_str(request.encoding.content()).unwrap();
        body["catalog"]["contents"]["scopes"][scope]["scope"]["scenario_id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let case = Case {
        store,
        request,
        source,
        threshold_unit,
        scenario,
    };
    let mut mismatches = vec![];
    for threshold in [false, true] {
        let (body, first) = Box::pin(case.measure(threshold, weak, 0)).await;
        let (again, second) = Box::pin(case.measure(threshold, strong, body.capacity())).await;
        assert_eq!(
            body, again,
            "normalizing only the historical prefix cannot change original failure evidence"
        );
        eprintln!(
            "failure prefix accounting: threshold={threshold} caller={} durable={} weak_result={} normalized_result={}",
            weak.reference_visits,
            strong.reference_visits,
            first.reference_visits,
            second.reference_visits
        );
        if first != second {
            mismatches.push((threshold, first, second));
        }
    }
    assert!(
        mismatches.is_empty(),
        "pre-read selection was absorbed by the durable prefix: {mismatches:?}"
    );
}
