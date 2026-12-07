//! Synthetic relation rules; physical request/declaration restoration is exercised in PostgreSQL.
use super::*;
use crate::{
    application::{error::AppError, validation_history_uses::tests::empty},
    domain::{
        comparison_rules::{ComparisonRules, ComparisonThreshold},
        research_request::{ResearchComparison, tests::fixture},
    },
};
use chrono::Duration;
use std::sync::atomic::{AtomicUsize, Ordering};
fn at() -> DateTime<Utc> {
    DateTime::from_timestamp(1000, 0).unwrap()
}
fn parent() -> ValidationHistoryChildren {
    let mut research = fixture().normalized().unwrap();
    research.intent_key = "synthetic-child".into();
    let comparison = ValidationComparisonTemplate {
        intent_key: "synthetic-comparison".into(),
        score_threshold: ComparisonThreshold {
            comparison: ResearchComparison::Ge,
            threshold: "0.5".into(),
        },
        outcome_event: None,
        rules: ComparisonRules::baseline(),
        retry: research.retry.clone(),
    };
    ValidationHistoryChildren {
        version: VERSION,
        protocol_id: Uuid::from_u128(17),
        protocol_hash: "a".repeat(64),
        inventory_hash: "b".repeat(64),
        preparation_hash: "c".repeat(64),
        registered_at: at(),
        declarations: vec![ValidationHistoryChildDeclaration {
            source_index: 0,
            source_index_hash: "d".repeat(64),
            selection: ValidationSourceSelection::RegisteredRun {
                research: Box::new(research),
                research_build_fingerprint: "e".repeat(64),
                comparison: Box::new(comparison),
                comparison_build_fingerprint: "f".repeat(64),
            },
        }],
        reservations: vec![
            ValidationReservedChild {
                source_ordinal: 0,
                kind: RESEARCH.into(),
                intent_key: "synthetic-child".into(),
                build_fingerprint: "e".repeat(64),
                reserved_at: at(),
            },
            ValidationReservedChild {
                source_ordinal: 0,
                kind: COMPARISON.into(),
                intent_key: "synthetic-comparison".into(),
                build_fingerprint: "f".repeat(64),
                reserved_at: at(),
            },
        ],
        content_hash: "a".repeat(64),
        retained: 4096,
        visits: 0,
    }
}
fn parts(p: &ValidationHistoryChildren) -> (&ResearchRunRequest, &ValidationComparisonTemplate) {
    match &p.declarations[0].selection {
        ValidationSourceSelection::RegisteredRun {
            research,
            comparison,
            ..
        } => (research, comparison),
        _ => panic!("synthetic registered declaration"),
    }
}
fn research(p: &ValidationHistoryChildren) -> Actual<'_> {
    Actual {
        id: Uuid::from_u128(21),
        at: at(),
        first: Some(at()),
        build: &p.reservations[0].build_fingerprint,
        research: parts(p).0,
        research_build: &p.reservations[0].build_fingerprint,
        source: &p.declarations[0].source_index_hash,
        comparison: None,
        original_research_id: Uuid::from_u128(21),
    }
}
#[test]
fn matching_all_original_research_fields_and_equal_microseconds_does_not_grant_execution_ownership()
{
    let p = parent();
    let a = research(&p);
    let r = relation(&p, &p.reservations[0], Some(a), Some(a.id), Some(at())).unwrap();
    assert!(r.issues.is_empty());
    assert_eq!(r.job_id, Some(a.id));
    assert_eq!(r.first_result_at, Some(at()));
    assert!(!r.execution_ownership_attested);
    let r = relation(&p, &p.reservations[0], None, None, None).unwrap();
    assert_eq!(
        r.issues,
        vec![
            ValidationHistoryChildIssue::HoldoutNotReserved,
            ValidationHistoryChildIssue::NotRegistered
        ]
    );
    assert_eq!(
        (r.job_id, r.registered_at, r.first_result_at),
        (None, None, None)
    );
}
#[test]
fn same_intent_does_not_hide_full_request_build_source_and_clock_mismatches() {
    let p = parent();
    let original = parts(&p).0;
    let mut altered = original.clone();
    altered.retry.max_attempts += 1;
    let a = Actual {
        build: "wrong",
        source: "wrong",
        research: &altered,
        at: at() - Duration::microseconds(1),
        first: None,
        ..research(&p)
    };
    let r = relation(&p, &p.reservations[0], Some(a), None, Some(at())).unwrap();
    assert_eq!(
        r.issues,
        vec![
            ValidationHistoryChildIssue::BuildMismatch,
            ValidationHistoryChildIssue::RequestMismatch,
            ValidationHistoryChildIssue::SourceMismatch,
            ValidationHistoryChildIssue::BeforeChildReservation,
            ValidationHistoryChildIssue::BeforeHoldoutReservation,
            ValidationHistoryChildIssue::FirstResultUnavailable
        ]
    );
    assert!(!r.execution_ownership_attested);
    let mut moved = original.clone();
    moved.partitions.test.start += Duration::days(1);
    let r = relation(
        &p,
        &p.reservations[0],
        Some(Actual {
            research: &moved,
            ..research(&p)
        }),
        None,
        Some(at()),
    )
    .unwrap();
    assert_eq!(r.issues, vec![ValidationHistoryChildIssue::RequestMismatch]);
}
fn comparison(p: &ValidationHistoryChildren) -> ComparisonRequest {
    let template = parts(p).1;
    // Only used by the relation classifier; physical original context checks are not simulated.
    let original = crate::application::research_queries::ResearchReadContext {
        job_id: Uuid::from_u128(21),
        read_as_of: at(),
        registered_at: at(),
        build_fingerprint: "e".repeat(64),
        business_hash: "a".repeat(64),
        preparation_hash: "b".repeat(64),
        source_index_hash: "d".repeat(64),
        rule_version: "synthetic".into(),
        rule_hash: "a".repeat(64),
        target_hash: "c".repeat(64),
        partitions_hash: "d".repeat(64),
        through_batches: 1,
        result_hash: Some("f".repeat(64)),
        view_hash: "a".repeat(64),
    };
    ComparisonRequest {
        intent_key: template.intent_key.clone(),
        original,
        score_threshold: template.score_threshold.clone(),
        outcome_event: template.outcome_event.clone(),
        rules: template.rules.clone(),
        retry: template.retry.clone(),
    }
}
#[test]
fn comparison_checks_every_template_field_and_actual_original_research_relationship() {
    let p = parent();
    let c = comparison(&p);
    let template = parts(&p).1;
    assert!(compare_template(&c, template));
    let a = Actual {
        build: &p.reservations[1].build_fingerprint,
        comparison: Some(&c),
        id: Uuid::from_u128(22),
        ..research(&p)
    };
    assert!(
        relation(
            &p,
            &p.reservations[1],
            Some(a),
            Some(Uuid::from_u128(21)),
            Some(at())
        )
        .unwrap()
        .issues
        .is_empty()
    );
    for fault in 0..5 {
        let mut c = c.clone();
        match fault {
            0 => c.intent_key.push('x'),
            1 => c.score_threshold.threshold = "0.5000000000000000000000000001".into(),
            2 => c.outcome_event = Some(c.score_threshold.clone()),
            3 => c.retry.max_attempts += 1,
            _ => c.rules.version.push('x'),
        };
        assert!(!compare_template(&c, template), "field {fault}");
    }
    for fault in 0..3 {
        let mut other = parts(&p).0.clone();
        other.retry.max_attempts += 1;
        let mut a = a;
        let mut expected = Some(Uuid::from_u128(21));
        match fault {
            0 => a.research = &other,
            1 => a.research_build = "wrong",
            _ => expected = Some(Uuid::from_u128(99)),
        };
        assert_eq!(
            relation(&p, &p.reservations[1], Some(a), expected, Some(at()))
                .unwrap()
                .issues,
            vec![ValidationHistoryChildIssue::OriginalResearchMismatch]
        );
    }
}
#[test]
fn first_publication_absence_and_impossible_order_remain_distinct() {
    let p = parent();
    let a = research(&p);
    assert_eq!(
        relation(
            &p,
            &p.reservations[0],
            Some(Actual { first: None, ..a }),
            None,
            Some(at())
        )
        .unwrap()
        .issues,
        vec![ValidationHistoryChildIssue::FirstResultUnavailable]
    );
    assert_eq!(
        relation(
            &p,
            &p.reservations[0],
            Some(Actual {
                first: Some(at() - Duration::microseconds(1)),
                ..a
            }),
            None,
            Some(at())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
    let r = relation(
        &p,
        &p.reservations[0],
        Some(Actual {
            at: at() + Duration::microseconds(1),
            first: Some(at() + Duration::microseconds(1)),
            ..a
        }),
        None,
        Some(at()),
    )
    .unwrap();
    assert!(r.issues.is_empty());
    assert!(!r.execution_ownership_attested);
}
#[test]
fn invalid_original_child_coordinates_and_reservation_body_are_rejected() {
    for fault in 0..5 {
        let mut p = parent();
        let child = &mut p.reservations[0];
        match fault {
            0 => child.source_ordinal = 1,
            1 => child.kind = "invented".into(),
            2 => child.intent_key.push('x'),
            3 => child.build_fingerprint = "wrong".into(),
            _ => child.reserved_at -= Duration::microseconds(1),
        };
        assert_eq!(
            relation(&p, &p.reservations[0], None, None, None)
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}
#[test]
fn empty_actual_history_and_current_missing_children_keep_full_declarations_and_shared_limits() {
    let original = empty();
    let mut p = parent();
    p.protocol_hash = original.research().protocol_hash.clone();
    p.inventory_hash = original.research().inventory_hash.clone();
    let before = serde_json::to_value(&p).unwrap();
    let prefix = original.reference_visits();
    let out =
        prepare_validation_history_child_relations(&original, Some(&p), 0, prefix, &|| Ok(()))
            .unwrap();
    assert_eq!(out.relations.len(), 2);
    assert!(out.relations.iter().all(|r| {
        r.issues
            .contains(&ValidationHistoryChildIssue::NotRegistered)
    }));
    assert!(std::ptr::eq(out.declarations[0], &p));
    assert_eq!(serde_json::to_value(&p).unwrap(), before);
    let max = ValidationRules::baseline();
    let delta = out.reference_visits() - prefix;
    let exact = prepare_validation_history_child_relations(
        &original,
        Some(&p),
        0,
        max.maximum_visits - delta,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_value(&out).unwrap(),
        serde_json::to_value(&exact).unwrap()
    );
    assert_eq!(
        prepare_validation_history_child_relations(
            &original,
            Some(&p),
            0,
            max.maximum_visits - delta + 1,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        prepare_validation_history_child_relations(
            &original,
            Some(&p),
            max.maximum_frozen_bytes - original.retained_bytes(),
            prefix,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        prepare_validation_history_child_relations(&original, Some(&p), 0, prefix - 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let calls = AtomicUsize::new(0);
    assert_eq!(
        prepare_validation_history_child_relations(&original, Some(&p), 0, prefix, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == 2 {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    let none =
        prepare_validation_history_child_relations(&original, None, 0, prefix, &|| Ok(())).unwrap();
    assert!(none.relations.is_empty() && none.declarations.is_empty());
    assert_eq!(none.source_bytes_used(), original.source_bytes_used());
}
#[test]
fn current_parent_cannot_replace_the_snapshot_protocol_scope_or_clock() {
    let original = empty();
    for fault in 0..4 {
        let mut p = parent();
        p.protocol_hash = original.research().protocol_hash.clone();
        p.inventory_hash = original.research().inventory_hash.clone();
        match fault {
            0 => p.protocol_id = Uuid::from_u128(99),
            1 => p.protocol_hash = "wrong".into(),
            2 => p.inventory_hash = "wrong".into(),
            _ => p.registered_at += Duration::microseconds(1),
        };
        assert_eq!(
            prepare_validation_history_child_relations(
                &original,
                Some(&p),
                0,
                original.reference_visits(),
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "context_conflict"
        );
    }
}

// Shared pure original declaration for scan-document tests. Existing fixtures stay intact.
pub(crate) fn scan_parent() -> ValidationHistoryChildren {
    let mut value = parent();
    value
        .reservations
        .sort_by(|a, b| (a.source_ordinal(), a.kind()).cmp(&(b.source_ordinal(), b.kind())));
    value.content_hash = "0".repeat(64);
    value.content_hash = content_hash(&value).unwrap();
    value
}

pub(crate) fn scan_review_parent(registered_at: DateTime<Utc>) -> ValidationHistoryChildren {
    use crate::application::comparison_queries::ComparisonReadContext;
    let mut value = scan_parent();
    value.reservations.clear();
    value.registered_at = registered_at;
    let comparison = ComparisonReadContext {
        job_id: Uuid::from_u128(22),
        read_as_of: DateTime::from_timestamp(1004, 0).unwrap(),
        registered_at: DateTime::from_timestamp(1001, 0).unwrap(),
        build_fingerprint: "e".repeat(64),
        business_hash: "a".repeat(64),
        header_hash: "b".repeat(64),
        rule_hash: "c".repeat(64),
        through_units: 1,
        view_hash: "d".repeat(64),
    };
    comparison.validate().unwrap();
    value.declarations[0].selection = ValidationSourceSelection::RetrospectiveReview { comparison };
    value.content_hash = "0".repeat(64);
    value.content_hash = content_hash(&value).unwrap();
    value
}
