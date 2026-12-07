use super::*;
use crate::domain::validation_rules::ValidationRules;
use chrono::TimeDelta;

fn initial() -> ValidationStatisticsUsage {
    ValidationStatisticsUsage {
        source_bytes: 17,
        reference_visits: 19,
        workspace_peak_bytes: 65536,
    }
}
fn start() -> DateTime<Utc> {
    "2026-12-01T01:00:00Z".parse().unwrap()
}
fn receipt(ordinal: usize) -> ValidationStatisticsReceipt {
    ValidationStatisticsReceipt {
        ordinal,
        unit_hash: "a".repeat(64),
        result_hash: "b".repeat(64),
        generation: 1,
        committed_at: start() + TimeDelta::seconds(ordinal as i64),
        usage: initial(),
    }
}
fn verify(rows: &[ValidationStatisticsReceipt]) -> Result<()> {
    verify_prefix(
        rows,
        initial(),
        3,
        1,
        2,
        start(),
        start() + TimeDelta::seconds(10),
        &|| Ok(()),
    )
}
#[test]
fn empty_and_partial_prefix_preserve_original_generation_clock_and_counters() {
    verify(&[]).unwrap();
    let mut rows = vec![receipt(0), receipt(1)];
    rows[1].generation = 2;
    rows[1].usage.source_bytes += 7;
    verify(&rows).unwrap();
    assert_eq!(rows[0].usage, initial());
    assert_eq!(rows[0].committed_at, start());
    rows.push(receipt(2));
    assert_eq!(verify(&rows).unwrap_err().code(), "context_conflict");
}
#[test]
fn receipt_order_owner_generation_and_original_clocks_cannot_move_backwards() {
    for case in 0..6 {
        let mut rows = vec![receipt(0), receipt(1)];
        match case {
            0 => rows[1].ordinal = 2,
            1 => rows[1].ordinal = 0,
            2 => rows[0].generation = 0,
            3 => rows[1].generation = 3,
            4 => rows[1].committed_at = start() - TimeDelta::seconds(1),
            5 => rows[1].committed_at = start() + TimeDelta::seconds(11),
            _ => unreachable!(),
        }
        assert_eq!(
            verify(&rows).unwrap_err().code(),
            "context_conflict",
            "case{case}"
        );
    }
}
#[test]
fn cumulative_budget_accepts_exact_limits_and_rejects_reset_or_overflow() {
    let rules = ValidationRules::baseline();
    let mut row = receipt(0);
    row.usage = ValidationStatisticsUsage {
        source_bytes: rules.maximum_source_bytes,
        reference_visits: rules.maximum_visits,
        workspace_peak_bytes: rules.maximum_frozen_bytes,
    };
    verify(std::slice::from_ref(&row)).unwrap();
    for case in 0..7 {
        let mut row = receipt(0);
        match case {
            0 => row.usage.source_bytes = 16,
            1 => row.usage.reference_visits = 18,
            2 => row.usage.workspace_peak_bytes = 65535,
            3 => row.usage.source_bytes = rules.maximum_source_bytes + 1,
            4 => row.usage.reference_visits = rules.maximum_visits + 1,
            5 => row.usage.workspace_peak_bytes = rules.maximum_frozen_bytes + 1,
            6 => row.usage.workspace_peak_bytes = 0,
            _ => unreachable!(),
        }
        assert!(verify(&[row]).is_err(), "case{case}");
    }
}
#[test]
fn original_plan_bounds_and_hashes_are_not_inferred_from_receipt_presence() {
    let row = receipt(0);
    assert!(verify_prefix(&[row], initial(), 0, 1, 2, start(), start(), &|| Ok(())).is_err());
    assert!(verify_prefix(&[], initial(), 1, 2, 1, start(), start(), &|| Ok(())).is_err());
    assert!(
        verify_prefix(
            &[],
            initial(),
            1,
            1,
            1,
            start(),
            start() - TimeDelta::seconds(1),
            &|| Ok(())
        )
        .is_err()
    );
    for value in ["a".repeat(63), "G".repeat(64), "á".repeat(32)] {
        let mut row = receipt(0);
        row.result_hash = value;
        assert!(verify(&[row]).is_err());
    }
}
#[test]
fn cancellation_at_last_boundary_rejects_empty_or_nonempty_recovery() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    for rows in [vec![], vec![receipt(0), receipt(1)]] {
        let n = AtomicUsize::new(0);
        let check = || {
            if n.fetch_add(1, Ordering::Relaxed) == rows.len() {
                Err(crate::domain::error::DomainError::new("cancelled", "test", "cancelled").into())
            } else {
                Ok(())
            }
        };
        assert_eq!(
            verify_prefix(
                &rows,
                initial(),
                3,
                1,
                2,
                start(),
                start() + TimeDelta::seconds(10),
                &check
            )
            .unwrap_err()
            .code(),
            "cancelled"
        );
        assert!(rows.iter().enumerate().all(|(i, r)| i == r.ordinal));
    }
}

