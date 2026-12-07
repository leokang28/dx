//! Synthetic field tables exercise contracts, not source capability or model validity.
use super::*;
use chrono::Duration;

fn fixture() -> (
    ComparisonFeatureDefinition,
    ComparisonFeatureCell,
    BTreeMap<String, ComparisonSourceReference>,
    ComparisonFeatureContext,
) {
    let at: DateTime<Utc> = "2026-11-01T07:00:00Z".parse().unwrap();
    let source = ComparisonSourceReference {
        family: ResearchFeatureFamily::News,
        source_key: "synthetic:complete-news-scan".into(),
        root_hash: "a".repeat(64),
        content_hash: "b".repeat(64),
        source_as_of: at,
        known_at: TimeEvidence::Unverified {
            at,
            reason: "synthetic_publication_anchor".into(),
        },
        received_at: at + Duration::days(10),
        provenance: Provenance::Synthetic,
    };
    let hash = source.fingerprint().unwrap();
    (
        ComparisonFeatureDefinition {
            key: "synthetic_news_count".into(),
            family: ResearchFeatureFamily::News,
            unit: ComparisonFeatureUnit::Count,
            formula: "synthetic_count_v1".into(),
            known_absence_encoding: Some("0".into()),
            not_applicable_encoding: Some("0".into()),
        },
        ComparisonFeatureCell {
            key: "synthetic_news_count".into(),
            value: ComparisonFeatureValue::Observed { value: "0".into() },
            coverage: ComparisonFeatureCoverage {
                covered: 3,
                expected: Some(3),
            },
            sources: vec![hash.clone()],
        },
        BTreeMap::from([(hash, source)]),
        ComparisonFeatureContext {
            trigger_at: at,
            mode: Mode::Exploratory,
            provenance: Provenance::Synthetic,
        },
    )
}

#[test]
fn comparison_feature_zero_absence_inapplicable_and_missing_remain_distinct() {
    let (definition, mut cell, inventory, context) = fixture();
    let values = [
        ComparisonFeatureValue::Observed { value: "0".into() },
        ComparisonFeatureValue::KnownAbsence {
            reason: "complete_scan_no_match".into(),
        },
        ComparisonFeatureValue::NotApplicable {
            reason: "no_latest_event".into(),
        },
        ComparisonFeatureValue::Missing {
            reason: "source_scan_unknown".into(),
        },
    ];
    let mut hashes = BTreeSet::new();
    for (ordinal, value) in values.into_iter().enumerate() {
        cell.value = value;
        cell.validate(
            &definition,
            &inventory,
            &context,
            &ComparisonRules::baseline(),
        )
        .unwrap();
        assert_eq!(
            cell.encoded_value(&definition).unwrap(),
            (ordinal != 3).then_some(Decimal::ZERO)
        );
        hashes.insert(content_hash(&cell).unwrap());
    }
    assert_eq!(hashes.len(), 4);
    assert_eq!(
        cell.coverage,
        ComparisonFeatureCoverage {
            covered: 3,
            expected: Some(3)
        }
    );
}

#[test]
fn comparison_feature_missing_never_shrinks_or_invents_a_complete_denominator() {
    let (definition, mut cell, inventory, context) = fixture();
    for value in [
        ComparisonFeatureValue::Observed { value: "0".into() },
        ComparisonFeatureValue::KnownAbsence {
            reason: "complete_scan_no_match".into(),
        },
        ComparisonFeatureValue::NotApplicable {
            reason: "no_event".into(),
        },
    ] {
        cell.value = value;
        for coverage in [
            ComparisonFeatureCoverage {
                covered: 2,
                expected: Some(3),
            },
            ComparisonFeatureCoverage {
                covered: 0,
                expected: None,
            },
        ] {
            cell.coverage = coverage;
            assert!(
                cell.validate(
                    &definition,
                    &inventory,
                    &context,
                    &ComparisonRules::baseline()
                )
                .is_err()
            );
        }
    }
    cell.value = ComparisonFeatureValue::Missing {
        reason: "required_member_missing".into(),
    };
    cell.sources.clear();
    for coverage in [
        ComparisonFeatureCoverage {
            covered: 2,
            expected: Some(3),
        },
        ComparisonFeatureCoverage {
            covered: 0,
            expected: None,
        },
    ] {
        cell.coverage = coverage;
        cell.validate(
            &definition,
            &inventory,
            &context,
            &ComparisonRules::baseline(),
        )
        .unwrap();
        assert_eq!(cell.encoded_value(&definition).unwrap(), None);
    }
    cell.coverage = ComparisonFeatureCoverage {
        covered: 4,
        expected: Some(3),
    };
    assert!(
        cell.validate(
            &definition,
            &inventory,
            &context,
            &ComparisonRules::baseline()
        )
        .is_err()
    );
}

