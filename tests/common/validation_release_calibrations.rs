//! Complete calibrations are collected during existing page reads; no new upstream job or SQL test.
use dx::{
    application::{
        error::Result,
        validation_calibration::{ValidationCalibrationCollector, ValidationCalibrationPopulation},
        validation_evaluation_pages::{ValidationEvaluationPage, ValidationEvaluationScan},
        validation_evaluation_source::ValidationEvaluationSource,
        validation_mapping::ValidationCalibrationMap,
        validation_parent_plan::ValidationParentPlan,
        validation_planning_inventory::ValidationPlanningInventory,
        validation_product_catalog::ValidationProductCatalog,
        validation_release_calibrations::{
            CapturedValidationCalibration, prepare_validation_release_calibrations,
        },
        validation_release_matrix::ValidationReleaseMatrix,
    },
    domain::{
        policy::content_hash, validation_rules::ValidationRules,
        validation_scope::ValidationComponent,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) struct FullCalibrations<'s, 'o>(Vec<ValidationCalibrationCollector<'s, 'o>>);
impl<'s, 'o> FullCalibrations<'s, 'o> {
    pub(super) fn new(source: &'s ValidationEvaluationSource<'o>) -> Self {
        Self(
            ValidationComponent::ALL
                .into_iter()
                .map(|c| ValidationCalibrationCollector::new(source, c).unwrap())
                .collect(),
        )
    }
    pub(super) fn retained_bytes(&self) -> usize {
        self.0.iter().map(|c| c.retained_bytes()).sum()
    }
    pub(super) fn accept(&mut self, page: &ValidationEvaluationPage, reserved: usize) {
        let mut held = self.retained_bytes();
        for collector in &mut self.0 {
            held -= collector.retained_bytes();
            collector.accept(page, reserved + held, &|| Ok(())).unwrap();
            held += collector.retained_bytes();
        }
    }
    pub(super) fn finish(
        &self,
        scan: &ValidationEvaluationScan,
        reserved: usize,
    ) -> Vec<ValidationCalibrationPopulation> {
        let mut held = reserved + self.retained_bytes();
        let mut result = Vec::with_capacity(8);
        for collector in &self.0 {
            let original = collector
                .finish(scan, held - collector.retained_bytes(), &|| Ok(()))
                .unwrap();
            held += original.retained_bytes();
            result.push(original);
        }
        result
    }
}

pub(super) fn maps<'s, 'o>(
    source: &'s ValidationEvaluationSource<'o>,
    calibrations: &'s [ValidationCalibrationPopulation],
    reserved: usize,
) -> Vec<ValidationCalibrationMap<'s, 'o>> {
    let mut held = reserved
        + calibrations
            .iter()
            .map(|c| c.retained_bytes())
            .sum::<usize>();
    calibrations
        .iter()
        .map(|c| {
            let map =
                ValidationCalibrationMap::new(source, c, held - c.retained_bytes(), &|| Ok(()))
                    .unwrap();
            held += map.retained_bytes();
            map
        })
        .collect()
}

pub(super) fn assert_inventory(
    catalog: &ValidationProductCatalog<'_, '_>,
    matrix: &ValidationReleaseMatrix<'_, '_, '_>,
    maps: &[&ValidationCalibrationMap<'_, '_>],
    reserved: usize,
) {
    let before = content_hash(&(
        matrix,
        maps.iter()
            .map(|m| (m.content_hash(), m.calibration()))
            .collect::<Vec<_>>(),
    ))
    .unwrap();
    let mut visits = catalog.reference_visits().max(matrix.reference_visits());
    // These fixtures keep the old fits alive for comparison. The production proof owns only
    // compact metadata, so a caller can drop each fit/mapping before capturing the next component.
    let original_held = reserved
        + maps
            .iter()
            .map(|m| m.retained_bytes() + m.calibration().retained_bytes())
            .sum::<usize>();
    let mut captured = Vec::with_capacity(maps.len());
    let mut captured_bytes = 0;
    for (index, mapping) in maps.iter().enumerate() {
        let held = original_held + matrix.retained_bytes() + catalog.retained_bytes()
            - mapping.retained_bytes()
            - mapping.calibration().retained_bytes()
            + captured_bytes;
        let calls = AtomicUsize::new(0);
        let proof = CapturedValidationCalibration::capture(
            mapping,
            &catalog.request().release.calibration,
            visits,
            held,
            &|| {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            },
        )
        .unwrap();
        let original = mapping.calibration();
        assert_eq!(
            content_hash(proof.scan()).unwrap(),
            content_hash(original.scan()).unwrap()
        );
        assert_eq!(
            proof.original_models_hash(),
            original.original_models_hash()
        );
        assert_eq!(proof.track(), original.track());
        assert_eq!(proof.component(), original.component());
        assert_eq!(proof.original_policy(), original.fit().original_policy());
        assert_eq!(proof.calibration_hash(), original.content_hash());
        assert_eq!(
            proof.calibration_input_hash(),
            original.calibration_input_hash()
        );
        assert_eq!(proof.numeric_fit_hash(), original.fit().content_hash());
        assert_eq!(proof.mapping_hash(), mapping.content_hash());
        assert_eq!(proof.purposes(), original.purposes());
        assert_eq!(proof.purposes().len(), 5);
        assert_eq!(proof.score_groups(), original.fit().groups().len());
        assert_eq!(proof.pav_blocks(), original.fit().blocks().len());
        if index == 0 {
            let repeated = CapturedValidationCalibration::capture(
                mapping,
                &catalog.request().release.calibration,
                proof.reference_visits(),
                held + proof.retained_bytes(),
                &|| Ok(()),
            )
            .unwrap();
            assert_eq!(proof.content_hash(), repeated.content_hash());
            assert_eq!(
                serde_json::to_vec(&proof).unwrap(),
                serde_json::to_vec(&repeated).unwrap()
            );
            drop(repeated);
            let checked = calls.load(Ordering::SeqCst);
            for limit in [0, checked / 2, checked - 1] {
                let calls = AtomicUsize::new(0);
                let error = CapturedValidationCalibration::capture(
                    mapping,
                    &catalog.request().release.calibration,
                    visits,
                    held,
                    &|| {
                        if calls.fetch_add(1, Ordering::SeqCst) >= limit {
                            Err(dx::domain::error::DomainError::new(
                                "cancelled",
                                "original_calibration",
                                "cancelled",
                            )
                            .into())
                        } else {
                            Ok(())
                        }
                    },
                )
                .unwrap_err();
                assert_eq!(error.code(), "cancelled");
            }
            for (prefix, bytes) in [
                (visits, usize::MAX),
                (ValidationRules::baseline().maximum_visits, held),
            ] {
                assert_eq!(
                    CapturedValidationCalibration::capture(
                        mapping,
                        &catalog.request().release.calibration,
                        prefix,
                        bytes,
                        &|| Ok(())
                    )
                    .unwrap_err()
                    .code(),
                    "capacity_exceeded"
                );
            }
        }
        visits = proof.reference_visits();
        captured_bytes += proof.retained_bytes();
        captured.push(proof);
    }
    let proofs = captured.iter().collect::<Vec<_>>();
    let reserved = original_held;
    let make = |prefix, held, check: &(dyn Fn() -> Result<()> + Sync)| {
        prepare_validation_release_calibrations(catalog, matrix, &proofs, prefix, held, check)
    };
    let calls = AtomicUsize::new(0);
    let result = make(visits, reserved, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let checked = calls.load(Ordering::SeqCst);
    assert!(std::ptr::eq(result.matrix(), matrix));
    assert_eq!(
        result.protocol_hash(),
        catalog.inventory().parent().protocol_hash()
    );
    assert_eq!(result.calibrations().len(), maps.len());
    assert_eq!(result.sources().len(), matrix.sources().sources().len());
    for source in result.sources() {
        match source.calibration_range {
            None => assert!(
                matrix.sources().sources()[source.source_index]
                    .release
                    .is_none()
            ),
            Some([first, through]) => {
                assert_eq!(through - first, 8);
                for (c, expected) in result.calibrations()[first..through]
                    .iter()
                    .zip(ValidationComponent::ALL)
                {
                    assert_eq!(c.source_index, source.source_index);
                    assert_eq!(c.component, expected);
                    let original = maps
                        .iter()
                        .find(|m| m.content_hash() == c.original.mapping_hash())
                        .unwrap();
                    assert!(proofs.iter().any(|p| std::ptr::eq(c.original, *p)));
                    assert_eq!(
                        c.original.assessment().fit_status,
                        original.calibration().fit().status()
                    );
                    assert_eq!(
                        c.original.assessment().eligible_samples,
                        original.calibration().fit().eligible_samples()
                    );
                    assert_eq!(
                        c.original.assessment().combined_groups,
                        original.calibration().combined_groups().len()
                    );
                }
            }
        }
    }
    let requirements =
        super::validation_release_requirements::assert_complete(catalog, &result, reserved);
    super::validation_release_context::assert_complete(&requirements, reserved);
    let mut reverse = proofs.clone();
    reverse.reverse();
    let again = prepare_validation_release_calibrations(
        catalog,
        matrix,
        &reverse,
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
    if !maps.is_empty() {
        assert!(
            prepare_validation_release_calibrations(
                catalog,
                matrix,
                &proofs[..proofs.len() - 1],
                visits,
                reserved,
                &|| Ok(())
            )
            .is_err()
        );
        let mut duplicate = proofs.clone();
        duplicate[1] = duplicate[0];
        assert!(
            prepare_validation_release_calibrations(
                catalog,
                matrix,
                &duplicate,
                visits,
                reserved,
                &|| Ok(())
            )
            .is_err()
        );
        let mut extra = proofs.clone();
        extra.push(proofs[0]);
        assert!(
            prepare_validation_release_calibrations(
                catalog,
                matrix,
                &extra,
                visits,
                reserved,
                &|| Ok(())
            )
            .is_err()
        );
        let mut different = catalog.request().release.calibration.clone();
        different.minimum_samples += 1;
        let different = CapturedValidationCalibration::capture(
            maps[0],
            &different,
            visits,
            reserved + result.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
        let mut changed = proofs.clone();
        changed[0] = &different;
        let error = prepare_validation_release_calibrations(
            catalog,
            matrix,
            &changed,
            different.reference_visits(),
            reserved,
            &|| Ok(()),
        )
        .unwrap_err();
        let dx::application::error::AppError::Domain(error) = error else {
            panic!("different support profile must be a context conflict");
        };
        assert_eq!(error.code, "context_conflict");
        assert_eq!(
            error.field,
            "validation_release_calibration_original_context"
        );
    }
    let mut other = catalog.request().clone();
    other.intent_key.push_str("-different-context");
    let parent =
        ValidationParentPlan::new(&other, dx::BUILD_FINGERPRINT, visits, reserved, &|| Ok(()))
            .unwrap();
    let inventory = ValidationPlanningInventory::new(
        &other,
        &parent,
        catalog.inventory().sources(),
        parent.reference_visits(),
        reserved,
        &|| Ok(()),
    )
    .unwrap();
    let other_catalog = ValidationProductCatalog::new(
        &other,
        &inventory,
        inventory.reference_visits(),
        reserved,
        &|| Ok(()),
    )
    .unwrap();
    assert!(
        prepare_validation_release_calibrations(
            &other_catalog,
            matrix,
            &proofs,
            visits.max(other_catalog.reference_visits()),
            reserved,
            &|| Ok(())
        )
        .is_err()
    );
    assert!(
        dx::application::validation_release_requirements::prepare_validation_release_requirements(
            &other_catalog,
            &result,
            requirements
                .reference_visits()
                .max(other_catalog.reference_visits()),
            reserved,
            &|| Ok(())
        )
        .is_err()
    );
    for limit in [1, checked / 2, checked - 1] {
        let calls = AtomicUsize::new(0);
        let error = make(visits, reserved, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) >= limit {
                Err(dx::domain::error::DomainError::new(
                    "cancelled",
                    "original_protocol",
                    "cancelled",
                )
                .into())
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(error.code(), "cancelled");
    }
    assert!(make(visits - 1, reserved, &|| Ok(())).is_err());
    assert_eq!(
        make(visits, usize::MAX, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(
        make(
            ValidationRules::baseline().maximum_visits,
            reserved,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        before,
        content_hash(&(
            matrix,
            maps.iter()
                .map(|m| (m.content_hash(), m.calibration()))
                .collect::<Vec<_>>()
        ))
        .unwrap()
    );
}
