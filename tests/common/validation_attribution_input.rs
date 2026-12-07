//! Actual day reads reuse existing originals; no model fitting or new upstream per assertion.
use dx::{
    application::{
        comparison_feature_sources::ComparisonMaterialKind,
        comparison_member_sources::ComparisonMemberDay,
        comparison_queries::ComparisonView,
        validation_attribution::ValidationAttributionDay,
        validation_input_reads::{
            ValidationInputQuery, ValidationInputReader, ValidationInputRepository,
        },
    },
    domain::{research_capabilities::ResearchFeatureFamily, validation_rules::ValidationRules},
    infrastructure::facts::PgStore,
};
use serde_json::Value;
use sqlx::PgPool;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) async fn assert_empty(pool: &PgPool, store: &PgStore, view: &ComparisonView) {
    let (id, _) = super::validation_input_reads::register(store, view, false).await;
    let one = super::comparison_body_queries::readonly(pool).await;
    let reader_store = PgStore::for_fixtures(one.clone());
    let stop = AtomicBool::new(false);
    let check = || {
        if stop.load(Ordering::SeqCst) {
            Err(dx::domain::error::DomainError::new(
                "cancelled",
                "synthetic_attribution_input",
                "cancelled",
            )
            .into())
        } else {
            Ok(())
        }
    };
    let reader = reader_store
        .validation_inputs(
            ValidationInputQuery {
                protocol_id: id,
                scenario_id: "main",
                comparison: &view.context,
                reserved_bytes: 8192,
                previous_source_bytes: 17,
                previous_visits: 19,
                timeout_seconds: 300,
            },
            &check,
        )
        .await
        .unwrap();
    Box::pin(assert_day(&reader, 0, 8192, None)).await;
    Box::pin(assert_snapshot(pool, store, &reader, 8192)).await;
    let used = reader.usage().unwrap();
    stop.store(true, Ordering::SeqCst);
    assert_eq!(
        reader.attribution_day(0, 8192).await.unwrap_err().code(),
        "cancelled"
    );
    assert_eq!(reader.usage().unwrap(), used);
    stop.store(false, Ordering::SeqCst);
    reader.close().await.unwrap();
    assert_eq!(one.size(), 1);
    one.close().await;
}

