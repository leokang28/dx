//! Private projection tests; actual publications are exercised by existing PostgreSQL consumers.
use super::*;
use crate::domain::{
    market_features::SecurityFeature, time::Mode, validation_release::ValidationStratification,
};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

fn bounds() -> ValidationStrataBoundaries {
    ValidationStrataBoundaries::new(&ValidationStratification {
        market_return_5_boundaries: ["-0.02".into(), "0.02".into()],
        member_mean_amount_cny_boundaries: ["10".into(), "100".into()],
    })
    .unwrap()
}
fn input() -> ComparisonPriceCandidate {
    ComparisonPriceCandidate {
        sample_id: "a".repeat(64),
        snapshot_id: "b".repeat(64),
        population_member: false,
        members: (1..=4).map(|n| format!("TEST.{n:06}.SZ")).collect(),
    }
}
fn feature(code: &str, amount: Option<&str>) -> SecurityFeature {
    serde_json::from_value(json!({
        "security_id":code, "session_date":"2026-12-01", "source_status":"accepted", "source_error":null,
        "activity":{"status":"insufficient_history", "current_amount":amount, "historical_count":0,
            "median_amount":null,"ratio":null,"anomaly":false,"history_hash":"synthetic"},
        "price_return":{"status":"missing_previous", "adjusted_change":null, "raw_close_change":null,
            "previous_reference":null,"current_reference":null},
        "price_context":{"current":null,"previous_trading_day":null}, "residuals":[],
        "graph_qualified":false,"candidate":false
    })).unwrap()
}

