use super::*;
use crate::application::{
    error::AppError, validation_comparison_model_history::ValidationComparisonModelHistory,
    validation_research_input_history::ValidationResearchInputHistory,
    validation_reservation_scopes::ValidationReservationScopes,
};
use std::sync::atomic::{AtomicUsize, Ordering};

// Synthetic empty sections exercise composition only; actual nonempty bodies are supplied
// by the existing PostgreSQL source and reservation fixtures.
pub(crate) fn empty() -> ValidationSourceHistory {
    let id = Uuid::from_u128(17);
    let at = DateTime::from_timestamp(1000, 0).unwrap();
    let mut history = ValidationSourceHistory {
        version: "m4-validation-source-history-v7",
        prior_scans: Vec::new(),
        research: Box::new(ValidationResearchInputHistory {
            version: "m4-validation-research-input-history-v3",
            protocol_id: id,
            protocol_hash: "a".repeat(64),
            inventory_hash: "b".repeat(64),
            snapshot_revision: 7,
            snapshot_read_at: at,
            sources: vec![],
            publications: vec![],
            content_hash: "c".repeat(64),
            retained: 0,
            source_bytes: 200,
            visits: 20,
        }),
        comparisons: Box::new(ValidationComparisonModelHistory {
            version: "m4-validation-comparison-model-history-v4",
            protocol_id: id,
            protocol_hash: "a".repeat(64),
            inventory_hash: "b".repeat(64),
            snapshot_revision: 7,
            snapshot_read_at: at,
            sources: vec![],
            content_hash: "d".repeat(64),
            retained: 0,
            source_bytes: 300,
            visits: 30,
        }),
        reservations: Box::new(ValidationReservationScopes {
            version: "m4-validation-reservation-scopes-v3",
            protocol_id: id,
            protocol_hash: "a".repeat(64),
            inventory_hash: "b".repeat(64),
            snapshot_revision: 7,
            snapshot_read_at: at,
            reservations: vec![],
            content_hash: "e".repeat(64),
            source_bytes: 100,
            visits: 10,
            retained_extra: 0,
        }),
        catalog: Vec::new(),
        content_hash: "f".repeat(64),
        retained: 0,
        source_bytes: 300,
        visits: 30,
    };
    history.retained =
        3 * size(&history, ValidationRules::baseline().maximum_frozen_bytes).unwrap() + 65536;
    history
}
#[test]
fn empty_sources_keep_one_original_anchor_and_do_not_invent_uses() {
    let original = empty();
    let uses = prepare_validation_history_uses(&original, 0, 37, &|| Ok(())).unwrap();
    assert!(std::ptr::eq(uses.original(), &original));
    assert!(std::ptr::eq(
        uses.research().original(),
        original.research()
    ));
    assert!(std::ptr::eq(
        uses.comparisons().original(),
        original.comparisons()
    ));
    assert_eq!(uses.source_counts(), &[0, 0, 0]);
    assert_eq!(uses.use_counts(), &[0, 0, 0]);
    assert_eq!(uses.source_bytes_used(), 300);
    assert!(uses.retained_bytes() > original.retained_bytes());
    let v = serde_json::to_value(&uses).unwrap();
    assert_eq!(v["snapshot_revision"], 7);
    assert_eq!(
        v["protocol_id"],
        original.research().protocol_id.to_string()
    );
    assert_eq!(v["source_history_hash"], original.content_hash());
    assert_eq!(
        v["research"]["original_history_hash"],
        original.research().content_hash()
    );
    assert_eq!(
        v["comparisons"]["original_history_hash"],
        original.comparisons().content_hash()
    );
    let again = prepare_validation_history_uses(&original, 1234, 100, &|| Ok(())).unwrap();
    assert_eq!(again.content_hash(), uses.content_hash());
    assert_eq!(serde_json::to_value(&again).unwrap(), v);
    assert_eq!(again.reference_visits() - 100, uses.reference_visits() - 37);
}
#[test]
fn no_independent_protocol_scope_or_snapshot_can_enter_the_combined_view() {
    for section in 0..2 {
        for field in 0..5 {
            let mut h = empty();
            let (id, protocol, inventory, revision, at) = if section == 0 {
                let x = &mut h.comparisons;
                (
                    &mut x.protocol_id,
                    &mut x.protocol_hash,
                    &mut x.inventory_hash,
                    &mut x.snapshot_revision,
                    &mut x.snapshot_read_at,
                )
            } else {
                let x = &mut h.reservations;
                (
                    &mut x.protocol_id,
                    &mut x.protocol_hash,
                    &mut x.inventory_hash,
                    &mut x.snapshot_revision,
                    &mut x.snapshot_read_at,
                )
            };
            match field {
                0 => *id = Uuid::from_u128(18),
                1 => *protocol = "1".repeat(64),
                2 => *inventory = "2".repeat(64),
                3 => *revision += 1,
                _ => *at += chrono::Duration::microseconds(1),
            }
            assert_eq!(
                prepare_validation_history_uses(&h, 0, 30, &|| Ok(()))
                    .unwrap_err()
                    .code(),
                "context_conflict"
            );
        }
    }
}
#[test]
fn all_section_prefixes_and_exact_joint_visit_limit_remain_cumulative() {
    let original = empty();
    assert_eq!(
        prepare_validation_history_uses(&original, 0, 29, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    for source in 0..3 {
        for bytes in [true, false] {
            let mut h = empty();
            let (b, v) = match source {
                0 => (&mut h.research.source_bytes, &mut h.research.visits),
                1 => (&mut h.comparisons.source_bytes, &mut h.comparisons.visits),
                _ => (&mut h.reservations.source_bytes, &mut h.reservations.visits),
            };
            if bytes {
                *b = 301;
            } else {
                *v = 31;
            }
            assert_eq!(
                prepare_validation_history_uses(&h, 0, 40, &|| Ok(()))
                    .unwrap_err()
                    .code(),
                "context_conflict"
            );
        }
    }
    let base = prepare_validation_history_uses(&original, 0, 30, &|| Ok(())).unwrap();
    let increment = base.reference_visits() - 30;
    let max = ValidationRules::baseline().maximum_visits;
    let exact = prepare_validation_history_uses(&original, 0, max - increment, &|| Ok(())).unwrap();
    assert_eq!(exact.reference_visits(), max);
    assert_eq!(exact.content_hash(), base.content_hash());
    assert_eq!(
        prepare_validation_history_uses(&original, 0, max - increment + 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}
#[test]
fn complete_original_workspace_and_cancellation_are_never_reset_between_sections() {
    let h = empty();
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    assert_eq!(
        prepare_validation_history_uses(&h, maximum - h.retained_bytes(), 30, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let checks = AtomicUsize::new(0);
    prepare_validation_history_uses(&h, 0, 30, &|| {
        checks.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let total = checks.load(Ordering::SeqCst);
    assert!(total > 4);
    for stop in [1, total / 2, total] {
        let visits = AtomicUsize::new(0);
        let err = prepare_validation_history_uses(&h, 0, 30, &|| {
            if visits.fetch_add(1, Ordering::SeqCst) + 1 == stop {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(err.code(), "work_timeout");
    }
}
