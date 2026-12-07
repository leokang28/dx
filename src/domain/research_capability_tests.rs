//! Synthetic capability indexes only: these hashes do not prove real source capabilities.
use super::*;
use crate::domain::research_request::ResearchComparison;
use chrono::Duration;

const SEED: &str = "fedcba9876543210";

fn fixture(count: usize) -> Vec<ResearchCapabilityDay> {
    let start: DateTime<Utc> = "2026-10-08T08:00:00Z".parse().unwrap();
    (0..count)
        .map(|index| {
            let as_of = start + Duration::days(index as i64);
            ResearchCapabilityDay {
                source_day_hash: content_hash(&("synthetic-source-day", index)).unwrap(),
                as_of,
                mode: Mode::Exploratory,
                provenance: Provenance::Synthetic,
                families: ResearchFeatureFamily::ALL
                    .into_iter()
                    .map(|family| {
                        (
                            family,
                            ResearchCapabilityEvidence::Available {
                                source_ref_hash: content_hash(&(
                                    "synthetic-reference-set",
                                    index,
                                    family,
                                ))
                                .unwrap(),
                                rule_hash: content_hash(&("synthetic-family-rule", family))
                                    .unwrap(),
                                known_at: TimeEvidence::Trusted {
                                    at: as_of,
                                    evidence: "synthetic-publication-proof".into(),
                                },
                                received_at: as_of + Duration::days(30),
                                limitations: vec![],
                            },
                        )
                    })
                    .collect(),
            }
        })
        .collect()
}

fn matrix(sources: Vec<ResearchCapabilityDay>) -> ResearchCapabilities {
    derive_capabilities(
        sources,
        &ResearchResponse::Continuous {},
        SEED,
        &ResearchRules::baseline(),
    )
    .unwrap()
}

fn missing(sources: &mut [ResearchCapabilityDay], family: ResearchFeatureFamily) {
    for day in sources {
        day.families.insert(
            family,
            ResearchCapabilityEvidence::Missing {
                reason: format!("synthetic_missing_{}", family.name()),
            },
        );
    }
}

#[test]
fn complete_synthetic_evidence_supports_all_families_without_claiming_research_validity() {
    let sources = fixture(2);
    let result = matrix(sources.clone());
    assert_eq!(result.sources, sources);
    assert_eq!(result.baselines.len(), 7);
    assert!(
        result
            .baselines
            .values()
            .all(|row| row.status == ResearchCapabilityStatus::Supported)
    );
    assert!(!result.limited_scope);
    assert!(!result.research_eligible);
    assert_eq!(result.random_seed, SEED);
    assert_eq!(
        result.baselines[&ResearchBaseline::B0].actual_name,
        "seeded_random+training_target_mean"
    );
    let binary = derive_capabilities(
        fixture(2),
        &ResearchResponse::Binary {
            comparison: ResearchComparison::Gt,
            threshold: "0.0100".into(),
        },
        SEED,
        &ResearchRules::baseline(),
    )
    .unwrap();
    assert_eq!(
        binary.baselines[&ResearchBaseline::B0].actual_name,
        "seeded_random+training_target_rate"
    );
    assert_eq!(
        binary.response,
        ResearchResponse::Binary {
            comparison: ResearchComparison::Gt,
            threshold: "0.01".into()
        }
    );
    assert_ne!(result.content_hash, binary.content_hash);
    assert_eq!(result.content_hash, matrix(fixture(2)).content_hash);
}

