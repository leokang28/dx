use super::*;

fn selection(accepted: usize) -> Selection {
    Selection {
        scope: 2,
        source: 1,
        product: 9,
        registered: 132,
        accepted,
        previous_unit: 10 + accepted,
        detection_unit: 10,
    }
}
fn page(ordinal: usize, first_sample: usize, samples: usize) -> ValidationStatisticsWorkUnit {
    ValidationStatisticsWorkUnit {
        ordinal: 11 + ordinal,
        work: ValidationStatisticsWork::ThresholdDelayPage {
            scope_index: 2,
            source_index: 1,
            page_ordinal: ordinal,
            first_sample,
            samples,
            detection_complete_unit: 10,
        },
        products: vec![9],
        content_hash: "a".repeat(64),
    }
}
fn complete(ordinal: usize) -> ValidationStatisticsWorkUnit {
    ValidationStatisticsWorkUnit {
        ordinal,
        work: ValidationStatisticsWork::ThresholdDelayComplete {
            scope_index: 2,
            source_index: 1,
            detection_complete_unit: 10,
        },
        products: vec![9],
        content_hash: "b".repeat(64),
    }
}

#[test]
fn second_pass_keeps_exact_original_pages_and_a_separate_real_zero_completion() {
    assert_eq!(
        selection(0).select(&page(0, 0, 128)).unwrap(),
        Step::Page {
            ordinal: 0,
            first_sample: 0,
            samples: 128
        }
    );
    assert_eq!(
        selection(1).select(&page(1, 128, 4)).unwrap(),
        Step::Page {
            ordinal: 1,
            first_sample: 128,
            samples: 4
        }
    );
    assert_eq!(
        selection(2).select(&complete(13)).unwrap(),
        Step::Complete { pages: 2 }
    );
    let empty = Selection {
        registered: 0,
        ..selection(0)
    };
    assert_eq!(
        empty.select(&complete(11)).unwrap(),
        Step::Complete { pages: 0 }
    );
    assert!(empty.select(&page(0, 0, 0)).is_err());
    assert!(selection(1).select(&complete(12)).is_err());
}

#[test]
fn different_detection_scope_source_coordinates_or_products_cannot_reuse_a_delay_unit() {
    for mismatch in [
        Selection {
            scope: 3,
            ..selection(0)
        },
        Selection {
            source: 2,
            ..selection(0)
        },
        Selection {
            product: 8,
            ..selection(0)
        },
        Selection {
            detection_unit: 9,
            ..selection(0)
        },
    ] {
        assert!(mismatch.select(&page(0, 0, 128)).is_err());
    }
    for wrong in [page(0, 1, 128), page(0, 0, 127)] {
        assert!(selection(0).select(&wrong).is_err());
    }
    assert!(selection(1).select(&page(1, 128, 3)).is_err());
    for products in [vec![], vec![9, 10], vec![9, 9]] {
        let mut wrong = page(0, 0, 128);
        wrong.products = products;
        assert!(selection(0).select(&wrong).is_err());
    }
    let mut wrong = complete(11);
    wrong.work = ValidationStatisticsWork::ThresholdDetectionComplete {
        scope_index: 2,
        source_index: 1,
    };
    assert!(selection(0).select(&wrong).is_err());
    wrong.work = ValidationStatisticsWork::ThresholdFailedSource {
        scope_index: 2,
        source_index: 1,
    };
    assert!(
        Selection {
            registered: 0,
            ..selection(0)
        }
        .select(&wrong)
        .is_err()
    );
}

#[test]
fn replay_skips_and_overflow_cannot_advance_the_second_pass_prefix() {
    assert!(selection(1).select(&page(0, 0, 128)).is_err());
    assert!(selection(0).select(&page(1, 128, 4)).is_err());
    for previous_unit in [9, 11, usize::MAX] {
        assert!(
            Selection {
                previous_unit,
                ..selection(0)
            }
            .select(&page(0, 0, 128))
            .is_err()
        );
    }
    assert!(selection(3).select(&complete(14)).is_err());
    assert!(
        Selection {
            registered: usize::MAX,
            ..selection(0)
        }
        .select(&complete(11))
        .is_err()
    );
}

#[test]
fn original_page_identity_includes_coordinates_receipt_generation_and_first_time() {
    let original = ValidationPublishedPageReference {
        page_ordinal: 1,
        unit_ordinal: 6,
        unit_hash: "a".repeat(64),
        content_hash: "b".repeat(64),
        generation: 8,
        recorded_at: DateTime::from_timestamp_micros(1_700_000_000_000_000).unwrap(),
    };
    assert!(same_page(&original, &original.clone()));
    for field in 0..6 {
        let mut changed = original.clone();
        match field {
            0 => changed.page_ordinal += 1,
            1 => changed.unit_ordinal += 1,
            2 => changed.unit_hash = "c".repeat(64),
            3 => changed.content_hash = "d".repeat(64),
            4 => changed.generation += 1,
            5 => changed.recorded_at += chrono::Duration::microseconds(1),
            _ => unreachable!(),
        }
        assert!(!same_page(&original, &changed));
    }
}
