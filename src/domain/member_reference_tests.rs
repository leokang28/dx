use super::*;
use crate::domain::{
    market_features::{PriceContext, PriceEvidence},
    market_series::{ActivityFeature, ReturnPoint},
    member_pools::{DiscoveryMember, tests::fixture},
    policy::content_hash,
};
use uuid::Uuid;
pub(crate) fn feature(code: &str, date: NaiveDate, amount: &str, change: &str) -> SecurityFeature {
    let reference = MarketReference {
        input_unit_id: Uuid::from_u128(1),
        member_ordinal: code[..6].parse().unwrap(),
        source_content_hash: "a".repeat(64),
    };
    SecurityFeature {
        security_id: code.into(),
        session_date: date,
        source_status: "accepted".into(),
        source_error: None,
        activity: ActivityFeature {
            status: "qualified".into(),
            current_amount: Some(amount.into()),
            historical_count: 20,
            median_amount: Some(amount.into()),
            ratio: Some("1".into()),
            anomaly: false,
            history_hash: "b".repeat(64),
        },
        price_return: ReturnPoint {
            status: "qualified".into(),
            adjusted_change: Some(change.into()),
            raw_close_change: Some(change.into()),
            previous_reference: Some(reference.clone()),
            current_reference: Some(reference.clone()),
        },
        price_context: PriceContext {
            current: Some(PriceEvidence {
                date,
                raw_close: "10".into(),
                adj_factor: Some("1".into()),
                reference,
            }),
            previous_trading_day: None,
        },
        residuals: vec![],
        graph_qualified: false,
        candidate: false,
    }
}
pub(crate) fn pools(count: usize, formal: bool) -> FrozenPools {
    let mut pools = fixture().pools().unwrap();
    pools.discovery = (1..=count)
        .map(|i| DiscoveryMember {
            security_id: format!("{i:06}.SZ"),
            link_ids: vec!["a".repeat(64)],
        })
        .collect();
    if formal {
        pools.validation = pools
            .discovery
            .iter()
            .map(|m| m.security_id.clone())
            .collect();
    }
    pools
}
#[test]
fn reference_ranking_preserves_exact_amounts_ties_and_freeze_date() {
    let date = "2026-11-02".parse().unwrap();
    let pools = pools(10, true);
    let rules = MemberRules::baseline();
    let mut features = (1..=10)
        .map(|i| {
            feature(
                &format!("{i:06}.SZ"),
                date,
                "10000000000000000.0000000001",
                "0.01",
            )
        })
        .collect::<Vec<_>>();
    features[9].activity.current_amount = Some("10000000000000000.0000000002".into());
    let reference = freeze_references(&pools, date, &features, &rules).unwrap();
    assert_eq!(reference.formal.len(), 8);
    assert_eq!(reference.formal[0].security_id, "000010.SZ");
    assert_eq!(reference.formal[1].security_id, "000001.SZ");
    assert_eq!(reference.formal[7].security_id, "000007.SZ");
    assert_eq!(
        reference.formal[0].freeze_amount,
        "10000000000000000.0000000002"
    );
    assert_eq!(reference.response_kind, ReferenceKind::PriorValidated);
    features.reverse();
    assert_eq!(
        content_hash(&reference).unwrap(),
        content_hash(&freeze_references(&pools, date, &features, &rules).unwrap()).unwrap()
    );
    features[0].activity.current_amount = Some("-1".into());
    assert!(freeze_references(&pools, date, &features, &rules).is_err());
    features[0].activity.current_amount = Some("0".into());
    let zero = freeze_references(&pools, date, &features, &rules).unwrap();
    assert!(
        zero.formal_exclusions
            .iter()
            .any(|e| e.reason == "nonpositive_freeze_amount")
    );
    features[0].session_date = date.succ_opt().unwrap();
    assert!(freeze_references(&pools, date, &features, &rules).is_err());
}
#[test]
fn strength_excludes_self_and_never_shrinks_a_missing_denominator() {
    let date = "2026-11-02".parse().unwrap();
    let pools = pools(4, true);
    let rules = MemberRules::baseline();
    let mut features = (1..=4)
        .map(|i| feature(&format!("{i:06}.SZ"), date, "1000000", "0.01"))
        .collect::<Vec<_>>();
    features[0].price_return.adjusted_change = Some("0.5".into());
    let reference = freeze_references(&pools, date, &features, &rules).unwrap();
    let code = vec!["000001.SZ".into()];
    let out = relative_strength(&code, &reference, date, &features, &rules).unwrap();
    assert_eq!(out[0].denominator, 3);
    assert_eq!(out[0].peer_mean_change.as_deref(), Some("0.01"));
    assert_eq!(out[0].relative_change.as_deref(), Some("0.49"));
    features[1].price_return.adjusted_change = None;
    features[1].price_return.status = "missing_current".into();
    let missing = relative_strength(&code, &reference, date, &features, &rules).unwrap();
    assert_eq!(missing[0].status, "unknown");
    assert_eq!(missing[0].denominator, 3);
    assert_eq!(missing[0].missing_peers, vec!["000002.SZ"]);
    assert!(missing[0].relative_change.is_none());
    features[1].price_return.adjusted_change = Some("0.000000000001".into());
    features[1].price_return.status = "qualified".into();
    features[2].price_return.adjusted_change = Some("0".into());
    features[3].price_return.adjusted_change = Some("0".into());
    features[0].price_return.adjusted_change = Some("0.000000000001".into());
    let precision = relative_strength(&code, &reference, date, &features, &rules).unwrap();
    assert_eq!(precision[0].peer_mean_change.as_deref(), Some("0"));
    assert_eq!(
        precision[0].relative_change.as_deref(),
        Some("0.000000000001")
    );
}
#[test]
fn bootstrap_reference_cannot_produce_formal_relative_strength() {
    let date = "2026-11-02".parse().unwrap();
    let mut pools = pools(4, false);
    let rules = MemberRules::baseline();
    let features = (1..=4)
        .map(|i| feature(&format!("{i:06}.SZ"), date, "1000000", "0.01"))
        .collect::<Vec<_>>();
    let reference = freeze_references(&pools, date, &features, &rules).unwrap();
    assert_eq!(reference.response_kind, ReferenceKind::Bootstrap);
    assert_eq!(reference.response.len(), 4);
    let out =
        relative_strength(&["000001.SZ".into()], &reference, date, &features, &rules).unwrap();
    assert_eq!(out[0].status, "unknown");
    assert!(out[0].peer_mean_change.is_none());
    pools.validation = vec!["000001.SZ".into(), "000002.SZ".into(), "000003.SZ".into()];
    let reference = freeze_references(&pools, date, &features, &rules).unwrap();
    let out =
        relative_strength(&["000004.SZ".into()], &reference, date, &features, &rules).unwrap();
    assert_eq!(out[0].denominator, 3);
    assert_eq!(out[0].status, "unknown");
    assert!(
        out[0]
            .reasons
            .contains(&"formal_reference_pool_insufficient".into())
    );
}