#[test]
fn current_source_shape_keeps_market_proxy_and_missing_members_explicit() {
    use ResearchFeatureFamily::*;
    // Source-shaped synthetic evidence, not an assertion about the live database.
    let mut sources = fixture(2);
    for day in &mut sources {
        day.provenance = Provenance::Source;
    }
    for family in [
        HistoricalIndustry,
        HistoricalStyle,
        HistoricalConcept,
        ValidatedMembers,
    ] {
        missing(&mut sources, family);
    }
    let result = matrix(sources);
    assert_eq!(
        result.baselines[&ResearchBaseline::B1].status,
        ResearchCapabilityStatus::Supported
    );
    assert_eq!(
        result.baselines[&ResearchBaseline::B2].actual_name,
        "B1+market_proxy"
    );
    assert_eq!(
        result.baselines[&ResearchBaseline::B3].status,
        ResearchCapabilityStatus::Unsupported
    );
    for baseline in [
        ResearchBaseline::B2,
        ResearchBaseline::B4,
        ResearchBaseline::B5,
        ResearchBaseline::B6,
    ] {
        let row = &result.baselines[&baseline];
        assert_eq!(row.status, ResearchCapabilityStatus::Degraded);
        assert!(row.missing_families.contains(&HistoricalIndustry));
        assert!(row.missing_families.contains(&HistoricalStyle));
        assert!(row.actual_name.starts_with("B1+market_proxy"));
    }
    let b6 = &result.baselines[&ResearchBaseline::B6];
    assert_eq!(
        b6.actual_name,
        "B1+market_proxy+news+abnormal_groups+dynamic_links+states"
    );
    assert!(b6.missing_families.contains(&ValidatedMembers));
    assert!(!b6.actual_feature_families.contains(&ValidatedMembers));
    assert!(result.limited_scope);
    assert!(!result.research_eligible);
}

#[test]
fn additional_evidence_never_repairs_missing_required_base_features() {
    use ResearchFeatureFamily::*;
    for missing_family in [PriceHistory, TurnoverHistory, MarketProxy] {
        let mut sources = fixture(2);
        missing(&mut sources, missing_family);
        let result = matrix(sources);
        for baseline in [
            ResearchBaseline::B2,
            ResearchBaseline::B3,
            ResearchBaseline::B4,
            ResearchBaseline::B5,
            ResearchBaseline::B6,
        ] {
            assert_eq!(
                result.baselines[&baseline].status,
                ResearchCapabilityStatus::Unsupported,
                "{missing_family:?}/{baseline:?}"
            );
        }
        let expected_b1 = if missing_family == MarketProxy {
            ResearchCapabilityStatus::Supported
        } else {
            ResearchCapabilityStatus::Unsupported
        };
        assert_eq!(result.baselines[&ResearchBaseline::B1].status, expected_b1);
    }
}

#[test]
fn missing_required_extension_is_unsupported_but_missing_confirmations_are_degraded() {
    use ResearchFeatureFamily::*;
    for (family, affected) in [
        (HistoricalConcept, vec![ResearchBaseline::B3]),
        (News, vec![ResearchBaseline::B4, ResearchBaseline::B6]),
        (
            AbnormalGroups,
            vec![ResearchBaseline::B5, ResearchBaseline::B6],
        ),
        (DynamicLinks, vec![ResearchBaseline::B6]),
        (States, vec![ResearchBaseline::B6]),
    ] {
        let mut sources = fixture(1);
        missing(&mut sources, family);
        let result = matrix(sources);
        assert_eq!(
            result.baselines[&ResearchBaseline::B2].status,
            ResearchCapabilityStatus::Supported
        );
        for baseline in affected {
            assert_eq!(
                result.baselines[&baseline].status,
                ResearchCapabilityStatus::Unsupported
            );
        }
    }
    let mut sources = fixture(1);
    missing(&mut sources, ValidatedMembers);
    assert_eq!(
        matrix(sources).baselines[&ResearchBaseline::B6].status,
        ResearchCapabilityStatus::Degraded
    );
}

#[test]
fn evidence_on_only_some_source_days_is_partial_and_propagates() {
    for family in ResearchFeatureFamily::ALL {
        let mut sources = fixture(2);
        missing(&mut sources[1..], family);
        let result = matrix(sources);
        for baseline in ResearchBaseline::ALL {
            let (required, optional) = families(baseline);
            let selected = required.contains(&family) || optional.contains(&family);
            let row = &result.baselines[&baseline];
            if selected {
                assert_eq!(
                    row.status,
                    ResearchCapabilityStatus::Degraded,
                    "{family:?}/{baseline:?}"
                );
                assert_eq!(row.partial_families, vec![family]);
                assert!(row.missing_families.is_empty());
                assert!(row.actual_feature_families.contains(&family));
            } else {
                assert_eq!(row.status, ResearchCapabilityStatus::Supported);
            }
        }
    }
}

