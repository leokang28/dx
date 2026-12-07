use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

fn units(work: Vec<ValidationStatisticsWork>) -> Vec<ValidationStatisticsWorkUnit> {
    work.into_iter()
        .enumerate()
        .map(|(ordinal, work)| ValidationStatisticsWorkUnit {
            ordinal,
            work,
            products: vec![0],
            content_hash: format!("{ordinal:064x}"),
        })
        .collect()
}

#[test]
fn original_summary_uses_its_own_source_unit_and_failure_never_becomes_empty_success() {
    let work = units(vec![
        ValidationStatisticsWork::FailedSource { source_index: 0 },
        ValidationStatisticsWork::OriginalDay {
            source_index: 1,
            day_ordinal: 0,
            candidates: 0,
        },
        ValidationStatisticsWork::SourceComplete { source_index: 1 },
        ValidationStatisticsWork::SourceComplete { source_index: 2 },
    ]);
    assert_eq!(discovery_unit(&work, 1, &|| Ok(())).unwrap().ordinal, 2);
    assert_eq!(discovery_unit(&work, 2, &|| Ok(())).unwrap().ordinal, 3);
    for source in [0, 3] {
        assert_eq!(
            discovery_unit(&work, source, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}

#[test]
fn duplicate_missing_or_conflicting_final_source_units_cannot_bind_original_summary() {
    for second in [
        ValidationStatisticsWork::SourceComplete { source_index: 0 },
        ValidationStatisticsWork::FailedSource { source_index: 0 },
    ] {
        let work = units(vec![
            ValidationStatisticsWork::SourceComplete { source_index: 0 },
            second,
        ]);
        assert!(discovery_unit(&work, 0, &|| Ok(())).is_err());
    }
    assert!(discovery_unit(&[], 0, &|| Ok(())).is_err());
    let mut work = units(vec![ValidationStatisticsWork::SourceComplete {
        source_index: 0,
    }]);
    work[0].ordinal = 1;
    assert!(discovery_unit(&work, 0, &|| Ok(())).is_err());
}

#[test]
fn final_cancellation_rejects_an_already_located_summary_unit() {
    let work = units(vec![ValidationStatisticsWork::SourceComplete {
        source_index: 0,
    }]);
    let calls = AtomicUsize::new(0);
    assert_eq!(
        discovery_unit(&work, 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == 1 {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}
