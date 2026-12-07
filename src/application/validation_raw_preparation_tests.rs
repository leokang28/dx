use super::*;
fn units() -> Vec<ValidationStatisticsWorkUnit> {
    let mut result = Vec::new();
    for source_index in 0..2 {
        for component in ValidationComponent::ALL {
            for work in [
                ValidationStatisticsWork::SourceRawDiagnostics {
                    source_index,
                    component,
                },
                ValidationStatisticsWork::Calibration {
                    source_index,
                    component,
                },
            ] {
                let ordinal = result.len();
                result.push(ValidationStatisticsWorkUnit {
                    ordinal,
                    work,
                    products: vec![ordinal],
                    content_hash: format!("{ordinal:064x}"),
                });
            }
        }
    }
    result
}

#[test]
fn every_original_component_keeps_its_source_and_unit() {
    let u = units();
    for source in 0..2 {
        for (i, c) in ValidationComponent::ALL.into_iter().enumerate() {
            let selected = raw_unit(&u, source, c, &|| Ok(())).unwrap();
            assert_eq!(selected.ordinal, source * 16 + i * 2);
            assert_eq!(selected.content_hash, u[source * 16 + i * 2].content_hash);
        }
    }
    assert!(raw_unit(&u, 2, ValidationComponent::B1, &|| Ok(())).is_err());
}
#[test]
fn incomplete_duplicate_and_displaced_raw_units_are_rejected() {
    for fault in 0..3 {
        let mut u = units();
        match fault {
            0 => {
                u.remove(14);
            }
            1 => {
                u[14].work = ValidationStatisticsWork::SourceRawDiagnostics {
                    source_index: 0,
                    component: ValidationComponent::B1,
                }
            }
            _ => u[15].ordinal = 14,
        }
        assert_eq!(
            raw_unit(&u, 0, ValidationComponent::B1, &|| Ok(()))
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
        if n.fetch_add(1, Ordering::SeqCst) == 31 {
            Err(AppError::WorkTimeout)
        } else {
            Ok(())
        }
    };
    assert_eq!(
        raw_unit(&u, 0, ValidationComponent::B1, &check)
            .unwrap_err()
            .code(),
        "work_timeout"
    );
}