#[test]
fn missing_entries_and_empty_missing_reasons_are_rejected() {
    let mut sources = fixture(1);
    sources[0].families.remove(&ResearchFeatureFamily::News);
    assert_eq!(
        derive_capabilities(
            sources,
            &ResearchResponse::Continuous {},
            SEED,
            &ResearchRules::baseline()
        )
        .unwrap_err()
        .field,
        "research_capability_families"
    );
    let mut sources = fixture(1);
    sources[0].families.insert(
        ResearchFeatureFamily::News,
        ResearchCapabilityEvidence::Missing { reason: " ".into() },
    );
    assert_eq!(
        derive_capabilities(
            sources,
            &ResearchResponse::Continuous {},
            SEED,
            &ResearchRules::baseline()
        )
        .unwrap_err()
        .field,
        "research_capability_missing_reason"
    );
}

#[test]
fn exploratory_keeps_unverified_publication_and_late_actual_receipt() {
    let mut sources = fixture(1);
    let as_of = sources[0].as_of;
    let evidence = sources[0]
        .families
        .get_mut(&ResearchFeatureFamily::PriceHistory)
        .unwrap();
    let ResearchCapabilityEvidence::Available {
        known_at,
        received_at,
        ..
    } = evidence
    else {
        unreachable!()
    };
    *known_at = TimeEvidence::Unverified {
        at: as_of,
        reason: "synthetic_unverified_close".into(),
    };
    *received_at = as_of + Duration::days(90);
    let result = matrix(sources.clone());
    assert_eq!(result.sources, sources);
    assert!(
        result.baselines[&ResearchBaseline::B1]
            .limitations
            .contains(&"unverified_known_at:price_history".to_string())
    );
    assert_eq!(
        result.baselines[&ResearchBaseline::B1].status,
        ResearchCapabilityStatus::Supported
    );
    assert!(!result.research_eligible);
}

#[test]
fn unknown_future_or_submicrosecond_evidence_times_are_rejected() {
    let as_of = fixture(1)[0].as_of;
    for time in [
        TimeEvidence::Missing {
            reason: "publication_unknown".into(),
        },
        TimeEvidence::Trusted {
            at: as_of + Duration::microseconds(1),
            evidence: "synthetic_future".into(),
        },
        TimeEvidence::Unverified {
            at: as_of + Duration::microseconds(1),
            reason: "synthetic_future".into(),
        },
        TimeEvidence::Trusted {
            at: as_of - Duration::nanoseconds(1),
            evidence: "synthetic_bad_precision".into(),
        },
    ] {
        let mut sources = fixture(1);
        let ResearchCapabilityEvidence::Available { known_at, .. } = sources[0]
            .families
            .get_mut(&ResearchFeatureFamily::News)
            .unwrap()
        else {
            unreachable!()
        };
        *known_at = time;
        assert!(
            derive_capabilities(
                sources,
                &ResearchResponse::Continuous {},
                SEED,
                &ResearchRules::baseline()
            )
            .is_err()
        );
    }
    let mut sources = fixture(1);
    let ResearchCapabilityEvidence::Available { received_at, .. } = sources[0]
        .families
        .get_mut(&ResearchFeatureFamily::News)
        .unwrap()
    else {
        unreachable!()
    };
    *received_at += Duration::nanoseconds(1);
    assert_eq!(
        derive_capabilities(
            sources,
            &ResearchResponse::Continuous {},
            SEED,
            &ResearchRules::baseline()
        )
        .unwrap_err()
        .field,
        "research_capability_received_at"
    );
}