#[test]
fn comparison_feature_exact_values_do_not_pass_through_float_or_model_rounding() {
    let (mut definition, mut cell, inventory, context) = fixture();
    for (unit, text) in [
        (ComparisonFeatureUnit::Count, "9007199254740993"),
        (
            ComparisonFeatureUnit::SignedScore,
            "-0.0000000000000000000000000001",
        ),
        (
            ComparisonFeatureUnit::CoordinateReturn,
            "1.2345678901234567890123456789",
        ),
        (
            ComparisonFeatureUnit::Ratio,
            "79228162514264337593543950335",
        ),
    ] {
        definition.unit = unit;
        cell.value = ComparisonFeatureValue::Observed { value: text.into() };
        cell.validate(
            &definition,
            &inventory,
            &context,
            &ComparisonRules::baseline(),
        )
        .unwrap();
        assert_eq!(
            cell.encoded_value(&definition).unwrap().unwrap(),
            Decimal::from_str_exact(text).unwrap()
        );
        let restored: ComparisonFeatureCell =
            serde_json::from_str(&serde_json::to_string(&cell).unwrap()).unwrap();
        assert_eq!(restored, cell);
    }
    for (unit, text) in [
        (ComparisonFeatureUnit::Count, "1.1"),
        (ComparisonFeatureUnit::Count, "-1"),
        (
            ComparisonFeatureUnit::Fraction,
            "1.0000000000000000000000000001",
        ),
        (ComparisonFeatureUnit::ReturnVariance, "-0.1"),
        (ComparisonFeatureUnit::Seconds, "-1"),
        (ComparisonFeatureUnit::Flag, "0.5"),
        (ComparisonFeatureUnit::Ratio, "1e2"),
        (
            ComparisonFeatureUnit::SignedScore,
            "0.00000000000000000000000000001",
        ),
    ] {
        definition.unit = unit;
        cell.value = ComparisonFeatureValue::Observed { value: text.into() };
        assert!(cell.encoded_value(&definition).is_err(), "{unit:?}/{text}");
    }
}

#[test]
fn comparison_feature_future_sources_rejected_even_after_local_hash_recompute() {
    let (definition, mut cell, inventory, context) = fixture();
    let original = inventory.values().next().unwrap();
    for change in 0..2 {
        let mut source = original.clone();
        if change == 0 {
            source.source_as_of += Duration::microseconds(1);
        } else {
            source.known_at = TimeEvidence::Trusted {
                at: context.trigger_at + Duration::microseconds(1),
                evidence: "synthetic-later".into(),
            };
        }
        let hash = source.fingerprint().unwrap();
        cell.sources = vec![hash.clone()];
        let changed = BTreeMap::from([(hash, source)]);
        assert!(
            cell.validate(
                &definition,
                &changed,
                &context,
                &ComparisonRules::baseline()
            )
            .is_err()
        );
    }
}

#[test]
fn comparison_feature_original_receipt_and_unverified_time_do_not_upgrade_mode() {
    let (definition, cell, inventory, mut context) = fixture();
    let source = inventory.values().next().unwrap();
    assert!(source.received_at > context.trigger_at);
    cell.validate(
        &definition,
        &inventory,
        &context,
        &ComparisonRules::baseline(),
    )
    .unwrap();
    assert!(matches!(source.known_at, TimeEvidence::Unverified { .. }));
    let mut changed = source.clone();
    changed.received_at = context.trigger_at;
    assert_ne!(
        source.fingerprint().unwrap(),
        changed.fingerprint().unwrap()
    );
    for mode in [Mode::StrictLive, Mode::HistoricalPublic] {
        context.mode = mode;
        assert_eq!(
            cell.validate(
                &definition,
                &inventory,
                &context,
                &ComparisonRules::baseline()
            )
            .unwrap_err()
            .code,
            "capability_missing"
        );
    }
    context.mode = Mode::Exploratory;
    context.provenance = Provenance::Source;
    assert!(
        cell.validate(
            &definition,
            &inventory,
            &context,
            &ComparisonRules::baseline()
        )
        .is_err()
    );
}

