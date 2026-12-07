//! Synchronous consumer of an existing actual page; no new upstream or database scenario.
use dx::{
    application::{
        error::AppError, validation_agreement::ValidationAgreementPage,
        validation_evaluation_pages::ValidationEvaluationPage,
        validation_evaluation_source::ValidationEvaluationSource,
    },
    domain::{validation_rules::ValidationRules, validation_scope::ValidationComponent as C},
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn assert_page(
    source: &ValidationEvaluationSource<'_>,
    other_source: &ValidationEvaluationSource<'_>,
    page: &ValidationEvaluationPage,
) {
    let before = serde_json::to_vec(page).unwrap();
    for pair in [(C::B1, C::B0Historical), (C::B0Historical, C::B0Random)] {
        let calls = AtomicUsize::new(0);
        let result = ValidationAgreementPage::bind(source, page, pair, 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
        let final_call = calls.load(Ordering::SeqCst) - 1;
        assert_eq!(result.rows().len(), page.rows().len());
        assert_eq!(result.cohorts().registered(), page.rows().len());
        assert_eq!(
            result
                .purposes()
                .values()
                .flat_map(|v| v.values())
                .sum::<usize>(),
            page.rows().len()
        );
        assert_eq!(
            result.cohorts().track(),
            source.view().original.configuration.track
        );
        for (actual, original) in result.rows().iter().zip(page.rows()) {
            assert!(std::ptr::eq(actual.original(), original.original()));
            assert_eq!(
                &actual.candidate().decision,
                original.component(pair.0).score()
            );
            assert_eq!(
                &actual.baseline().decision,
                original.component(pair.1).score()
            );
            assert_eq!(
                actual.candidate().original_model_row_hash,
                original.component(pair.0).model().content_hash()
            );
            assert_eq!(
                actual.baseline().original_model_row_hash,
                original.component(pair.1).model().content_hash()
            );
        }
        assert_eq!(
            serde_json::to_vec(&result).unwrap(),
            serde_json::to_vec(
                &ValidationAgreementPage::bind(source, page, pair, 0, &|| Ok(())).unwrap()
            )
            .unwrap()
        );
        assert!(!result.content_hash().is_empty());
        assert_eq!(
            ValidationAgreementPage::bind(other_source, page, pair, 0, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        assert_eq!(
            ValidationAgreementPage::bind(
                source,
                page,
                pair,
                ValidationRules::baseline().maximum_frozen_bytes,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "capacity_exceeded"
        );
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            ValidationAgreementPage::bind(source, page, pair, 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == final_call {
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
    assert_eq!(serde_json::to_vec(page).unwrap(), before);
}
