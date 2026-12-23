use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

#[test]
fn daily_brief_builder_passes_truncate_and_perturb_causal_audit() {
    let report = run_synthetic_pit_audit(3).expect("synthetic PIT audit runs cleanly");
    assert_eq!(
        report.verdict,
        PitAuditVerdict::Clean,
        "unexpected PIT failure: {:?}",
        report.checks
    );
    assert_eq!(report.cutoffs_checked.len(), 3);
    assert_eq!(report.checks.len(), 6);
    assert!(report.checks.iter().all(|c| c.passed));
}

#[test]
fn causal_auditor_catches_injected_future_leak() {
    let ds = build_synthetic_pit_dataset();
    let report = audit_causal_hash(&ds, 2, |cur, _cutoff, _as_of| {
        // Deliberate bug: peeks at the LAST bar in the dataset (future relative to cutoff!).
        let last_day = *cur.open_days.last().unwrap();
        let px = cur.bars_by_sec["000158.SZ"][&last_day].close;
        Ok(format!("leaky-{last_day}-{px:.4}"))
    })
    .unwrap();
    assert_eq!(report.verdict, PitAuditVerdict::FutureLeakDetected);
    assert!(
        report
            .checks
            .iter()
            .any(|c| c.kind == PitAuditKind::Repeat && c.passed)
    );
}

#[test]
fn causal_auditor_distinguishes_non_determinism_from_future_leak() {
    let ds = build_synthetic_pit_dataset();
    let counter = AtomicUsize::new(0);
    let report = audit_causal_hash(&ds, 1, |_cur, cutoff, _as_of| {
        let n = counter.fetch_add(1, Ordering::Relaxed);
        Ok(format!("nondet-{cutoff}-{n}"))
    })
    .unwrap();
    assert_eq!(report.verdict, PitAuditVerdict::NonDeterministic);
    assert!(
        report
            .checks
            .iter()
            .any(|c| c.kind == PitAuditKind::Repeat && !c.passed)
    );
}