#[test]
fn comparison_feature_references_require_complete_identity_and_the_registered_family() {
    let (definition, original, inventory, context) = fixture();
    for change in 0..5 {
        let mut cell = original.clone();
        let mut sources = inventory.clone();
        match change {
            0 => {
                cell.sources.clear();
            }
            1 => {
                cell.sources.push(cell.sources[0].clone());
            }
            2 => {
                sources.clear();
            }
            3 => {
                sources.values_mut().next().unwrap().content_hash = "c".repeat(64);
            }
            _ => {
                let mut source = sources.pop_first().unwrap().1;
                source.family = ResearchFeatureFamily::PriceHistory;
                let hash = source.fingerprint().unwrap();
                sources.insert(hash.clone(), source);
                cell.sources = vec![hash];
            }
        }
        assert!(
            cell.validate(
                &definition,
                &sources,
                &context,
                &ComparisonRules::baseline()
            )
            .is_err(),
            "{change}"
        );
    }
}

#[test]
fn comparison_feature_unknown_time_is_retained_only_as_missing_not_zero() {
    let (definition, mut cell, mut inventory, context) = fixture();
    let mut source = inventory.pop_first().unwrap().1;
    source.known_at = TimeEvidence::Missing {
        reason: "synthetic_unknown_time".into(),
    };
    let identity = source.fingerprint().unwrap();
    cell.sources = vec![identity.clone()];
    inventory.insert(identity, source);
    assert!(
        cell.validate(
            &definition,
            &inventory,
            &context,
            &ComparisonRules::baseline()
        )
        .is_err()
    );
    cell.value = ComparisonFeatureValue::Missing {
        reason: "unknown_source_time".into(),
    };
    cell.validate(
        &definition,
        &inventory,
        &context,
        &ComparisonRules::baseline(),
    )
    .unwrap();
    assert_eq!(cell.encoded_value(&definition).unwrap(), None);
}

#[test]
fn comparison_feature_unencoded_absence_and_inapplicability_still_retain_known_status() {
    let (mut definition, mut cell, inventory, context) = fixture();
    definition.known_absence_encoding = None;
    definition.not_applicable_encoding = None;
    cell.coverage = ComparisonFeatureCoverage {
        covered: 0,
        expected: Some(0),
    };
    for value in [
        ComparisonFeatureValue::KnownAbsence {
            reason: "full_empty_scan".into(),
        },
        ComparisonFeatureValue::NotApplicable {
            reason: "latest_age_no_event".into(),
        },
    ] {
        cell.value = value;
        cell.validate(
            &definition,
            &inventory,
            &context,
            &ComparisonRules::baseline(),
        )
        .unwrap();
        assert_eq!(cell.encoded_value(&definition).unwrap(), None);
        assert!(!matches!(
            cell.value,
            ComparisonFeatureValue::Missing { .. }
        ));
    }
}