#[test]
fn retries_merge_each_durable_counter_before_charging_new_work() {
    let previous = ValidationStatisticsUsage {
        source_bytes: 100,
        reference_visits: 900,
        workspace_peak_bytes: 8000,
    };
    let durable = ValidationStatisticsUsage {
        source_bytes: 800,
        reference_visits: 200,
        workspace_peak_bytes: 9000,
    };
    let next = previous
        .merge(durable)
        .unwrap()
        .charge(17, 19, 3000)
        .unwrap();
    assert_eq!(
        next,
        ValidationStatisticsUsage {
            source_bytes: 817,
            reference_visits: 919,
            workspace_peak_bytes: 9000
        }
    );
    let next = next.charge(0, 1, 10000).unwrap();
    assert_eq!(next.workspace_peak_bytes, 10000);
    assert_eq!(next.reference_visits, 920);
}

#[test]
fn write_accounting_keeps_exact_global_limits_and_rejects_overflow() {
    let rules = ValidationRules::baseline();
    let prior = ValidationStatisticsUsage {
        source_bytes: rules.maximum_source_bytes - 17,
        reference_visits: rules.maximum_visits - 19,
        workspace_peak_bytes: rules.maximum_frozen_bytes - 1,
    };
    let limit = prior.charge(17, 19, rules.maximum_frozen_bytes).unwrap();
    assert_eq!(limit.source_bytes, rules.maximum_source_bytes);
    assert_eq!(limit.reference_visits, rules.maximum_visits);
    for (bytes, visits, space) in [
        (1, 0, 1),
        (0, 1, 1),
        (0, 0, rules.maximum_frozen_bytes + 1),
        (usize::MAX, 0, 1),
        (0, usize::MAX, 1),
    ] {
        assert_eq!(
            limit.charge(bytes, visits, space).unwrap_err().code(),
            "capacity_exceeded"
        );
    }
    assert!(
        prior
            .merge(ValidationStatisticsUsage {
                source_bytes: 0,
                reference_visits: 0,
                workspace_peak_bytes: 0
            })
            .is_err()
    );
}

fn marker(at: i64, extra: usize) -> ValidationPublicationCost {
    ValidationPublicationCost {
        usage: ValidationStatisticsUsage {
            source_bytes: initial().source_bytes + extra,
            reference_visits: initial().reference_visits + extra,
            workspace_peak_bytes: initial().workspace_peak_bytes + extra,
        },
        generation: 1,
        recorded_at: start() + TimeDelta::seconds(at),
    }
}
fn publication(
    rows: &[ValidationStatisticsReceipt],
    markers: &[ValidationPublicationCost],
) -> Result<ValidationStatisticsUsage> {
    publication_usage(
        rows,
        markers,
        initial(),
        1,
        2,
        start(),
        start() + TimeDelta::seconds(10),
        0,
        &|| Ok(()),
    )
}

