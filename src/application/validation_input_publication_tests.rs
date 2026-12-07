use super::*;
use crate::application::error::AppError;
use std::sync::atomic::{AtomicUsize, Ordering};

fn units(
    work: impl IntoIterator<Item = ValidationStatisticsWork>,
) -> Vec<ValidationStatisticsWorkUnit> {
    work.into_iter()
        .enumerate()
        .map(|(ordinal, work)| ValidationStatisticsWorkUnit {
            ordinal,
            work,
            products: vec![],
            content_hash: format!("{ordinal:064x}"),
        })
        .collect()
}
fn page(source: usize, ordinal: usize, samples: usize) -> ValidationStatisticsWork {
    ValidationStatisticsWork::EvaluationPage {
        source_index: source,
        page_ordinal: ordinal,
        first_sample: ordinal * 128,
        samples,
    }
}
fn two_pages() -> Vec<ValidationStatisticsWorkUnit> {
    units([
        ValidationStatisticsWork::OriginalDay {
            source_index: 0,
            day_ordinal: 0,
            candidates: 132,
        },
        page(0, 0, 128),
        page(0, 1, 4),
        ValidationStatisticsWork::SourceComplete { source_index: 0 },
        page(1, 0, 6),
        ValidationStatisticsWork::CompleteDependencies,
    ])
}

#[test]
fn page_binding_keeps_actual_unit_offset_and_all_other_source_work() {
    let all = two_pages();
    for (source, rows, coordinate, unit) in [
        (0, 132, (0, 0, 128), 1),
        (0, 132, (1, 128, 4), 2),
        (1, 6, (0, 0, 6), 4),
    ] {
        let actual = evaluation_units(&all, source, rows, Some(coordinate), &|| Ok(()))
            .unwrap()
            .unwrap();
        assert_eq!(actual.ordinal, unit);
        assert_eq!(actual.content_hash, format!("{unit:064x}"));
    }
    assert_eq!(all.len(), 6);
}

#[test]
fn zero_scan_accepts_no_page_but_never_creates_a_page_or_source_completion_receipt() {
    let all = units([
        ValidationStatisticsWork::OriginalDay {
            source_index: 0,
            day_ordinal: 0,
            candidates: 0,
        },
        ValidationStatisticsWork::SourceComplete { source_index: 0 },
        page(1, 0, 6),
    ]);
    assert!(
        evaluation_units(&all, 0, 0, None, &|| Ok(()))
            .unwrap()
            .is_none()
    );
    assert!(evaluation_units(&all, 0, 0, Some((0, 0, 0)), &|| Ok(())).is_err());
    assert!(evaluation_units(&units([page(0, 0, 0)]), 0, 0, None, &|| Ok(())).is_err());
}

#[test]
fn wrong_source_page_span_and_final_remainder_cannot_select_another_unit() {
    let all = two_pages();
    for (source, rows, wanted) in [
        (0, 132, (0, 1, 128)),
        (0, 132, (1, 128, 3)),
        (0, 132, (2, 256, 4)),
        (1, 6, (1, 128, 4)),
        (2, 132, (0, 0, 128)),
        (0, 131, (1, 128, 3)),
    ] {
        assert_eq!(
            evaluation_units(&all, source, rows, Some(wanted), &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}

#[test]
fn complete_original_page_inventory_rejects_missing_duplicate_order_or_extra_page() {
    for fault in 0..5 {
        let mut all = two_pages();
        match fault {
            0 => all[2].work = ValidationStatisticsWork::SourceComplete { source_index: 0 },
            1 => all[2].work = page(0, 0, 128),
            2 => all[1].work = page(0, 1, 4),
            3 => all[3].work = page(0, 2, 1),
            _ => all[2].ordinal = 99,
        }
        assert!(evaluation_units(&all, 0, 132, None, &|| Ok(())).is_err());
        assert!(evaluation_units(&all, 0, 132, Some((0, 0, 128)), &|| Ok(())).is_err());
    }
}

#[test]
fn complete_full_capacity_pages_preserve_the_last_original_coordinate() {
    let all = units((0..512).map(|n| page(15, n, 128)));
    let last = evaluation_units(&all, 15, 65536, Some((511, 65408, 128)), &|| Ok(()))
        .unwrap()
        .unwrap();
    assert_eq!(last.ordinal, 511);
    assert!(evaluation_units(&all, 16, 65536, None, &|| Ok(())).is_err());
    assert!(evaluation_units(&all, 15, 65537, None, &|| Ok(())).is_err());
}

#[test]
fn last_cancellation_returns_no_selected_page_and_preserves_the_original_plan() {
    let all = two_pages();
    let original = serde_json::to_vec(&all).unwrap();
    let calls = AtomicUsize::new(0);
    assert_eq!(
        evaluation_units(&all, 0, 132, Some((1, 128, 4)), &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == all.len() {
                Err(AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    assert_eq!(serde_json::to_vec(&all).unwrap(), original);
    assert_eq!(
        evaluation_units(&all, 0, 132, Some((1, 128, 4)), &|| Ok(()))
            .unwrap()
            .unwrap()
            .ordinal,
        2
    );
}
