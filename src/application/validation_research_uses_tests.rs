use super::*;
use crate::{
    application::error::AppError,
    domain::{comparison_cohorts::tests::case, research_labels::ResearchLabelValue},
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn key(n: usize) -> ValidationObservationKey {
    ValidationObservationKey {
        session_date: chrono::NaiveDate::from_ymd_opt(2026, 11, 1).unwrap(),
        observation_id: format!("{n:064x}"),
    }
}
fn evidence(phase: ValidationResearchUsePhase, range: Range<usize>) -> Evidence<'static> {
    Evidence {
        source_index: 2,
        job_id: Uuid::from_u128(17),
        phase,
        unit: Some(1),
        generation: Some(3),
        at: DateTime::from_timestamp(1000, 0).unwrap(),
        sealed_at: None,
        body_hash: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        range,
    }
}
fn rows<'a>(keys: &'a [ValidationObservationKey], start: usize) -> Vec<UseRow<'a>> {
    keys.iter()
        .enumerate()
        .map(|(i, k)| UseRow {
            ordinal: start + i,
            stage: Some(ResearchStage::Train),
            label: LabelVisibility::Known,
            key: k,
            scope_source: Some(2),
        })
        .collect()
}

#[test]
fn zero_and_false_are_visible_but_unknown_and_absent_do_not_become_known() {
    let mut label = case(&[]).label.unwrap();
    for value in [
        ResearchLabelValue::Continuous { value: "0".into() },
        ResearchLabelValue::Binary {
            measurement: "0".into(),
            positive: false,
        },
    ] {
        label.value = Some(value);
        assert_eq!(visibility(Some(&label)), LabelVisibility::Known);
    }
    label.value = None;
    label.reasons = vec!["original unknown".into()];
    assert_eq!(visibility(Some(&label)), LabelVisibility::Unknown);
    assert_eq!(visibility(None), LabelVisibility::Absent);
}

#[test]
fn all_five_original_purposes_keep_full_denominators_and_only_actual_visible_labels() {
    let keys = [key(1), key(2), key(1)];
    let input: Vec<_> = PURPOSES
        .into_iter()
        .flat_map(|stage| {
            keys.iter()
                .zip([
                    LabelVisibility::Known,
                    LabelVisibility::Unknown,
                    LabelVisibility::Absent,
                ])
                .map(move |(key, label)| (stage, key, label))
        })
        .enumerate()
        .map(|(ordinal, (stage, key, label))| UseRow {
            ordinal,
            stage,
            key,
            label,
            scope_source: Some(2),
        })
        .collect();
    for stage in PURPOSES {
        let visible = collect(
            &evidence(ValidationResearchUsePhase::FrozenLabels, 0..15),
            stage,
            input.iter().copied(),
            0,
            &mut 0,
            &|| Ok(()),
        )
        .unwrap();
        assert_eq!(
            (
                visible.original_rows(),
                visible.selected_rows(),
                visible.overlap_physical_rows()
            ),
            (3, 1, 1)
        );
        assert_eq!(*visible.label_counts(), [1, 1, 1]);
        assert_eq!(
            visible
                .observations()
                .iter()
                .map(|o| o.key())
                .collect::<Vec<_>>(),
            [&keys[0]]
        );
        for phase in [
            ValidationResearchUsePhase::SampleBatch,
            ValidationResearchUsePhase::Summary,
        ] {
            let published = collect(
                &evidence(phase, 0..15),
                stage,
                input.iter().copied(),
                0,
                &mut 0,
                &|| Ok(()),
            )
            .unwrap();
            assert_eq!(
                (
                    published.original_rows(),
                    published.selected_rows(),
                    published.overlap_physical_rows()
                ),
                (3, 3, 3)
            );
            assert_eq!(*published.label_counts(), [1, 1, 1]);
            assert_eq!(
                published
                    .observations()
                    .iter()
                    .map(|o| o.key())
                    .collect::<Vec<_>>(),
                [&keys[0], &keys[1]]
            );
            assert!(matches!(
                published.kind(),
                ValidationHoldoutUseKind::PublishedResult
            ));
            assert_eq!(published.original_stage(), stage);
        }
    }
}

#[test]
fn exact_original_batch_range_cannot_include_unpublished_rows_or_reorder_physical_rows() {
    let keys = [key(4), key(2), key(8)];
    let input = rows(&keys, 128);
    let ev = evidence(ValidationResearchUsePhase::SampleBatch, 128..131);
    let value = collect(
        &ev,
        Some(ResearchStage::Train),
        input.iter().copied(),
        0,
        &mut 0,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        (
            value.first_sample,
            value.scope_samples,
            value.selected_rows()
        ),
        (128, 3, 3)
    );
    for fault in 0..4 {
        let mut invalid = input.clone();
        match fault {
            0 => {
                invalid.pop();
            }
            1 => invalid.swap(0, 1),
            2 => invalid[2].ordinal += 1,
            _ => invalid.push(input[2]),
        }
        assert_eq!(
            collect(&ev, Some(ResearchStage::Train), invalid, 0, &mut 0, &|| Ok(
                ()
            ))
            .unwrap_err()
            .code(),
            "context_conflict"
        );
    }
}

