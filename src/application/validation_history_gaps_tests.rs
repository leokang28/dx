use super::*;
use crate::application::{
    error::AppError,
    validation_history_uses::{prepare_validation_history_uses, tests::empty},
};
use std::sync::atomic::{AtomicUsize, Ordering};
fn key(n: usize) -> ValidationObservationKey {
    ValidationObservationKey {
        session_date: "2024-01-01".parse().unwrap(),
        observation_id: format!("{n:064x}"),
    }
}
fn rows(keys: &[ValidationObservationKey]) -> impl Iterator<Item = scope::Row<'_>> {
    keys.iter().enumerate().map(|(ordinal, key)| scope::Row {
        ordinal,
        stage: Some(ResearchStage::Test),
        label: ordinal % 3,
        key,
        overlaps: true,
    })
}
#[test]
fn every_original_purpose_keeps_physical_and_label_denominators_while_aliases_deduplicate() {
    let keys = [key(1), key(1), key(2)];
    let input = PURPOSES
        .into_iter()
        .flat_map(|stage| keys.iter().enumerate().map(move |(i, key)| (stage, i, key)))
        .enumerate()
        .map(|(ordinal, (stage, label, key))| scope::Row {
            ordinal,
            stage,
            label,
            key,
            overlaps: label < 2,
        });
    let mut visits = 17;
    let groups = scope::collect(input, 0, &mut visits, &|| Ok(())).unwrap();
    assert_eq!(visits, 37);
    for group in groups {
        assert_eq!(group.rows, 3);
        assert_eq!(group.labels, [1, 1, 1]);
        assert_eq!(group.overlap_rows, 2);
        assert_eq!(group.observations, vec![key(1)]);
    }
}
#[test]
fn no_matching_target_or_empty_original_never_creates_a_shared_observation() {
    let keys = [key(1), key(2)];
    let groups = scope::collect(
        rows(&keys).map(|mut r| {
            r.overlaps = false;
            r
        }),
        0,
        &mut 0,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(groups[3].rows, 2);
    assert_eq!(groups[3].labels, [1, 1, 0]);
    assert_eq!(groups[3].overlap_rows, 0);
    assert!(groups.iter().all(|g| g.observations.is_empty()));
    let empty = scope::collect(std::iter::empty(), 0, &mut 0, &|| Ok(())).unwrap();
    assert!(
        empty
            .iter()
            .all(|g| g.rows == 0 && g.observations.is_empty())
    );
    let use_ = unknown("a".repeat(64), Some(ResearchStage::Test), 2);
    assert_eq!(use_.kind, ValidationHoldoutUseKind::UnknownUse);
    assert_eq!(use_.used_at, None);
    assert!(use_.owner.is_none());
}
#[test]
fn original_row_order_complete_labels_cancellation_and_joint_limits_are_enforced() {
    let keys: Vec<_> = (0..4096).map(key).collect();
    let rules = ValidationRules::baseline();
    let mut exact = rules.maximum_visits - 2 * keys.len();
    let full = scope::collect(rows(&keys), 0, &mut exact, &|| Ok(())).unwrap();
    assert_eq!(exact, rules.maximum_visits);
    assert_eq!(full[3].observations, keys);
    assert_eq!(
        scope::collect(
            rows(&keys),
            0,
            &mut (rules.maximum_visits - 2 * keys.len() + 1),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        scope::collect(
            rows(&keys),
            rules.maximum_frozen_bytes - 4096 - 512,
            &mut 0,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    for bad_label in [false, true] {
        let input = rows(&keys[..2]).map(|mut r| {
            if r.ordinal == 1 {
                if bad_label {
                    r.label = 3;
                } else {
                    r.ordinal = 2;
                }
            }
            r
        });
        assert_eq!(
            scope::collect(input, 0, &mut 0, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    let calls = AtomicUsize::new(0);
    assert_eq!(
        scope::collect(rows(&keys), 0, &mut 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == 32 {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .code(),
        "work_timeout"
    );
}
#[test]
fn old_claims_intersect_the_complete_current_overlap_and_keep_unknown_separate_from_zero() {
    let claim = serde_json::json!({"observations":[key(1),key(3),key(4)]});
    let shared = [key(2), key(3)];
    let mut visits = 9;
    assert_eq!(
        scope::intersection(&claim, &shared, 0, &mut visits, &|| Ok(())).unwrap(),
        vec![key(3)]
    );
    assert!(visits > 9);
    assert!(
        scope::intersection(&claim, &[], 0, &mut 0, &|| Ok(()))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        scope::intersection(&serde_json::json!({}), &shared, 0, &mut 0, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(scope::stage(&Value::Null).unwrap(), None);
    for (name, stage) in ["train", "tune", "calibration", "test"]
        .into_iter()
        .zip(PURPOSES)
    {
        assert_eq!(scope::stage(&Value::String(name.into())).unwrap(), stage);
    }
    assert!(scope::stage(&Value::String("invented".into())).is_err());
}
#[test]
fn empty_internal_sources_keep_external_scope_limit_without_fabricating_an_internal_use() {
    let sources = empty();
    let uses = prepare_validation_history_uses(&sources, 0, sources.reference_visits(), &|| Ok(()))
        .unwrap();
    let gaps =
        prepare_validation_history_gaps(&uses, 0, uses.reference_visits(), &|| Ok(())).unwrap();
    assert!(gaps.gaps().is_empty());
    assert!(!gaps.external_access_attested());
    assert!(std::ptr::eq(gaps.original(), &uses));
    assert_eq!(gaps.source_bytes_used(), sources.source_bytes_used());
    let body = serde_json::to_value(&gaps).unwrap();
    assert_eq!(body["source_uses_hash"], uses.content_hash());
    let increment = gaps.reference_visits() - uses.reference_visits();
    let max = ValidationRules::baseline().maximum_visits;
    assert_eq!(
        prepare_validation_history_gaps(&uses, 0, max - increment, &|| Ok(()))
            .unwrap()
            .reference_visits(),
        max
    );
    assert_eq!(
        prepare_validation_history_gaps(&uses, 0, max - increment + 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        prepare_validation_history_gaps(&uses, 0, uses.reference_visits() - 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    assert_eq!(
        prepare_validation_history_gaps(
            &uses,
            ValidationRules::baseline().maximum_frozen_bytes - uses.retained_bytes(),
            uses.reference_visits(),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        prepare_validation_history_gaps(&uses, 0, uses.reference_visits(), &|| Err(
            AppError::WorkTimeout
        ))
        .unwrap_err()
        .code(),
        "work_timeout"
    );
}
#[test]
fn unknown_records_share_the_original_use_count_limit_instead_of_starting_a_new_budget() {
    let sources = empty();
    let uses = prepare_validation_history_uses(&sources, 0, sources.reference_visits(), &|| Ok(()))
        .unwrap();
    let output =
        prepare_validation_history_gaps(&uses, 0, uses.reference_visits(), &|| Ok(())).unwrap();
    let mut b = Builder {
        output,
        held: uses.retained_bytes(),
        encoded: 0,
        prior_use_count: ValidationRules::baseline().maximum_total_samples - 1,
    };
    let gap = || ValidationHistoryGap {
        origin: ValidationHistoryGapOrigin::ResearchExecutionOrRead { source_index: 0 },
        job_id: Uuid::from_u128(1),
        facts: unknown("b".repeat(64), None, 0),
        reason: "unrecorded",
        possible_rows: Some(0),
        label_counts: Some([0; 3]),
        overlap_physical_rows: Some(0),
        observations: vec![],
        original_claim: None,
    };
    b.add(gap(), 0, &|| Ok(())).unwrap();
    assert_eq!(b.output.gaps.len(), 1);
    assert_eq!(
        b.add(gap(), 0, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(b.output.gaps.len(), 1);
}