#[test]
fn malformed_hashes_and_seed_are_rejected() {
    for field in ["source_day_hash", "source_ref_hash", "rule_hash"] {
        let mut sources = fixture(1);
        if field == "source_day_hash" {
            sources[0].source_day_hash = "not-a-hash".into();
        } else {
            let ResearchCapabilityEvidence::Available {
                source_ref_hash,
                rule_hash,
                ..
            } = sources[0]
                .families
                .get_mut(&ResearchFeatureFamily::News)
                .unwrap()
            else {
                unreachable!()
            };
            *if field == "source_ref_hash" {
                source_ref_hash
            } else {
                rule_hash
            } = "not-a-hash".into();
        }
        assert!(
            derive_capabilities(
                sources,
                &ResearchResponse::Continuous {},
                SEED,
                &ResearchRules::baseline()
            )
            .is_err(),
            "{field}"
        );
    }
    for seed in ["", "123", "FEDCBA9876543210", "000000000000000g"] {
        assert_eq!(
            derive_capabilities(
                fixture(1),
                &ResearchResponse::Continuous {},
                seed,
                &ResearchRules::baseline()
            )
            .unwrap_err()
            .field,
            "research_random_seed"
        );
    }
}

#[test]
fn empty_oversize_mixed_or_repeated_source_contexts_are_rejected() {
    assert_eq!(
        derive_capabilities(
            vec![],
            &ResearchResponse::Continuous {},
            SEED,
            &ResearchRules::baseline()
        )
        .unwrap_err()
        .field,
        "research_capability_sources"
    );
    assert_eq!(
        derive_capabilities(
            fixture(253),
            &ResearchResponse::Continuous {},
            SEED,
            &ResearchRules::baseline()
        )
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
    for change in 0..5 {
        let mut sources = fixture(2);
        match change {
            0 => sources[1].source_day_hash = sources[0].source_day_hash.clone(),
            1 => sources[1].as_of = sources[0].as_of,
            2 => sources.swap(0, 1),
            3 => sources[1].provenance = Provenance::Source,
            4 => sources[1].mode = Mode::HistoricalPublic,
            _ => unreachable!(),
        }
        assert_eq!(
            derive_capabilities(
                sources,
                &ResearchResponse::Continuous {},
                SEED,
                &ResearchRules::baseline()
            )
            .unwrap_err()
            .field,
            "research_capability_context"
        );
    }
}

#[test]
fn sample_sufficiency_does_not_override_the_source_family_contract() {
    let mut sources = fixture(1);
    let ResearchCapabilityEvidence::Available { limitations, .. } = sources[0]
        .families
        .get_mut(&ResearchFeatureFamily::PriceHistory)
        .unwrap()
    else {
        unreachable!()
    };
    limitations.push("some_samples_have_insufficient_price_lookback".into());
    let result = matrix(sources);
    assert!(
        result
            .baselines
            .values()
            .all(|row| row.status == ResearchCapabilityStatus::Supported)
    );
    assert!(
        result.baselines[&ResearchBaseline::B1]
            .limitations
            .contains(&"some_samples_have_insufficient_price_lookback".to_string())
    );
    assert!(!result.limited_scope);
}

#[test]
fn unknown_families_statuses_and_fields_cannot_inject_claimed_capabilities() {
    let source = serde_json::to_value(&fixture(1)[0]).unwrap();
    let mut unknown = source.clone();
    unknown["families"]["future_magic"] =
        serde_json::json!({"status":"missing","reason":"unknown"});
    assert!(serde_json::from_value::<ResearchCapabilityDay>(unknown).is_err());
    let mut unknown = source.clone();
    unknown["families"]["news"]["status"] = serde_json::json!("supported");
    assert!(serde_json::from_value::<ResearchCapabilityDay>(unknown).is_err());
    let mut unknown = source.clone();
    unknown["claimed_status"] = serde_json::json!("supported");
    assert!(serde_json::from_value::<ResearchCapabilityDay>(unknown).is_err());
    let mut unknown = source;
    unknown["families"]["news"]["research_eligible"] = serde_json::json!(true);
    assert!(serde_json::from_value::<ResearchCapabilityDay>(unknown).is_err());
    assert!(serde_json::from_str::<ResearchBaseline>("\"B7\"").is_err());
    assert!(serde_json::from_str::<ResearchCapabilityStatus>("\"partial\"").is_err());
}
