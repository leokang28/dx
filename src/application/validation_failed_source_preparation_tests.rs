use super::*;
use crate::domain::validation_scope::ValidationComponent;

fn units(work: Vec<ValidationStatisticsWork>) -> Vec<ValidationStatisticsWorkUnit> {
    work.into_iter()
        .enumerate()
        .map(|(ordinal, work)| ValidationStatisticsWorkUnit {
            ordinal,
            work,
            products: vec![ordinal],
            content_hash: format!("{ordinal:064x}"),
        })
        .collect()
}

#[test]
fn failed_unit_keeps_original_global_position_and_other_sources_distinct() {
    let list = units(vec![
        ValidationStatisticsWork::OriginalDay {
            source_index: 0,
            day_ordinal: 0,
            candidates: 0,
        },
        ValidationStatisticsWork::SourceComplete { source_index: 0 },
        ValidationStatisticsWork::FailedSource { source_index: 1 },
        ValidationStatisticsWork::FailedSource { source_index: 2 },
        ValidationStatisticsWork::ThresholdFailedSource {
            scope_index: 0,
            source_index: 1,
        },
    ]);
    let actual = failed_unit(&list, 1, &|| Ok(())).unwrap();
    assert_eq!(actual.ordinal, 2);
    assert_eq!(actual.content_hash, format!("{:064x}", 2));
    assert_eq!(failed_unit(&list, 2, &|| Ok(())).unwrap().ordinal, 3);
    for wrong in [0, 3] {
        assert!(failed_unit(&list, wrong, &|| Ok(())).is_err());
    }
}

#[test]
fn failure_cannot_coexist_with_successful_units_or_be_missing_duplicated_or_repositioned() {
    use ValidationStatisticsWork as W;
    for success in [
        W::OriginalDay {
            source_index: 1,
            day_ordinal: 0,
            candidates: 0,
        },
        W::EvaluationPage {
            source_index: 1,
            page_ordinal: 0,
            first_sample: 0,
            samples: 1,
        },
        W::SourceRawDiagnostics {
            source_index: 1,
            component: ValidationComponent::B1,
        },
        W::Calibration {
            source_index: 1,
            component: ValidationComponent::B1,
        },
        W::SourceComplete { source_index: 1 },
    ] {
        let list = units(vec![W::FailedSource { source_index: 1 }, success]);
        assert!(failed_unit(&list, 1, &|| Ok(())).is_err());
    }
    assert!(failed_unit(&[], 1, &|| Ok(())).is_err());
    let mut list = units(vec![
        W::FailedSource { source_index: 1 },
        W::FailedSource { source_index: 1 },
    ]);
    assert!(failed_unit(&list, 1, &|| Ok(())).is_err());
    list.pop();
    list[0].ordinal = 1;
    assert!(failed_unit(&list, 1, &|| Ok(())).is_err());
}

#[test]
fn cancellation_after_finding_the_original_failure_still_returns_no_preparation_unit() {
    let list = units(vec![ValidationStatisticsWork::FailedSource {
        source_index: 0,
    }]);
    let count = AtomicUsize::new(0);
    failed_unit(&list, 0, &|| {
        count.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let total = count.load(Ordering::SeqCst);
    assert!(total >= 2);
    for stop in [0, total - 1] {
        count.store(0, Ordering::SeqCst);
        assert!(matches!(
            failed_unit(&list, 0, &|| {
                if count.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            }),
            Err(AppError::WorkTimeout)
        ));
    }
    assert_eq!(failed_unit(&list, 0, &|| Ok(())).unwrap().ordinal, 0);
}