#[test]
fn original_amounts_use_all_members_and_ignore_graph_or_history_qualification() {
    let input = input();
    let features: Vec<_> = (1..=4)
        .map(|n| feature(&format!("{n:06}.SZ"), Some("10")))
        .collect();
    let value = candidate(
        &input,
        Some(&features),
        Provenance::Synthetic,
        &bounds(),
        &mut 0,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(value.liquidity.band, ValidationStratumBand::Middle);
    assert_eq!(value.liquidity.exact_total_cny.as_deref(), Some("40"));
    assert_eq!(value.liquidity.expected_members, 4);
    assert!(
        !value.population_member,
        "outside population observations remain descriptive facts"
    );
    assert!(value.missing_members.is_empty());
    assert_eq!(value.members_hash, content_hash(&input.members).unwrap());
}

#[test]
fn missing_rejected_and_absent_amounts_keep_every_original_gap() {
    let input = input();
    let mut rejected = feature("000003.SZ", Some("900"));
    rejected.source_status = "source_error".into();
    rejected.source_error = Some(crate::domain::error::DomainError::new(
        "synthetic_error",
        "source",
        "original reason",
    ));
    let features = [
        feature("000001.SZ", Some("1000")),
        feature("000002.SZ", None),
        rejected,
    ];
    let value = candidate(
        &input,
        Some(&features),
        Provenance::Synthetic,
        &bounds(),
        &mut 0,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(value.liquidity.band, ValidationStratumBand::Unknown);
    assert_eq!(
        (
            value.liquidity.expected_members,
            value.liquidity.observed_members
        ),
        (4, 1)
    );
    assert_eq!(value.liquidity.exact_total_cny, None);
    assert_eq!(
        value
            .missing_members
            .iter()
            .map(|g| g.reason.as_str())
            .collect::<Vec<_>>(),
        [
            "original_member_amount_missing",
            "original_member_source_rejected",
            "original_member_feature_missing"
        ]
    );
    assert_eq!(
        value.missing_members[1].source_error,
        features[2].source_error
    );
    assert_eq!(
        value.missing_members[1].source_status.as_deref(),
        Some("source_error")
    );
    let missing = candidate(
        &input,
        None,
        Provenance::Synthetic,
        &bounds(),
        &mut 0,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(missing.missing_members.len(), 4);
    assert_eq!(missing.liquidity.observed_members, 0);
}

#[test]
fn namespace_order_capacity_and_cancellation_cannot_produce_partial_candidates() {
    let input = input();
    let used = 1 + input.members.len() + 1;
    let max = ValidationRules::baseline().maximum_visits;
    let mut visits = max - used;
    candidate(
        &input,
        None,
        Provenance::Synthetic,
        &bounds(),
        &mut visits,
        &|| Ok(()),
    )
    .unwrap();
    assert_eq!(visits, max);
    assert_eq!(
        candidate(
            &input,
            None,
            Provenance::Synthetic,
            &bounds(),
            &mut (max - used + 1),
            &|| Ok(())
        )
        .unwrap_err()
        .code(),
        "capacity_exceeded"
    );
    assert!(
        candidate(
            &input,
            None,
            Provenance::Synthetic,
            &bounds(),
            &mut { usize::MAX },
            &|| Ok(())
        )
        .is_err()
    );
    for stop in 0..used {
        let calls = AtomicUsize::new(0);
        assert_eq!(
            candidate(
                &input,
                None,
                Provenance::Synthetic,
                &bounds(),
                &mut 0,
                &|| {
                    if calls.fetch_add(1, Ordering::SeqCst) == stop {
                        Err(super::super::error::AppError::WorkTimeout)
                    } else {
                        Ok(())
                    }
                }
            )
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
    for case in 0..3 {
        let mut bad = input.clone();
        match case {
            0 => bad.members[0] = "000001.SZ".into(),
            1 => bad.members.swap(0, 1),
            _ => bad.members[1] = bad.members[0].clone(),
        }
        assert!(
            candidate(
                &bad,
                None,
                Provenance::Synthetic,
                &bounds(),
                &mut 0,
                &|| Ok(())
            )
            .is_err()
        );
    }
}

#[test]
fn historical_declarations_alone_never_supply_a_current_classification() {
    use crate::domain::time::TimeEvidence;
    let at = "2026-12-01T07:00:00Z".parse().unwrap();
    let missing = ResearchCapabilityEvidence::Missing {
        reason: "original history not supplied".into(),
    };
    let available = ResearchCapabilityEvidence::Available {
        source_ref_hash: "a".repeat(64),
        rule_hash: "b".repeat(64),
        known_at: TimeEvidence::Unverified {
            at,
            reason: "original clock".into(),
        },
        received_at: at,
        limitations: vec!["no readable historical classification body".into()],
    };
    for capability in [None, Some(&missing), Some(&available)] {
        let result = historical(capability, false);
        assert_eq!(result.band, ValidationStratumBand::Unknown);
        assert_eq!(result.status, "unsupported");
        assert_eq!(result.original_capability.as_ref(), capability);
    }
    assert_eq!(
        historical(None, true).reason,
        "original_historical_regime_body_unavailable"
    );
}

#[test]
fn material_binding_requires_full_original_context_day_family_and_population() {
    let at = "2026-12-01T07:00:00Z".parse().unwrap();
    let original: ResearchReadContext = serde_json::from_value(json!({
        "job_id":uuid::Uuid::from_u128(1), "read_as_of":at, "registered_at":at,
        "build_fingerprint":"a", "business_hash":"b", "preparation_hash":"c", "source_index_hash":"d",
        "rule_version":"synthetic", "rule_hash":"e", "target_hash":"f", "partitions_hash":"g",
        "through_batches":1,"result_hash":"h","view_hash":"i"
    })).unwrap();
    let day = ComparisonFeatureDayReceipt {
        ordinal: 0,
        candidate_day_hash: "day".into(),
        context: ComparisonFeatureContext {
            trigger_at: at,
            mode: Mode::Exploratory,
            provenance: Provenance::Synthetic,
        },
        candidates: 1,
        source_material_hashes: std::collections::BTreeMap::from([
            (ComparisonMaterialKind::Price, "price".into()),
            (ComparisonMaterialKind::Market, "market".into()),
        ]),
        content_hash: "receipt".into(),
    };
    for kind in [
        ComparisonMaterialKind::Price,
        ComparisonMaterialKind::Market,
    ] {
        for case in 0..9 {
            let mut ctx = original.clone();
            let mut receipt = day.clone();
            let mut candidates = vec![input()];
            let mut hash = day.source_material_hashes[&kind].clone();
            match case {
                1 => ctx.read_as_of += chrono::Duration::microseconds(1),
                2 => receipt.ordinal += 1,
                3 => receipt.candidate_day_hash.push('x'),
                4 => receipt.context.trigger_at += chrono::Duration::microseconds(1),
                5 => receipt.context.mode = Mode::StrictLive,
                6 => receipt.context.provenance = Provenance::Source,
                7 => {
                    candidates.clear();
                }
                8 => hash.push('x'),
                _ => {}
            }
            let actual = Material {
                original: &ctx,
                ordinal: receipt.ordinal,
                day_hash: &receipt.candidate_day_hash,
                context: &receipt.context,
                candidates: &candidates,
                hash: &hash,
            };
            assert_eq!(
                check_material(&original, &day, kind, &actual).is_ok(),
                case == 0,
                "{kind:?}/{case}"
            );
        }
    }
}
