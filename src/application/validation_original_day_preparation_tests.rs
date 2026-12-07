use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn units() -> Vec<ValidationStatisticsWorkUnit> {
    [
        ValidationStatisticsWork::OriginalDay {
            source_index: 0,
            day_ordinal: 0,
            candidates: 0,
        },
        ValidationStatisticsWork::OriginalDay {
            source_index: 0,
            day_ordinal: 1,
            candidates: 5,
        },
        ValidationStatisticsWork::SourceComplete { source_index: 0 },
        ValidationStatisticsWork::OriginalDay {
            source_index: 1,
            day_ordinal: 0,
            candidates: 9,
        },
    ]
    .into_iter()
    .enumerate()
    .map(|(ordinal, work)| ValidationStatisticsWorkUnit {
        ordinal,
        work,
        products: vec![0, 1],
        content_hash: format!("{ordinal:064x}"),
    })
    .collect()
}

#[test]
fn original_days_keep_zero_candidates_and_other_source_coordinates_separate() {
    let units = units();
    assert_eq!(
        day_unit(&units, 0, 0, &[0, 5], &|| Ok(())).unwrap().ordinal,
        0
    );
    assert_eq!(
        day_unit(&units, 0, 1, &[0, 5], &|| Ok(())).unwrap().ordinal,
        1
    );
    assert_eq!(day_unit(&units, 1, 0, &[9], &|| Ok(())).unwrap().ordinal, 3);
    for (source, day, counts) in [(0, 2, &[0, 5][..]), (2, 0, &[9][..]), (1, 0, &[][..])] {
        assert!(day_unit(&units, source, day, counts, &|| Ok(())).is_err());
    }
}

#[test]
fn an_existing_selected_day_does_not_hide_missing_reordered_or_changed_original_days() {
    for case in 0..6 {
        let mut units = units();
        match case {
            0 => units[1].ordinal = 0,
            1 => {
                units[1].work = ValidationStatisticsWork::OriginalDay {
                    source_index: 0,
                    day_ordinal: 0,
                    candidates: 5,
                }
            }
            2 => {
                units[1].work = ValidationStatisticsWork::OriginalDay {
                    source_index: 0,
                    day_ordinal: 1,
                    candidates: 4,
                }
            }
            3 => units[1].work = ValidationStatisticsWork::SourceComplete { source_index: 0 },
            4 => {
                units.swap(1, 2);
                for (ordinal, unit) in units.iter_mut().enumerate() {
                    unit.ordinal = ordinal;
                }
            }
            5 => {
                units[0].work = ValidationStatisticsWork::OriginalDay {
                    source_index: 0,
                    day_ordinal: 0,
                    candidates: 1,
                }
            }
            _ => unreachable!(),
        }
        assert_eq!(
            day_unit(&units, 0, 0, &[0, 5], &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict",
            "case {case}"
        );
    }
}

#[test]
fn cancellation_after_finding_the_requested_day_still_rejects_preparation() {
    let units = units();
    let seen = AtomicUsize::new(0);
    let check = || {
        if seen.fetch_add(1, Ordering::SeqCst) + 1 == units.len() {
            Err(AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    assert_eq!(
        day_unit(&units, 0, 0, &[0, 5], &check).unwrap_err().code(),
        "work_timeout"
    );
    assert_eq!(seen.load(Ordering::SeqCst), units.len());
    assert_eq!(
        day_unit(&units, 0, 0, &[0, 5], &|| Ok(())).unwrap().ordinal,
        0
    );
}
