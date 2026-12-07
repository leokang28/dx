use super::*;

fn page(ordinal: usize, first_sample: usize, samples: usize) -> ValidationStatisticsWorkUnit {
    ValidationStatisticsWorkUnit {
        ordinal: 10 + ordinal,
        work: ValidationStatisticsWork::ThresholdDetectionPage {
            scope_index: 2,
            source_index: 1,
            page_ordinal: ordinal,
            first_sample,
            samples,
        },
        products: vec![3, 5, 8],
        content_hash: "a".repeat(64),
    }
}
fn complete(ordinal: usize) -> ValidationStatisticsWorkUnit {
    ValidationStatisticsWorkUnit {
        ordinal,
        work: ValidationStatisticsWork::ThresholdDetectionComplete {
            scope_index: 2,
            source_index: 1,
        },
        products: vec![3, 5, 8],
        content_hash: "a".repeat(64),
    }
}
fn select(
    unit: &ValidationStatisticsWorkUnit,
    accepted: usize,
    rows: usize,
    previous: Option<usize>,
) -> Result<Step> {
    selected(unit, 2, 1, accepted, rows, previous, &[3, 5, 8])
}

#[test]
fn exact_first_pass_pages_and_separate_completion_keep_all_original_rows_and_products() {
    assert_eq!(
        select(&page(0, 0, 128), 0, 132, None).unwrap(),
        Step::Page {
            ordinal: 0,
            first_sample: 0,
            samples: 128
        }
    );
    assert_eq!(
        select(&page(1, 128, 4), 1, 132, Some(10)).unwrap(),
        Step::Page {
            ordinal: 1,
            first_sample: 128,
            samples: 4
        }
    );
    assert_eq!(
        select(&complete(12), 2, 132, Some(11)).unwrap(),
        Step::Complete { pages: 2 }
    );
    assert_eq!(
        select(&complete(10), 0, 0, None).unwrap(),
        Step::Complete { pages: 0 }
    );
    assert!(select(&page(0, 0, 0), 0, 0, None).is_err());
    assert!(select(&complete(12), 1, 132, Some(11)).is_err());
}

#[test]
fn wrong_scope_source_coordinates_or_missing_declared_products_never_select_a_unit() {
    for changed in [page(0, 1, 128), page(0, 0, 127), page(1, 128, 3)] {
        assert!(select(&changed, 0, 132, None).is_err());
    }
    let good = page(0, 0, 128);
    for (scope, source) in [(3, 1), (2, 0)] {
        assert!(selected(&good, scope, source, 0, 132, None, &[3, 5, 8]).is_err());
    }
    for products in [&[3, 5][..], &[3, 5, 8, 9][..], &[8, 5, 3][..]] {
        assert!(selected(&good, 2, 1, 0, 132, None, products).is_err());
    }
    let mut other = good;
    other.work = ValidationStatisticsWork::ThresholdDelayComplete {
        scope_index: 2,
        source_index: 1,
        detection_complete_unit: 9,
    };
    assert!(select(&other, 0, 132, None).is_err());
    other.work = ValidationStatisticsWork::ThresholdFailedSource {
        scope_index: 2,
        source_index: 1,
    };
    assert!(select(&other, 0, 0, None).is_err());
}

#[test]
fn repeated_skipped_or_overflowing_prefixes_cannot_advance_the_original_page() {
    assert!(select(&page(0, 0, 128), 1, 132, Some(10)).is_err());
    assert!(select(&page(1, 128, 4), 0, 132, None).is_err());
    assert!(select(&page(1, 128, 4), 1, 132, Some(9)).is_err());
    assert!(select(&page(1, 128, 4), 1, 132, Some(usize::MAX)).is_err());
    assert!(select(&complete(12), 3, 132, Some(11)).is_err());
    assert!(select(&complete(12), 0, usize::MAX, None).is_err());
}

#[test]
fn all_execution_budget_dimensions_are_inherited_without_reset() {
    let base = ValidationStatisticsUsage {
        source_bytes: 40,
        reference_visits: 70,
        workspace_peak_bytes: 200,
    };
    checked_usage(base, base).unwrap();
    checked_usage(
        ValidationStatisticsUsage {
            source_bytes: 41,
            reference_visits: 71,
            workspace_peak_bytes: 201,
        },
        base,
    )
    .unwrap();
    for weak in [
        ValidationStatisticsUsage {
            source_bytes: 39,
            ..base
        },
        ValidationStatisticsUsage {
            reference_visits: 69,
            ..base
        },
        ValidationStatisticsUsage {
            workspace_peak_bytes: 199,
            ..base
        },
    ] {
        assert!(
            matches!(checked_usage(weak, base), Err(AppError::Domain(ref d)) if d.field == "validation_threshold_preparation_budget_reset")
        );
    }
    assert!(
        checked_usage(
            ValidationStatisticsUsage {
                source_bytes: usize::MAX,
                ..base
            },
            base
        )
        .is_err()
    );
}