pub(super) async fn assert_day(
    reader: &(impl ValidationInputReader + Sync),
    ordinal: usize,
    reserved: usize,
    expected_members: Option<&ComparisonMemberDay>,
) {
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let used = reader.usage().unwrap();
    assert_eq!(
        reader
            .attribution_day(ordinal, maximum)
            .await
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        reader
            .attribution_day(usize::MAX, reserved)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(reader.usage().unwrap(), used);
    let inputs = reader.inputs();
    let source = inputs.source(reserved, &|| reader.check()).unwrap();
    let held = reserved + source.retained_bytes();
    let before = reader.usage().unwrap();
    let pair = reader.attribution_day(ordinal, held).await.unwrap();
    if let Some(expected) = expected_members {
        assert!(
            !expected.proofs().is_empty(),
            "exercise actual independent member proof material"
        );
        assert_eq!(
            serde_json::to_value(&pair.1).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
    }
    let after = reader.usage().unwrap();
    assert!(
        after.source_bytes > before.source_bytes
            && after.reference_visits > before.reference_visits
    );
    let audit =
        ValidationAttributionDay::bind(&source, &pair.0, &pair.1, reserved, &|| reader.check())
            .unwrap();
    let expected = audit.original_day();
    assert_eq!(
        pair.0.content_hash(),
        expected.source_material_hashes[&ComparisonMaterialKind::Links]
    );
    assert_eq!(
        pair.1.content_hash(),
        expected.source_material_hashes[&ComparisonMaterialKind::Members]
    );
    assert_eq!(pair.0.candidates().len(), expected.candidates);
    assert_eq!(pair.1.candidates().len(), expected.candidates);
    let capabilities = &inputs
        .original()
        .research()
        .prepared
        .source
        .capabilities
        .days[ordinal];
    assert_eq!(
        audit.original_links().content_hash,
        capabilities.evidence_hashes[&ResearchFeatureFamily::DynamicLinks]
    );
    assert_eq!(
        audit.original_members().content_hash,
        capabilities.evidence_hashes[&ResearchFeatureFamily::ValidatedMembers]
    );
    let full = serde_json::to_vec(&pair).unwrap();
    assert!(held + 3 * full.len() < maximum);
    let candidates = expected.candidates;
    let links = pair.0.evidence().links.len();
    let runs = pair.1.material().inventory.runs.len();
    let proofs = pair.1.proofs().len();
    drop(audit);
    drop(pair);
    let again = reader
        .attribution_day(ordinal, held + full.len())
        .await
        .unwrap();
    let next = reader.usage().unwrap();
    assert_eq!(serde_json::to_vec(&again).unwrap(), full);
    assert_eq!(
        next.source_bytes - after.source_bytes,
        after.source_bytes - before.source_bytes
    );
    assert_eq!(
        next.reference_visits - after.reference_visits,
        after.reference_visits - before.reference_visits
    );
    eprintln!(
        "validation attribution input: day={ordinal} candidates={candidates} complete_links={links} member_runs={runs} proofs={proofs}; repeated full original material and cumulative bytes/visits preserved"
    );
}

pub(super) async fn assert_members(
    pool: &PgPool,
    store: &PgStore,
    view: &ComparisonView,
    members: &ComparisonMemberDay,
) {
    let (id, _) = super::validation_input_reads::register(store, view, false).await;
    let one = super::comparison_body_queries::readonly(pool).await;
    let reader_store = PgStore::for_fixtures(one.clone());
    let held = 3 * serde_json::to_vec(members).unwrap().len()
        + 3 * serde_json::to_vec(view).unwrap().len()
        + 8192;
    let reader = reader_store
        .validation_inputs(
            ValidationInputQuery {
                protocol_id: id,
                scenario_id: "main",
                comparison: &view.context,
                reserved_bytes: held,
                previous_source_bytes: 0,
                previous_visits: 0,
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    Box::pin(assert_day(&reader, 0, held, Some(members))).await;
    reader.close().await.unwrap();
    assert_eq!(one.size(), 1);
    one.close().await;
}

pub(super) async fn assert_snapshot(
    pool: &PgPool,
    store: &PgStore,
    reader: &(impl ValidationInputReader + Sync),
    reserved: usize,
) {
    let inputs = reader.inputs();
    let source = &inputs.original().research().prepared.source.day_sources[0];
    let original: Value =
        sqlx::query_scalar("SELECT to_jsonb(r) FROM theme_evidence_run r WHERE id=$1")
            .bind(source.evidence_run_id)
            .fetch_one(pool)
            .await
            .unwrap();
    let count = original["expected_links"].as_i64().unwrap();
    let alter = |count| async move {
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SET LOCAL session_replication_role=replica")
            .execute(&mut *tx)
            .await
            .unwrap();
        assert_eq!(
            sqlx::query("UPDATE theme_evidence_run SET expected_links=$2 WHERE id=$1")
                .bind(source.evidence_run_id)
                .bind(count as i32)
                .execute(&mut *tx)
                .await
                .unwrap()
                .rows_affected(),
            1
        );
        tx.commit().await.unwrap();
    };
    // An actual committed same-root corruption is visible only to a later snapshot.
    alter(count + 1).await;
    let original_pair = reader.attribution_day(0, reserved).await;
    let later = store
        .validation_inputs(
            ValidationInputQuery {
                protocol_id: inputs.registration().job().id,
                scenario_id: inputs.scenario_id(),
                comparison: &inputs.original().origin().view().context,
                reserved_bytes: reserved + inputs.retained_bytes(),
                previous_source_bytes: 0,
                previous_visits: 0,
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await;
    let error = match later {
        Err(error) => Some(error),
        Ok(later) => {
            let result = later.attribution_day(0, reserved).await;
            let _ = later.close().await;
            result.err()
        }
    };
    alter(count).await;
    let restored: Value =
        sqlx::query_scalar("SELECT to_jsonb(r) FROM theme_evidence_run r WHERE id=$1")
            .bind(source.evidence_run_id)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(restored, original);
    let pair = original_pair.unwrap();
    assert_eq!(pair.0.window().run.expected_links, count as usize);
    assert_eq!(
        error
            .expect("later physical corruption must be rejected")
            .code(),
        "context_conflict"
    );
    eprintln!(
        "validation attribution input: original RR preserves both materials across a real commit; later same-root damage rejected and original full row restored"
    );
}