#[test]
fn source_and_scan_costs_survive_without_a_new_work_receipt() {
    let points = [marker(1, 7), marker(2, 11)];
    assert_eq!(publication(&[], &points).unwrap(), points[1].usage);
    let reg = ValidationStatisticsRegistration {
        protocol_id: Uuid::nil(),
        content: String::new(),
        content_hash: "a".repeat(64),
        plan_hash: "b".repeat(64),
        registered_at: start(),
        recorded_at: start(),
        read_at: start() + chrono::Duration::seconds(20),
        generation: 1,
        sources: 1,
        units: 3,
        initial_usage: initial(),
        durable_usage: publication(&[receipt(0)], &points).unwrap(),
        receipts: vec![receipt(0)],
        source_bytes: 0,
        visits: 0,
    };
    assert_eq!(reg.durable_usage(), points[1].usage);
    assert_eq!(reg.initial_usage(), initial());
    assert_eq!(reg.receipts().len(), 1, "no invented work receipt");
    assert_eq!(
        reg.receipts()[0].usage(),
        initial(),
        "old receipt remains immutable"
    );
}

#[test]
fn publication_costs_interleave_original_receipts_and_keep_exact_global_limits() {
    let mut rows = vec![receipt(0), receipt(1)];
    rows[1].committed_at = start() + TimeDelta::seconds(3);
    rows[1].usage = marker(3, 9).usage;
    let mut last = marker(4, 12);
    last.generation = 2;
    let rules = ValidationRules::baseline();
    last.usage = ValidationStatisticsUsage {
        source_bytes: rules.maximum_source_bytes,
        reference_visits: rules.maximum_visits,
        workspace_peak_bytes: rules.maximum_frozen_bytes,
    };
    // Storage order of the two marker tables is immaterial; only original clocks matter.
    assert_eq!(
        publication(&rows, &[last, marker(1, 7)]).unwrap(),
        last.usage
    );
    last.usage.source_bytes += 1;
    assert_eq!(
        publication(&rows, &[last]).unwrap_err().code(),
        "capacity_exceeded"
    );
}

#[test]
fn publication_ledger_rejects_resets_between_markers_and_receipts() {
    for field in 0..3 {
        let first = marker(1, 10);
        let mut later = receipt(1);
        later.committed_at = start() + TimeDelta::seconds(2);
        later.usage = first.usage;
        match field {
            0 => later.usage.source_bytes -= 1,
            1 => later.usage.reference_visits -= 1,
            _ => later.usage.workspace_peak_bytes -= 1,
        }
        assert_eq!(
            publication(&[receipt(0), later], &[first])
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    for case in 0..5 {
        let mut point = marker(1, 1);
        match case {
            0 => point.recorded_at = start() - TimeDelta::seconds(1),
            1 => point.recorded_at = start() + TimeDelta::seconds(11),
            2 => point.generation = 0,
            3 => point.generation = 3,
            _ => point.usage.source_bytes = 0,
        }
        assert_eq!(
            publication(&[], &[point]).unwrap_err().code(),
            "context_conflict"
        );
    }
    assert!(publication(&[], &[marker(1, 0); 33]).is_err());
}

#[test]
fn equal_publication_clocks_require_comparable_counters_without_invented_order() {
    let lower = marker(1, 2);
    let upper = marker(1, 3);
    assert_eq!(publication(&[], &[upper, lower]).unwrap(), upper.usage);
    let mut crossed = upper;
    crossed.usage.reference_visits = lower.usage.reference_visits - 1;
    assert!(publication(&[], &[lower, crossed]).is_err());
    let mut next = marker(2, 4);
    next.generation = 1;
    let mut previous = upper;
    previous.generation = 2;
    assert!(publication(&[], &[previous, next]).is_err());
}

#[test]
fn publication_usage_admits_space_before_allocation_and_honors_final_cancellation() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let markers = [marker(1, 3)];
    let call = |reserved, check: RegistrationSourceCheck<'_>| {
        publication_usage(
            &[],
            &markers,
            initial(),
            1,
            2,
            start(),
            start() + TimeDelta::seconds(10),
            reserved,
            check,
        )
    };
    assert_eq!(
        call(ValidationRules::baseline().maximum_frozen_bytes, &|| Ok(()))
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
    let calls = AtomicUsize::new(0);
    call(0, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        call(0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == last {
                Err(super::super::error::AppError::WorkTimeout)
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .code(),
        "work_timeout"
    );
}
