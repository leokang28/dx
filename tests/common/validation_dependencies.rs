//! Reuse existing publications and evaluation pages; no new SQLx setup or source pipeline.
use dx::{
    application::{
        error::AppError, research_runs::ResearchRegistration,
        validation_dependencies::ValidationDependencySource,
        validation_evaluation_pages::ValidationEvaluationPage,
        validation_evaluation_source::ValidationEvaluationSource,
    },
    domain::{policy::content_hash, validation_rules::ValidationRules},
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn cancelled() -> AppError {
    dx::domain::error::DomainError::new("cancelled", "synthetic-dependencies", "cancelled").into()
}

pub(super) fn assert_source<'a>(
    source: &'a ValidationEvaluationSource<'_>,
    original: &'a ResearchRegistration,
) -> ValidationDependencySource<'a> {
    let before = content_hash(original).unwrap();
    let limit = ValidationRules::baseline().maximum_frozen_bytes;
    let original_bytes = serde_json::to_vec(original).unwrap().len();
    assert!(original_bytes < limit);
    let calls = AtomicUsize::new(0);
    let result = ValidationDependencySource::bind(source, original, 0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    assert!(std::ptr::eq(
        result.preparation(),
        &original.prepared.preparation
    ));
    assert!(std::ptr::eq(
        result.original_source(),
        &original.prepared.source
    ));
    assert_eq!(result.source_hash(), source.content_hash());
    assert_eq!(
        result.preparation().dependencies.counts,
        source.view().original.dependencies
    );
    assert_eq!(result.preparation().counts, source.view().original.counts);
    assert_eq!(
        result.preparation().samples.len(),
        source.view().original.counts.registered
    );
    let wire = serde_json::to_value(&result).unwrap();
    assert_eq!(
        wire["research_context"],
        serde_json::to_value(&source.view().original.context).unwrap()
    );
    assert_eq!(
        wire["comparison_context"],
        serde_json::to_value(&source.view().context).unwrap()
    );
    assert!(ValidationDependencySource::bind(source, original, usize::MAX, &|| Ok(())).is_err());
    for fail_at in 0..calls.load(Ordering::SeqCst) {
        let call = AtomicUsize::new(0);
        assert_eq!(
            ValidationDependencySource::bind(source, original, result.retained_bytes(), &|| {
                if call.fetch_add(1, Ordering::SeqCst) == fail_at {
                    Err(cancelled())
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "cancelled"
        );
    }
    let again =
        ValidationDependencySource::bind(source, original, result.retained_bytes(), &|| Ok(()))
            .unwrap();
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&again).unwrap()
    );
    drop(again);

    // Full roots must bind the body, even when every declared hash remains the original value.
    for case in 0..10 {
        let mut changed = original.clone();
        match case {
            0 => changed.job_id = uuid::Uuid::from_u128(0xdead),
            1 => changed.registered_at += chrono::Duration::microseconds(1),
            2 => changed.business_hash = "f".repeat(64),
            3 => changed.request.intent_key.push_str("-another"),
            4 => changed.prepared.build_fingerprint = "f".repeat(64),
            5 => changed.prepared.preparation.dependencies.calendar_hash = "f".repeat(64),
            6 => {
                changed
                    .prepared
                    .preparation
                    .isolation
                    .policy
                    .time_block_sessions += 1
            }
            7 => changed
                .prepared
                .source
                .calendar
                .version
                .push_str("-changed"),
            8 => changed.prepared.source.lineage.content_hash = "f".repeat(64),
            _ => {
                changed
                    .prepared
                    .preparation
                    .partitions
                    .outside_registered_intervals += 1
            }
        }
        assert_eq!(
            ValidationDependencySource::bind(
                source,
                &changed,
                result.retained_bytes() + original_bytes,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "context_conflict",
            "case {case}"
        );
    }
    if !original.prepared.preparation.samples.is_empty() {
        for case in 0..3 {
            let mut changed = original.clone();
            match case {
                0 => {
                    changed
                        .prepared
                        .preparation
                        .dependencies
                        .groups
                        .pop()
                        .unwrap();
                }
                1 => {
                    changed.prepared.preparation.dependencies.combined_groups[0]
                        .sample_indices
                        .pop()
                        .unwrap();
                }
                _ => changed.prepared.preparation.samples[0].sample_hash = "f".repeat(64),
            }
            assert_eq!(
                ValidationDependencySource::bind(
                    source,
                    &changed,
                    result.retained_bytes() + original_bytes,
                    &|| Ok(())
                )
                .unwrap_err()
                .code(),
                "context_conflict"
            );
            // Self-consistent replacement roots still cannot replace the actual original context.
            changed.prepared.content_hash = changed.prepared.fingerprint(&changed.request).unwrap();
            assert_eq!(
                ValidationDependencySource::bind(
                    source,
                    &changed,
                    result.retained_bytes() + original_bytes,
                    &|| Ok(())
                )
                .unwrap_err()
                .code(),
                "context_conflict"
            );
        }
    } else {
        assert!(result.preparation().batches.is_empty());
        assert!(result.preparation().dependencies.samples.is_empty());
        assert!(!result.original_source().calendar.days.is_empty());
    }
    super::validation_dependency_projection::assert_projection(&result);
    assert_eq!(content_hash(original).unwrap(), before);
    result
}

pub(super) fn assert_page(
    source: &ValidationDependencySource<'_>,
    page: &ValidationEvaluationPage,
    foreign: Option<&ValidationEvaluationPage>,
    reserved: usize,
) {
    let before = content_hash(page).unwrap();
    let calls = AtomicUsize::new(0);
    source
        .verify_page(page, reserved, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    assert!(source.verify_page(page, usize::MAX, &|| Ok(())).is_err());
    if let Some(foreign) = foreign {
        assert_ne!(page.source_hash(), foreign.source_hash());
        assert_eq!(
            source
                .verify_page(foreign, reserved, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    for fail_at in [
        0,
        calls.load(Ordering::SeqCst) / 2,
        calls.load(Ordering::SeqCst) - 1,
    ] {
        let call = AtomicUsize::new(0);
        assert_eq!(
            source
                .verify_page(page, reserved, &|| {
                    if call.fetch_add(1, Ordering::SeqCst) == fail_at {
                        Err(cancelled())
                    } else {
                        Ok(())
                    }
                })
                .unwrap_err()
                .code(),
            "cancelled"
        );
    }
    source.verify_page(page, reserved, &|| Ok(())).unwrap();
    assert_eq!(content_hash(page).unwrap(), before);
}