#[test]
fn physical_aliases_are_deduplicated_in_full_order_and_missing_overlap_keeps_original_use() {
    let keys = [key(8), key(2), key(8), key(4)];
    let mut input = rows(&keys, 0);
    input[3].scope_source = None;
    let ev = evidence(ValidationResearchUsePhase::Summary, 0..4);
    let result = collect(
        &ev,
        Some(ResearchStage::Train),
        input.iter().copied(),
        0,
        &mut 0,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        (
            result.selected_rows(),
            result.overlap_physical_rows(),
            result.observations().len()
        ),
        (4, 3, 2)
    );
    assert_eq!(
        result
            .observations()
            .iter()
            .map(|v| v.key())
            .collect::<Vec<_>>(),
        [&keys[1], &keys[0]]
    );
    input[2].scope_source = Some(7);
    assert_eq!(
        collect(
            &ev,
            Some(ResearchStage::Train),
            input.iter().copied(),
            0,
            &mut 0,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
    for row in &mut input {
        row.scope_source = None;
    }
    let no_overlap = collect(
        &ev,
        Some(ResearchStage::Train),
        input,
        0,
        &mut 0,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        (no_overlap.original_rows(), no_overlap.selected_rows()),
        (4, 4)
    );
    assert!(no_overlap.observations().is_empty());
}

#[test]
fn original_use_identity_keeps_receipt_clock_generation_purpose_and_full_range() {
    let keys = [key(1), key(2)];
    let mut input = rows(&keys, 0);
    let ev = evidence(ValidationResearchUsePhase::Summary, 0..2);
    let first = collect(
        &ev,
        Some(ResearchStage::Train),
        input.iter().copied(),
        0,
        &mut 0,
        &|| Ok(()),
    )
    .unwrap();
    input[0].scope_source = None;
    let subset = collect(
        &ev,
        Some(ResearchStage::Train),
        input.iter().copied(),
        4096,
        &mut 7,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(first.evidence_hash(), subset.evidence_hash());
    assert_ne!(first.observations().len(), subset.observations().len());
    for fault in 0..6 {
        let mut changed = evidence(ValidationResearchUsePhase::Summary, 0..2);
        match fault {
            0 => changed.job_id = Uuid::from_u128(18),
            1 => changed.unit = Some(2),
            2 => changed.generation = Some(4),
            3 => changed.at += chrono::Duration::microseconds(1),
            4 => changed.sealed_at = Some(changed.at),
            _ => changed.phase = ValidationResearchUsePhase::SampleBatch,
        }
        let other = collect(
            &changed,
            Some(ResearchStage::Train),
            input.iter().copied(),
            0,
            &mut 0,
            &|| Ok(()),
        )
        .unwrap();
        assert_ne!(first.evidence_hash(), other.evidence_hash());
    }
    let other = collect(&ev, Some(ResearchStage::Test), input, 0, &mut 0, &|| Ok(())).unwrap();
    assert_ne!(first.evidence_hash(), other.evidence_hash());
}

#[test]
fn original_visits_and_cancellation_are_shared_and_do_not_return_a_partial_intersection() {
    let keys = [key(1), key(2), key(3)];
    let input = rows(&keys, 0);
    let ev = evidence(ValidationResearchUsePhase::SampleBatch, 0..3);
    let maximum = ValidationRules::baseline().maximum_visits;
    let mut exact = maximum - 4;
    collect(
        &ev,
        Some(ResearchStage::Train),
        input.iter().copied(),
        0,
        &mut exact,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(exact, maximum);
    for mut short in [maximum - 3, usize::MAX] {
        assert_eq!(
            collect(
                &ev,
                Some(ResearchStage::Train),
                input.iter().copied(),
                0,
                &mut short,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "capacity_exceeded"
        );
    }
    for stop in 0..5 {
        let calls = AtomicUsize::new(0);
        let check = || {
            if calls.fetch_add(1, Ordering::SeqCst) == stop {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        };
        assert_eq!(
            collect(
                &ev,
                Some(ResearchStage::Train),
                input.iter().copied(),
                0,
                &mut 0,
                &check
            )
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
}

#[test]
fn growing_observation_workspace_keeps_all_keys_and_rejects_before_overallocation() {
    let keys: Vec<_> = (0..2048).map(key).collect();
    let input = rows(&keys, 0);
    let ev = evidence(ValidationResearchUsePhase::Summary, 0..keys.len());
    let full = collect(
        &ev,
        Some(ResearchStage::Train),
        input.iter().copied(),
        0,
        &mut 0,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(full.observations().len(), 2048);
    let held = ValidationRules::baseline().maximum_frozen_bytes - 65536 - 512 * (keys.len() - 1);
    assert_eq!(
        collect(
            &ev,
            Some(ResearchStage::Train),
            input,
            held,
            &mut 0,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
}

#[test]
fn empty_actual_history_has_no_fabricated_uses_and_still_checks_cumulative_prefix() {
    let history = ValidationResearchInputHistory {
        version: "m4-validation-research-input-history-v3",
        protocol_id: Uuid::from_u128(1),
        protocol_hash: "a".repeat(64),
        inventory_hash: "b".repeat(64),
        snapshot_revision: 0,
        snapshot_read_at: DateTime::from_timestamp(1000, 0).unwrap(),
        sources: vec![],
        publications: vec![],
        content_hash: "c".repeat(64),
        retained: 0,
        source_bytes: 10,
        visits: 20,
    };
    let full = prepare_validation_research_uses(&history, 0, 20, &|| Ok(())).unwrap();
    assert!(full.uses().is_empty());
    assert!(std::ptr::eq(full.original(), &history));
    assert_eq!(
        prepare_validation_research_uses(&history, 0, 19, &|| Ok(()))
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    let max = ValidationRules::baseline().maximum_visits;
    let exact = prepare_validation_research_uses(&history, 0, max, &|| Ok(())).unwrap();
    assert_eq!(exact.reference_visits(), max);
    assert_eq!(exact.content_hash(), full.content_hash());
    assert_eq!(
        prepare_validation_research_uses(&history, 0, max + 1, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}
