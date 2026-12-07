//! Final mapping checks on existing real PostgreSQL chains, without creating another fixture.
use dx::{
    application::{
        error::AppError,
        validation_comparison_uses::ValidationComparisonUseScope,
        validation_history_children::{
            prepare_validation_history_child_relations, prepare_validation_history_children,
        },
        validation_history_complete::{
            ValidationHistory, ValidationHistoryQuery, ValidationHistoryRepository,
            ValidationHistoryUseCertainty as C, ValidationHistoryUseOrigin as O,
            prepare_validation_history,
        },
        validation_history_gaps::prepare_validation_history_gaps,
        validation_history_uses::prepare_validation_history_uses,
        validation_registration::{
            ValidationRegistration, ValidationRegistrationQuery, ValidationRegistrationRepository,
        },
        validation_registration_scope::ValidationRegistrationScopes,
        validation_source_history::ValidationSourceHistoryQuery,
    },
    domain::{
        validation_holdout::ValidationHoldoutUseKind as K, validation_rules::ValidationRules,
    },
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;

pub(crate) fn assert_result(result: &ValidationHistory, scopes: &ValidationRegistrationScopes) {
    super::validation_holdout_encoding::assert_encoding(result, scopes);
    let original = result.original();
    assert_eq!(result.inventory_hash(), scopes.content_hash());
    assert_eq!(
        result.scope_hash(),
        scopes.all_test().observation_scope_hash()
    );
    assert_eq!(
        result.protected_observations(),
        scopes.all_test().observations().len()
    );
    assert!(result.internal_scan_complete());
    assert!(!result.external_access_attested());
    assert_eq!(
        result.snapshot_revision(),
        original.research().snapshot_revision()
    );
    assert_eq!(
        result.snapshot_read_at(),
        original.research().snapshot_read_at()
    );
    assert_eq!(result.source_bytes_used(), original.source_bytes_used());
    assert!(result.reference_visits() > original.reference_visits());
    let uses = prepare_validation_history_uses(
        original,
        0,
        original
            .reference_visits()
            .max(result.children().reference_visits()),
        &|| Ok(()),
    )
    .unwrap();
    let gaps =
        prepare_validation_history_gaps(&uses, 0, uses.reference_visits(), &|| Ok(())).unwrap();
    let relations = prepare_validation_history_child_relations(
        original,
        Some(result.children()),
        0,
        gaps.reference_visits(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(result.source_counts(), uses.source_counts());
    assert_eq!(
        result.use_counts(),
        &[
            uses.use_counts()[0],
            uses.use_counts()[1],
            uses.use_counts()[2],
            gaps.gaps().len()
        ]
    );
    assert_eq!(
        result.uses().len(),
        result.use_counts().iter().sum::<usize>()
    );
    assert_eq!(
        serde_json::to_value(result.child_relations()).unwrap(),
        serde_json::to_value(relations.relations()).unwrap()
    );
    let mut seen = [0usize; 4];
    for record in result.uses() {
        let facts = record.facts();
        assert_eq!(facts.shared_observations, record.observations().len());
        match record.origin() {
            O::Research {
                source_index,
                use_index,
            } => {
                assert_eq!(use_index, seen[0]);
                seen[0] += 1;
                let old = &uses.research().uses()[use_index];
                assert_eq!(source_index, old.source_index());
                assert_eq!(record.job_id(), old.job_id());
                assert_eq!(record.evidence_unit(), old.evidence_unit());
                assert_eq!(record.certainty(), C::Confirmed);
                assert_eq!(facts.evidence_hash, old.evidence_hash());
                assert_eq!(facts.original_stage, old.original_stage());
                assert_eq!(facts.kind, old.kind());
                assert_eq!(facts.used_at, Some(old.used_at()));
                assert!(facts.owner.is_none());
                assert_eq!(record.physical_rows(), Some(old.original_rows()));
                assert_eq!(record.label_counts(), Some(old.label_counts()));
                assert_eq!(record.used_rows(), Some(old.selected_rows()));
                assert_eq!(
                    record.overlap_physical_rows(),
                    Some(old.overlap_physical_rows())
                );
                assert!(
                    record
                        .observations()
                        .iter()
                        .eq(old.observations().iter().map(|o| o.key()))
                );
            }
            O::Comparison {
                source_index,
                use_index,
            } => {
                assert_eq!(use_index, seen[1]);
                seen[1] += 1;
                let old = &uses.comparisons().uses()[use_index];
                assert_eq!(source_index, old.source_index());
                assert_eq!(record.job_id(), old.job_id());
                assert_eq!(facts.evidence_hash, old.evidence_hash());
                assert_eq!(facts.original_stage, old.original_stage());
                assert!(facts.owner.is_none());
                assert_eq!(record.physical_rows(), Some(old.original_rows()));
                assert_eq!(record.label_counts(), Some(old.label_counts()));
                assert_eq!(record.eligible_rows(), Some(old.eligible_rows()));
                assert_eq!(record.scope_rows(), Some(old.scope_rows()));
                assert_eq!(record.used_rows(), old.used_rows());
                assert_eq!(
                    record.overlap_physical_rows(),
                    Some(old.overlap_physical_rows())
                );
                match old.scope() {
                    ValidationComparisonUseScope::Possible => {
                        assert_eq!(record.certainty(), C::Possible);
                        assert_eq!(facts.kind, K::UnknownUse);
                        assert_eq!(facts.used_at, None);
                        assert!(record.unknown_reason().is_some());
                    }
                    ValidationComparisonUseScope::NotExecuted => {
                        assert_eq!(record.certainty(), C::NotExecuted);
                        assert_eq!(record.used_rows(), Some(0));
                        assert!(record.observations().is_empty());
                        assert_eq!(facts.used_at, Some(old.used_at()));
                    }
                    ValidationComparisonUseScope::Confirmed => {
                        assert_eq!(record.certainty(), C::Confirmed);
                        assert_eq!(facts.kind, old.kind());
                        assert_eq!(facts.used_at, Some(old.used_at()));
                    }
                }
                assert!(
                    record
                        .observations()
                        .iter()
                        .eq(old.observations().iter().map(|o| o.key()))
                );
            }
            O::Reservation { source_index } => {
                assert_eq!(source_index, seen[2]);
                seen[2] += 1;
                let old = &uses.reservations()[source_index];
                assert_eq!(record.job_id(), old.job_id());
                assert_eq!(record.certainty(), C::Confirmed);
                assert_eq!(
                    serde_json::to_value(facts).unwrap(),
                    serde_json::to_value(old.facts()).unwrap()
                );
                assert_eq!(record.observations(), old.overlap().shared);
            }
            O::Gap { origin } => {
                let old = &gaps.gaps()[seen[3]];
                seen[3] += 1;
                assert_eq!(origin, old.origin());
                assert_eq!(record.job_id(), old.job_id());
                assert_eq!(record.certainty(), C::Unknown);
                assert_eq!(
                    serde_json::to_value(facts).unwrap(),
                    serde_json::to_value(old.facts()).unwrap()
                );
                assert_eq!(record.observations(), old.observations());
                assert_eq!(record.unknown_reason(), Some(old.reason()));
                assert_eq!(record.physical_rows(), old.possible_rows());
                assert_eq!(record.label_counts(), old.label_counts());
                assert_eq!(record.used_rows(), None);
            }
        }
    }
    assert_eq!(&seen, result.use_counts());
    assert!(
        result
            .child_relations()
            .iter()
            .all(|r| !r.execution_ownership_attested())
    );
    println!(
        "complete physical history: {:?} sources / {:?} actual uses and gap records, full child declarations/relations, original clocks and scope preserved; no execution owner inferred",
        result.source_counts(),
        result.use_counts()
    );
}

pub(crate) async fn read(
    reader: &PgStore,
    scopes: &ValidationRegistrationScopes,
) -> ValidationHistory {
    let registration = reader
        .validation_registration(
            ValidationRegistrationQuery {
                job_id: scopes.protocol_id(),
                reserved_bytes: 0,
                previous_source_bytes: scopes.source_bytes_used(),
                previous_visits: scopes.reference_visits(),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let children = prepare_validation_history_children(
        &registration,
        scopes,
        0,
        registration
            .reference_visits()
            .max(scopes.reference_visits()),
        &|| Ok(()),
    )
    .unwrap();
    let previous_visits = children.reference_visits();
    reader
        .validation_history(
            ValidationHistoryQuery {
                sources: ValidationSourceHistoryQuery {
                    scopes,
                    reserved_bytes: 0,
                    previous_source_bytes: registration.source_bytes_used(),
                    previous_visits,
                    timeout_seconds: 300,
                },
                children,
            },
            &|| Ok(()),
        )
        .await
        .unwrap()
}
pub(crate) async fn exercise(
    pool: &PgPool,
    reader: &PgStore,
    scopes: &ValidationRegistrationScopes,
) {
    let result = read(reader, scopes).await;
    assert_result(&result, scopes);
    let expected: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM m1_job WHERE kind IN ('research_experiment','research_comparison')",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(
        result.source_counts()[0] + result.source_counts()[1],
        expected as usize
    );
    let expected: i64 = sqlx::query_scalar("SELECT count(*) FROM validation_holdout_start")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(result.source_counts()[2], expected as usize);
    let registration = reader
        .validation_registration(
            ValidationRegistrationQuery {
                job_id: scopes.protocol_id(),
                reserved_bytes: 0,
                previous_source_bytes: scopes.source_bytes_used(),
                previous_visits: scopes.reference_visits(),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    for capacity in [false, true] {
        let children = prepare_validation_history_children(
            &registration,
            scopes,
            0,
            registration
                .reference_visits()
                .max(scopes.reference_visits()),
            &|| Ok(()),
        )
        .unwrap();
        let visits = children.reference_visits();
        let error = reader
            .validation_history(
                ValidationHistoryQuery {
                    sources: ValidationSourceHistoryQuery {
                        scopes,
                        reserved_bytes: if capacity {
                            ValidationRules::baseline().maximum_frozen_bytes
                        } else {
                            0
                        },
                        previous_source_bytes: registration.source_bytes_used(),
                        previous_visits: visits,
                        timeout_seconds: 300,
                    },
                    children,
                },
                &|| {
                    if capacity {
                        Ok(())
                    } else {
                        Err(AppError::WorkTimeout)
                    }
                },
            )
            .await
            .unwrap_err();
        assert_eq!(
            error.code(),
            if capacity {
                "capacity_exceeded"
            } else {
                "work_timeout"
            }
        );
    }
}

pub(crate) fn finish(
    original: dx::application::validation_source_history::ValidationSourceHistory,
    registration: &ValidationRegistration,
    scopes: &ValidationRegistrationScopes,
) {
    let children = prepare_validation_history_children(
        registration,
        scopes,
        0,
        original
            .reference_visits()
            .max(registration.reference_visits())
            .max(scopes.reference_visits()),
        &|| Ok(()),
    )
    .unwrap();
    let visits = children.reference_visits();
    let result =
        prepare_validation_history(original, children, scopes, 0, visits, &|| Ok(())).unwrap();
    assert_result(&result, scopes);
}

// Keep the real nonempty M3 scope but omit exactly one already-spent child declaration visit.
pub(crate) async fn reject_missing_prefix(
    reader: &PgStore,
    registration: &ValidationRegistration,
    scopes: &ValidationRegistrationScopes,
) {
    use dx::application::validation_source_history::ValidationSourceHistoryRepository;
    use std::sync::atomic::{AtomicUsize, Ordering};
    let original = reader
        .validation_source_history(
            ValidationSourceHistoryQuery {
                scopes,
                reserved_bytes: 0,
                previous_source_bytes: scopes.source_bytes_used(),
                previous_visits: scopes.reference_visits(),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let children = prepare_validation_history_children(
        registration,
        scopes,
        0,
        original.reference_visits(),
        &|| Ok(()),
    )
    .unwrap();
    let prefix = children.reference_visits() - 1;
    assert!(prefix >= original.reference_visits());
    let calls = AtomicUsize::new(0);
    let error = prepare_validation_history(original, children, scopes, 0, prefix, &|| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok(())
    })
    .unwrap_err();
    assert_eq!(error.code(), "context_conflict");
    assert_eq!(
        calls.load(Ordering::Relaxed),
        1,
        "reject before subsequent projection visits can hide the missing prefix"
    );
    println!(
        "complete history rejects a one-visit short original child prefix before projection begins"
    );
}
