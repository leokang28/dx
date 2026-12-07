use super::*;
fn units() -> Vec<ValidationStatisticsWorkUnit> {
    (0..2)
        .flat_map(|source_index| {
            ValidationComponent::ALL
                .into_iter()
                .map(move |component| (source_index, component))
        })
        .enumerate()
        .map(
            |(ordinal, (source_index, component))| ValidationStatisticsWorkUnit {
                ordinal,
                work: ValidationStatisticsWork::Calibration {
                    source_index,
                    component,
                },
                products: vec![ordinal],
                content_hash: format!("{ordinal:064x}"),
            },
        )
        .collect()
}
#[test]
fn every_original_component_keeps_its_source_and_unit() {
    let u = units();
    for source in 0..2 {
        for (i, c) in ValidationComponent::ALL.into_iter().enumerate() {
            let selected = calibration_unit(&u, source, c, &|| Ok(())).unwrap();
            assert_eq!(selected.ordinal, source * 8 + i);
            assert_eq!(selected.content_hash, u[source * 8 + i].content_hash);
        }
    }
    assert!(calibration_unit(&u, 2, ValidationComponent::B1, &|| Ok(())).is_err());
}
#[test]
fn incomplete_duplicate_and_displaced_calibration_units_are_rejected() {
    for fault in 0..3 {
        let mut u = units();
        match fault {
            0 => {
                u.remove(7);
            }
            1 => {
                u[7].work = ValidationStatisticsWork::Calibration {
                    source_index: 0,
                    component: ValidationComponent::B1,
                }
            }
            _ => u[7].ordinal = 6,
        }
        assert_eq!(
            calibration_unit(&u, 0, ValidationComponent::B1, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}
#[test]
fn cancellation_is_checked_after_the_requested_unit_was_found() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let u = units();
    let n = AtomicUsize::new(0);
    let check = || {
        if n.fetch_add(1, Ordering::SeqCst) == 15 {
            Err(AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    assert_eq!(
        calibration_unit(&u, 0, ValidationComponent::B1, &check)
            .unwrap_err()
            .code(),
        "work_timeout"
    );
}

#[test]
fn durable_floor_does_not_absorb_the_reads_already_performed() {
    let previous = ValidationStatisticsUsage {
        source_bytes: 100,
        reference_visits: 1000,
        workspace_peak_bytes: 1,
    };
    for (floor, read, expected) in [(200, 40, 100), (200, 140, 100), (80, 40, 0)] {
        let durable = ValidationStatisticsUsage {
            source_bytes: floor,
            reference_visits: floor * 10,
            workspace_peak_bytes: 1,
        };
        let current = ValidationInputUsage {
            source_bytes: previous.source_bytes + read,
            reference_visits: previous.reference_visits + read * 10,
        };
        let additional = preparation_usage_floor(previous, durable, current).unwrap();
        assert_eq!(
            additional,
            ValidationInputUsage {
                source_bytes: expected,
                reference_visits: expected * 10
            }
        );
    }
    assert!(
        preparation_usage_floor(
            previous,
            previous,
            ValidationInputUsage {
                source_bytes: 99,
                reference_visits: 1000
            }
        )
        .is_err()
    );
}
