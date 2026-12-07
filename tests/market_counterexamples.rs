//! Synthetic counterexamples are not source-capability evidence.
use dx::domain::{
    market_features::features,
    market_graph::graph,
    market_rules::{MarketCapabilities, MarketRules, ReturnPolicy},
    market_series::{AlignedMarket, MarketObservation, MarketReference},
    policy::content_hash,
};
use std::collections::BTreeMap;
fn input(style: bool) -> AlignedMarket {
    let from: chrono::NaiveDate = "2026-07-20".parse().unwrap();
    let dates = (0..81)
        .map(|i| from + chrono::Duration::days(i))
        .collect::<Vec<_>>();
    let securities = (0..121).map(|i| format!("{i:06}.SZ")).collect::<Vec<_>>();
    let mut rng = 731u64;
    let points = securities
        .iter()
        .enumerate()
        .map(|(i, code)| {
            let mut price = 10.0;
            dates
                .iter()
                .enumerate()
                .map(|(t, &date)| {
                    rng = rng.wrapping_mul(6364136223846793005).wrapping_add(1);
                    let noise = ((rng >> 32) as f64 / u32::MAX as f64 - 0.5) * 0.0004;
                    let common = ((t as f64) * 0.7).sin() * 0.002;
                    let style_shock = if style && t >= 76 {
                        if i < 25 {
                            0.012
                        } else if i < 50 {
                            -0.012
                        } else {
                            0.0
                        }
                    } else {
                        0.0
                    };
                    price *= 1.0 + common + noise + style_shock;
                    Some(MarketObservation {
                        security_id: code.clone(),
                        date,
                        close: format!("{price:.10}"),
                        amount: "2000000".into(),
                        adj_factor: Some("1".into()),
                        reference: MarketReference {
                            input_unit_id: uuid::Uuid::nil(),
                            member_ordinal: t * 121 + i,
                            source_content_hash: "a".repeat(64),
                        },
                    })
                })
                .collect()
        })
        .collect();
    AlignedMarket {
        dates,
        securities,
        points,
        roster_counts: vec![121; 81],
        rejections: BTreeMap::new(),
        complete_market_scope: true,
    }
}
#[test]
fn independent_bounded_noise_does_not_become_synchronous_evidence() {
    let rules = MarketRules::baseline();
    let input = input(false);
    let out = features(&input, &rules, &ReturnPolicy::source_verified().unwrap()).unwrap();
    assert!(
        out.features
            .iter()
            .all(|s| s.price_return.status == "qualified")
    );
    assert!(out.features.iter().all(|s| !s.candidate));
    let g = graph(&out, &rules, input.dates[80], || false).unwrap();
    assert_eq!(
        g.null.status,
        "complete",
        "null={:?}; point={:?}",
        g.null,
        out.features[0].residuals.last()
    );
    assert_eq!(g.null.completed, 999);
    assert!(g.edges.is_empty());
    assert!(g.groups.is_empty());
    assert!(g.null.maxima.iter().all(|v| v == "0"));
}
#[test]
fn shared_style_can_form_residual_groups_but_never_acquires_missing_style_control() {
    let mut rules = MarketRules::baseline();
    rules.null_replicates = 19;
    let input = input(true);
    let out = features(&input, &rules, &ReturnPolicy::source_verified().unwrap()).unwrap();
    let g = graph(&out, &rules, input.dates[80], || false).unwrap();
    assert!(
        g.candidate_count >= 25,
        "graph={:?}; point={:?}",
        g,
        out.features[0].residuals.last()
    );
    assert!(!g.groups.is_empty());
    assert!(g.groups.iter().all(|g| g.name.is_none()));
    assert_eq!(out.factor_level, "market_only");
    let caps = MarketCapabilities::observed_daily(true);
    assert!(caps.limitations.iter().any(|s| s.contains("style")));
    let again = graph(&out, &rules, input.dates[80], || false).unwrap();
    assert_eq!(content_hash(&g).unwrap(), content_hash(&again).unwrap());
}
