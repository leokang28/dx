//! Reuse actual complete calibration/source fixtures; no new SQL test or upstream reconstruction.
use dx::{
    application::{
        error::Result,
        validation_product_catalog::ValidationProductCatalog,
        validation_release_calibrations::ValidationReleaseCalibrations,
        validation_release_requirements::{
            ValidationReleaseRequirements, prepare_validation_release_requirements,
        },
    },
    domain::{
        error::DomainError, policy::content_hash, validation_rules::ValidationRules,
        validation_scope::ValidationComponent,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn assert_complete<'a>(
    catalog: &'a ValidationProductCatalog<'_, '_>,
    original: &'a ValidationReleaseCalibrations<'a>,
    reserved: usize,
) -> ValidationReleaseRequirements<'a> {
    let before = content_hash(&(catalog, original)).unwrap();
    let visits = catalog.reference_visits().max(original.reference_visits());
    let make = |prefix, bytes, check: &(dyn Fn() -> Result<()> + Sync)| {
        prepare_validation_release_requirements(catalog, original, prefix, bytes, check)
    };
    let calls = AtomicUsize::new(0);
    let result = make(visits, reserved, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    assert!(std::ptr::eq(result.original(), original));
    assert_eq!(result.scopes().len(), catalog.scopes().len());
    assert_eq!(result.sources().len(), original.sources().len());
    assert_eq!(
        result.hypotheses().len(),
        catalog
            .request()
            .hypotheses
            .families
            .iter()
            .map(|f| f.hypotheses.len())
            .sum::<usize>()
    );
    for (i, scope) in result.scopes().iter().enumerate() {
        assert_eq!(scope.scope_index, i);
        assert_eq!(scope.contrasts.len(), catalog.scopes()[i].contrasts.len());
        assert_eq!(
            scope
                .components
                .iter()
                .map(|c| c.component)
                .collect::<Vec<_>>(),
            ValidationComponent::ALL
        );
        assert_eq!(scope.required, !scope.reasons.is_empty());
    }
    for source in result.sources() {
        assert!(source.complete_dependency_required);
        assert_eq!(
            source.scope_indices,
            catalog
                .scopes()
                .iter()
                .enumerate()
                .filter_map(|(i, s)| s.input_sources.contains(&source.source_index).then_some(i))
                .collect::<Vec<_>>()
        );
        for component in &source.components {
            let any = |calibration: bool| {
                source.scope_indices.iter().any(|i| {
                    let c = result.scopes()[*i]
                        .components
                        .iter()
                        .find(|c| c.component == component.component)
                        .unwrap();
                    if calibration {
                        c.calibration_required
                    } else {
                        c.model_required
                    }
                })
            };
            assert_eq!(component.model_required, any(false));
            assert_eq!(component.calibration_required, any(true));
        }
    }
    for h in result.hypotheses() {
        let declared =
            &catalog.request().hypotheses.families[h.family_index].hypotheses[h.hypothesis_index];
        assert_eq!(catalog.scopes()[h.scope_index].scope, declared.scope);
        assert_eq!(
            catalog.scopes()[h.scope_index].contrasts[h.contrast_index],
            (declared.candidate, declared.baseline)
        );
        assert_eq!(
            h.required,
            catalog
                .request()
                .release
                .required_hypothesis_ids
                .contains(&declared.hypothesis_id)
        );
    }
    let again = make(
        result.reference_visits(),
        reserved + result.retained_bytes(),
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&again).unwrap()
    );
    drop(again);
    let checked = calls.load(Ordering::SeqCst);
    for limit in [0, checked / 2, checked - 1] {
        let calls = AtomicUsize::new(0);
        let error = make(visits, reserved, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) >= limit {
                Err(DomainError::new("cancelled", "original_requirements", "cancelled").into())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error.code(), "cancelled");
    }
    assert!(make(visits - 1, reserved, &|| Ok(())).is_err());
    for (prefix, bytes) in [
        (visits, usize::MAX),
        (ValidationRules::baseline().maximum_visits, reserved),
    ] {
        assert_eq!(
            make(prefix, bytes, &|| Ok(())).unwrap_err().code(),
            "capacity_exceeded"
        );
    }
    assert_eq!(content_hash(&(catalog, original)).unwrap(), before);
    result
}
