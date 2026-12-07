use super::*;
use crate::domain::{
    member_pools::tests::calendar,
    member_reference::{
        freeze_references,
        tests::{feature, pools},
    },
    member_window::MemberSeries,
    policy::content_hash,
};
pub(crate) fn fixture() -> (FrozenPools, FrozenReferences, MemberWindow) {
    let freeze: NaiveDate = "2026-11-02".parse().unwrap();
    let evaluation = "2026-11-30".parse().unwrap();
    let mut pools = pools(7, true);
    pools.validation.truncate(4);
    let features = (1..=7)
        .map(|i| feature(&format!("{i:06}.SZ"), freeze, "1000000", "0.01"))
        .collect::<Vec<_>>();
    let references =
        freeze_references(&pools, freeze, &features, &MemberRules::baseline()).unwrap();
    let dates = calendar()
        .trading_days()
        .unwrap()
        .into_iter()
        .filter(|d| *d > freeze)
        .take(20)
        .collect::<Vec<_>>();
    let series = (1..=7)
        .map(|i| {
            let code = format!("{i:06}.SZ");
            let values = (0..20)
                .map(|t| {
                    let x = ((t * 17) % 23) as f64 / 1000. - 0.011;
                    let v = match i {
                        5 => -x,
                        6 => 0.001,
                        7 => {
                            if t % 2 == 0 {
                                0.001
                            } else {
                                -0.001
                            }
                        }
                        _ => x,
                    };
                    Some(n::store(v).unwrap())
                })
                .collect();
            (
                code.clone(),
                MemberSeries {
                    security_id: code,
                    residuals: values,
                    missing_dates: vec![],
                    source_feature_hash: Some("a".repeat(64)),
                },
            )
        })
        .collect();
    (
        pools,
        references,
        MemberWindow {
            status: WindowStatus::Ready,
            reasons: vec![],
            freeze_date: freeze,
            evaluation_date: evaluation,
            dates,
            ended_sessions: 20,
            residual_contract_hash: "a".repeat(64),
            return_policy_hash: "b".repeat(64),
            calendar_hash: "c".repeat(64),
            series,
        },
    )
}
#[test]
fn full_window_distinguishes_positive_negative_constant_and_self_exclusion() {
    let (pools, references, window) = fixture();
    let rules = MemberRules::baseline();
    let prepared = prepare_responses(&pools, &references, &window, &rules).unwrap();
    let out = &prepared.observations;
    assert_eq!(out[0].correlation.as_deref(), Some("1"));
    assert_eq!(out[0].peers.len(), 3);
    assert!(!out[0].peers.contains(&out[0].security_id));
    assert_eq!(out[4].correlation.as_deref(), Some("-1"));
    assert_eq!(out[4].complete_observations, 20);
    assert_eq!(out[5].status, "constant_series");
    assert!(out[5].correlation.is_none());
    assert_eq!(
        content_hash(out).unwrap(),
        content_hash(
            &prepare_responses(&pools, &references, &window, &rules)
                .unwrap()
                .observations
        )
        .unwrap()
    );
    let mut shock = window.clone();
    shock.series.get_mut("000001.SZ").unwrap().residuals =
        window.series["000005.SZ"].residuals.clone();
    let changed = prepare_responses(&pools, &references, &shock, &rules).unwrap();
    assert_eq!(changed.observations[0].correlation.as_deref(), Some("-1"));
    assert_eq!(changed.observations[0].peers, out[0].peers);
}
#[test]
fn missing_frozen_peers_invalidate_whole_window_without_replacement() {
    let (pools, references, mut window) = fixture();
    let rules = MemberRules::baseline();
    window.series.get_mut("000002.SZ").unwrap().residuals[0] = None;
    let out = prepare_responses(&pools, &references, &window, &rules).unwrap();
    assert!(out.observations.iter().all(|r| r.status == "incomplete"));
    assert!(out.eligible.is_empty());
    assert_eq!(out.observations[0].complete_observations, 19);
    assert_eq!(
        out.observations[0].peers,
        vec!["000002.SZ", "000003.SZ", "000004.SZ"]
    );
    assert_eq!(
        out.observations[0].gaps[0].missing_dates,
        vec![window.dates[0]]
    );
}
#[test]
fn bootstrap_keeps_its_label_and_immature_windows_never_compute_correlations() {
    let (mut pools, _, mut window) = fixture();
    pools.discovery.truncate(4);
    pools.validation.clear();
    let rules = MemberRules::baseline();
    let features = (1..=4)
        .map(|i| feature(&format!("{i:06}.SZ"), window.freeze_date, "1000000", "0.01"))
        .collect::<Vec<_>>();
    let references = freeze_references(&pools, window.freeze_date, &features, &rules).unwrap();
    let out = prepare_responses(&pools, &references, &window, &rules).unwrap();
    assert!(
        out.observations
            .iter()
            .all(|r| r.reference_kind == ReferenceKind::Bootstrap
                && r.correlation.as_deref() == Some("1"))
    );
    window.status = WindowStatus::WaitingWindow;
    window.dates.pop();
    for s in window.series.values_mut() {
        s.residuals.pop();
    }
    let out = prepare_responses(&pools, &references, &window, &rules).unwrap();
    assert!(out.eligible.is_empty());
    assert!(
        out.observations
            .iter()
            .all(|r| r.status == "waiting_window" && r.correlation.is_none())
    );
}
