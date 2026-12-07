//! Reuse the existing complete published/failed sources; no new SQLx fixture per rule.
use dx::{
    application::{
        error::{AppError, Result},
        validation_parent_plan::ValidationParentPlan,
        validation_planning_inventory::{
            ValidationPlanningInventory, ValidationPlanningOutcome as Outcome,
        },
        validation_product_catalog::ValidationProductCatalog,
        validation_release_source::ValidationReleaseSource,
        validation_release_sources::{
            ValidationSourceGap as Gap, prepare_validation_release_sources,
        },
        validation_sensitivity::ValidationSensitivityInventory,
    },
    domain::{
        policy::content_hash, record::Provenance, research_capabilities::ResearchBaseline,
        validation_rules::ValidationRules,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) fn assert_sources<'a, 's>(
    catalog: &ValidationProductCatalog<'_, 's>,
    original: &'a ValidationSensitivityInventory<'s>,
    releases: &[&'a ValidationReleaseSource],
    reserved: usize,
) -> dx::application::validation_release_sources::ValidationReleaseSources<'a, 's> {
    let before = content_hash(&(catalog, original, releases)).unwrap();
    let visits = releases
        .iter()
        .map(|r| r.reference_visits())
        .chain([catalog.reference_visits(), original.reference_visits()])
        .max()
        .unwrap();
    let make = |prefix, held, check: &(dyn Fn() -> Result<()> + Sync)| {
        prepare_validation_release_sources(catalog, original, releases, prefix, held, check)
    };
    let calls = AtomicUsize::new(0);
    let result = make(visits, reserved, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let checks = calls.load(Ordering::SeqCst);
    assert_eq!(result.catalog_hash(), catalog.content_hash());
    assert!(std::ptr::eq(result.original(), original));
    assert_eq!(result.sources().len(), original.sources().len());
    let mut published = 0;
    for (i, (actual, source)) in result.sources().iter().zip(original.sources()).enumerate() {
        assert_eq!(actual.source_index, i);
        match source.outcome {
            Outcome::Failed(_) => {
                assert!(actual.release.is_none());
                assert!(actual.models.is_none());
                assert_eq!(actual.gaps, [Gap::OriginalSourceFailed]);
            }
            Outcome::Published(plan) => {
                published += 1;
                let release = actual.release.unwrap();
                assert_eq!(release.source_hash(), plan.source_hash());
                assert_eq!(
                    release.sensitivity_hash(),
                    source.parameters.unwrap().content_hash()
                );
                assert!(actual.gaps.contains(&Gap::ExploratorySource));
                // An isolated test fixture can exercise original Source records. Preserve
                // their actual stored provenance, rather than inferring it from the test name.
                assert_eq!(
                    actual.gaps.contains(&Gap::SyntheticEvidence),
                    release
                        .original()
                        .content
                        .capabilities
                        .sources
                        .iter()
                        .any(|day| day.provenance == Provenance::Synthetic)
                );
                assert!(
                    actual
                        .gaps
                        .contains(&Gap::OriginalSourceNotResearchEligible)
                );
                let models = actual.models.as_ref().unwrap();
                assert_eq!(
                    models.iter().map(|m| m.baseline).collect::<Vec<_>>(),
                    ResearchBaseline::ALL
                );
                assert_eq!(models.iter().map(|m| m.components.len()).sum::<usize>(), 8);
                for model in models {
                    assert_eq!(
                        model.capability,
                        &release.original().content.capabilities.baselines[&model.baseline]
                    );
                    for component in &model.components {
                        assert_eq!(component.component.baseline(), model.baseline);
                    }
                }
            }
        }
    }
    assert_eq!(published, releases.len());
    // The entire original inventory, including batch errors and unselected candidates, survives.
    let encoded = serde_json::to_value(&result).unwrap();
    assert_eq!(encoded["original"], serde_json::to_value(original).unwrap());
    let held = reserved + result.retained_bytes();
    let mut reordered = releases.to_vec();
    reordered.reverse();
    assert_eq!(
        prepare_validation_release_sources(
            catalog,
            original,
            &reordered,
            result.reference_visits(),
            held,
            &|| Ok(())
        )
        .unwrap()
        .content_hash(),
        result.content_hash()
    );
    for omitted in 0..releases.len() {
        let mut missing = releases.to_vec();
        missing.remove(omitted);
        assert_eq!(
            prepare_validation_release_sources(catalog, original, &missing, visits, held, &|| Ok(
                ()
            ))
            .unwrap_err()
            .code(),
            "context_conflict"
        );
    }
    if let Some(first) = releases.first() {
        let mut duplicate = releases.to_vec();
        duplicate.push(first);
        assert_eq!(
            prepare_validation_release_sources(
                catalog,
                original,
                &duplicate,
                visits,
                held,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "context_conflict"
        );
    }
    // Same source bodies under another full protocol cannot authorize this result.
    let mut changed = catalog.request().clone();
    changed.random_seed = if changed.random_seed == "2222222222222222" {
        "3333333333333333"
    } else {
        "2222222222222222"
    }
    .into();
    let parent = ValidationParentPlan::new(
        &changed,
        dx::BUILD_FINGERPRINT,
        result.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    let inventory = ValidationPlanningInventory::new(
        &changed,
        &parent,
        catalog.inventory().sources(),
        parent.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    let wrong_catalog = ValidationProductCatalog::new(
        &changed,
        &inventory,
        inventory.reference_visits(),
        held,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(
        prepare_validation_release_sources(
            &wrong_catalog,
            original,
            releases,
            wrong_catalog.reference_visits(),
            held,
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "context_conflict"
    );
    drop(wrong_catalog);
    drop(inventory);
    drop(parent);
    assert_eq!(
        make(visits - 1, held, &|| Ok(())).unwrap_err().code(),
        "context_conflict"
    );
    for stop in [0, checks / 2, checks - 1] {
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            make(visits, held, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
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
    let rules = ValidationRules::baseline();
    let used = result.reference_visits() - visits;
    assert_eq!(
        make(rules.maximum_visits - used, held, &|| Ok(()))
            .unwrap()
            .reference_visits(),
        rules.maximum_visits
    );
    assert_eq!(
        make(rules.maximum_visits - used + 1, held, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    assert_eq!(
        make(visits, usize::MAX, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    let (mut low, mut high) = (held, rules.maximum_frozen_bytes);
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        match make(visits, mid, &|| Ok(())) {
            Ok(v) => {
                assert_eq!(v.content_hash(), result.content_hash());
                low = mid;
            }
            Err(e) => {
                assert_eq!(e.code(), "capacity_exceeded");
                high = mid;
            }
        }
    }
    assert!(make(visits, low, &|| Ok(())).is_ok());
    assert_eq!(
        make(visits, high, &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
    assert_eq!(
        before,
        content_hash(&(catalog, original, releases)).unwrap()
    );
    result
}