#[test]
fn comparison_feature_schema_keeps_unique_ordered_columns_and_rejects_capacity() {
    let (definition, _, _, _) = fixture();
    let rules = ComparisonRules::baseline();
    let mut fields: Vec<_> = (0..rules.maximum_feature_columns)
        .map(|index| ComparisonFeatureDefinition {
            key: format!("synthetic_{index}"),
            ..definition.clone()
        })
        .collect();
    validate_feature_definitions(&fields, &rules).unwrap();
    let root = content_hash(&fields).unwrap();
    fields.swap(0, 1);
    assert_ne!(content_hash(&fields).unwrap(), root);
    fields.push(definition.clone());
    assert_eq!(
        validate_feature_definitions(&fields, &rules)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    assert!(validate_feature_definitions(&[definition.clone(), definition], &rules).is_err());
}

#[test]
fn comparison_feature_json_rejects_ambiguous_status_numeric_values_and_unknown_fields() {
    let (definition, cell, inventory, context) = fixture();
    for value in [
        serde_json::json!({"status":"observed","value":0.1}),
        serde_json::json!({"status":"known_absence","reason":"empty","value":"0"}),
        serde_json::json!({"status":"missing","reason":"unknown","value":"0"}),
        serde_json::json!({"status":"not_applicable","reason":"empty","extra":true}),
        serde_json::json!({"status":"unknown"}),
    ] {
        assert!(serde_json::from_value::<ComparisonFeatureValue>(value).is_err());
    }
    let mut value = serde_json::to_value(&cell).unwrap();
    value["coverage"]["drop_missing_members"] = serde_json::json!(true);
    assert!(serde_json::from_value::<ComparisonFeatureCell>(value).is_err());
    let mut def = serde_json::to_value(definition).unwrap();
    def["use_latest"] = serde_json::json!(true);
    assert!(serde_json::from_value::<ComparisonFeatureDefinition>(def).is_err());
    let mut source = serde_json::to_value(inventory.values().next().unwrap()).unwrap();
    source["use_future"] = serde_json::json!(true);
    assert!(serde_json::from_value::<ComparisonSourceReference>(source).is_err());
    let mut context = serde_json::to_value(context).unwrap();
    context["assume_strict"] = serde_json::json!(true);
    assert!(serde_json::from_value::<ComparisonFeatureContext>(context).is_err());
}

#[test]
fn comparison_feature_budgets_and_microsecond_boundaries_are_enforced() {
    let (definition, mut cell, inventory, context) = fixture();
    cell.value = ComparisonFeatureValue::Missing {
        reason: "x".repeat(ComparisonRules::baseline().maximum_sample_bytes),
    };
    assert_eq!(
        cell.validate(
            &definition,
            &inventory,
            &context,
            &ComparisonRules::baseline()
        )
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
    for change in 0..4 {
        let mut source = inventory.values().next().unwrap().clone();
        let mut context = context.clone();
        match change {
            0 => source.received_at += Duration::nanoseconds(1),
            1 => source.source_as_of -= Duration::nanoseconds(1),
            2 => {
                source.known_at = TimeEvidence::Unverified {
                    at: context.trigger_at - Duration::nanoseconds(1),
                    reason: "synthetic".into(),
                }
            }
            _ => context.trigger_at += Duration::nanoseconds(1),
        }
        assert_eq!(
            source.validate_for(&context).unwrap_err().code,
            "invalid_timestamp"
        );
    }
}

#[test]
fn comparison_union_budget_keeps_disjoint_baselines_in_one_full_inventory() {
    use crate::domain::{
        comparison_concept_features::concept_feature_definitions,
        comparison_group_features::group_feature_definitions,
        comparison_link_features::link_feature_definitions,
        comparison_market_features::market_feature_definitions,
        comparison_member_features::member_feature_definitions,
        comparison_news_features::news_feature_definitions,
        comparison_price_features::price_feature_definitions,
    };
    let mut fields = price_feature_definitions();
    fields.extend(market_feature_definitions());
    fields.extend(concept_feature_definitions());
    fields.extend(news_feature_definitions());
    fields.extend(group_feature_definitions());
    fields.extend(link_feature_definitions());
    fields.extend(member_feature_definitions());
    assert_eq!(fields.len(), 38);
    fields.extend(crate::domain::comparison_state_features::state_feature_definitions());
    assert_eq!(fields.len(), 52);
    validate_feature_definitions(&fields, &ComparisonRules::baseline()).unwrap();
}

#[test]
fn comparison_model_dimension_does_not_inherit_the_shared_inventory_allowance() {
    let (definition, _, _, _) = fixture();
    let rules = ComparisonRules::baseline();
    let fields: Vec<_> = (0..rules.maximum_feature_columns)
        .map(|i| ComparisonFeatureDefinition {
            key: format!("synthetic_column_{i}"),
            ..definition.clone()
        })
        .collect();
    validate_feature_definitions(&fields, &rules).unwrap();
    validate_model_feature_definitions(&fields[..48], &rules).unwrap();
    for n in [49, 52, 64] {
        let e = validate_model_feature_definitions(&fields[..n], &rules).unwrap_err();
        assert_eq!(e.code, "capacity_exceeded");
        assert_eq!(e.field, "comparison_model_feature_columns");
    }
    assert!(validate_model_feature_definitions(&[definition.clone(), definition], &rules).is_err());
    assert_eq!(rules.maximum_features, 48);
    assert_eq!(rules.maximum_feature_columns, 64);
}
