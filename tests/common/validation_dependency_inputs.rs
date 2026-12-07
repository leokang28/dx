//! Exercise only the new complete-input boundary, using already prepared/persisted originals.
use dx::{
    application::{
        error::AppError, validation_dependency_graph::prepare_validation_dependency_graph,
        validation_dependency_inputs::ValidationDependencyInputRepository,
        validation_statistics_registration::ValidationStatisticsQuery,
    },
    domain::validation_rules::ValidationRules,
    infrastructure::facts::PgStore,
};
use serde_json::Value;
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};

pub(super) async fn verify(store: &PgStore, query: ValidationStatisticsQuery<'_>) {
    let start = Instant::now();
    let original_bytes = query.previous_source_bytes;
    let original_visits = query.previous_visits;
    let id = query.protocol_id;
    let encoding = query.expected;
    let reserved = query.reserved_bytes;
    let timeout = query.timeout_seconds;
    let actual = Box::pin(store.validation_dependency_inputs(query, &|| Ok(())))
        .await
        .unwrap();
    let statistics = actual.statistics();
    assert_eq!(statistics.protocol_id(), id);
    assert_eq!(statistics.content_hash(), encoding.content_hash());
    assert_eq!(statistics.plan_hash(), encoding.plan_hash());
    assert!(statistics.source_bytes_used() > original_bytes);
    assert!(statistics.reference_visits() > original_visits);
    let expected: Value = serde_json::from_str(encoding.content()).unwrap();
    let contents = serde_json::to_value(actual.contents()).unwrap();
    let held = reserved
        + encoding.retained_bytes()
        + 4 * (encoding.content().len() + serde_json::to_vec(&contents).unwrap().len());
    let sources = expected["inventory"]["sources"].as_array().unwrap();
    let projections = contents["collector"]["sources"].as_array().unwrap();
    assert_eq!(sources.len(), statistics.source_count());
    assert_eq!(projections.len(), sources.len());
    let mut failed = 0;
    let mut rows = 0;
    for (index, source) in sources.iter().enumerate() {
        match source["kind"].as_str().unwrap() {
            "published" => {
                let original = &source["source"];
                let projection = &projections[index];
                assert_eq!(projection["source_hash"], original["source_hash"]);
                let count = original["original_counts"]["registered"].as_u64().unwrap() as usize;
                assert_eq!(projection["facts"]["rows"].as_array().unwrap().len(), count);
                rows += count;
            }
            "failed" => {
                assert!(projections[index].is_null());
                let failure = &actual.failures()[failed];
                assert_eq!(failure.source_index(), index);
                assert_eq!(
                    serde_json::to_value(failure.failure()).unwrap(),
                    source["source"]
                );
                failed += 1;
            }
            other => panic!("unexpected original outcome {other}"),
        }
    }
    assert_eq!(failed, actual.failures().len());
    if failed == 0 {
        let inventory = actual.inventory(held, &|| Ok(())).unwrap().unwrap();
        assert_eq!(inventory.registered_samples(), rows);
        let graph = prepare_validation_dependency_graph(
            &inventory,
            held + actual.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        assert_eq!(
            graph.content_hash(),
            expected["strata"]["dependency_graph_hash"]
        );
        let body = serde_json::to_vec(&graph).unwrap();
        let working = held + actual.retained_bytes() + body.capacity();
        let state = graph.into_state(working, &|| Ok(())).unwrap();
        assert_eq!(serde_json::to_vec(&state).unwrap(), body);
        let restored = state.resume(&inventory, working, &|| Ok(())).unwrap();
        assert_eq!(serde_json::to_vec(&restored).unwrap(), body);
        assert_eq!(restored.scopes().all_registered.physical_rows, rows);
        // Moving the state must not bypass the final cancellation or the joint workspace limit.
        let state = restored.into_state(working, &|| Ok(())).unwrap();
        let calls = AtomicUsize::new(0);
        assert_eq!(
            state
                .resume(&inventory, working, &|| {
                    if calls.fetch_add(1, Ordering::Relaxed) == 1 {
                        Err(AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                })
                .err()
                .unwrap()
                .code(),
            "work_timeout"
        );
        let graph = prepare_validation_dependency_graph(&inventory, working, &|| Ok(())).unwrap();
        assert_eq!(
            graph
                .into_state(usize::MAX, &|| Ok(()))
                .err()
                .unwrap()
                .code(),
            "capacity_exceeded"
        );
    } else {
        assert!(actual.inventory(held, &|| Ok(())).unwrap().is_none());
        assert!(expected["strata"]["dependency_graph_hash"].is_null());
    }
    let used_bytes = statistics.source_bytes_used() - original_bytes;
    let used_visits = statistics.reference_visits() - original_visits;
    drop(actual);
    // The small source carries the new cumulative-budget boundary. Nonempty fixtures only
    // verify full original projections and unchanged graph/representatives.
    if rows == 0 && failed == 0 {
        let rules = ValidationRules::baseline();
        let repeat = |bytes, visits| ValidationStatisticsQuery {
            protocol_id: id,
            expected: encoding,
            reserved_bytes: held,
            previous_source_bytes: bytes,
            previous_visits: visits,
            timeout_seconds: timeout,
        };
        let exact = Box::pin(store.validation_dependency_inputs(
            repeat(
                rules.maximum_source_bytes - used_bytes,
                rules.maximum_visits - used_visits,
            ),
            &|| Ok(()),
        ))
        .await
        .unwrap();
        assert_eq!(
            exact.statistics().source_bytes_used(),
            rules.maximum_source_bytes
        );
        assert_eq!(exact.statistics().reference_visits(), rules.maximum_visits);
        assert_eq!(serde_json::to_value(exact.contents()).unwrap(), contents);
        drop(exact);
        assert_eq!(
            Box::pin(store.validation_dependency_inputs(
                repeat(rules.maximum_source_bytes - used_bytes + 1, original_visits),
                &|| Ok(())
            ))
            .await
            .err()
            .unwrap()
            .code(),
            "capacity_exceeded"
        );
    }
    eprintln!(
        "complete dependency inputs: sources={} rows={} failed={} elapsed={:.3}s",
        sources.len(),
        rows,
        failed,
        start.elapsed().as_secs_f64()
    );
}
