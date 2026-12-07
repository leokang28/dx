//! Synthetic capability indexes test composition only, not physical source or fitted models.
use super::*;
use crate::domain::{
    comparison_features::ComparisonFeatureUnit,
    comparison_member_features::member_feature_schema,
    record::Provenance,
    research_capabilities::{ResearchCapabilityDay, ResearchCapabilityStatus},
    research_request::{ResearchComparison, ResearchResponse},
    time::{Mode, TimeEvidence},
};
use chrono::{DateTime, Duration, Utc};
use std::collections::BTreeSet;

fn days() -> Vec<ResearchCapabilityDay> {
    let at: DateTime<Utc> = "2026-11-19T08:00:00Z".parse().unwrap();
    (0..3)
        .map(|i| {
            let as_of = at + Duration::days(i);
            ResearchCapabilityDay {
                source_day_hash: content_hash(&("synthetic-composition-day", i)).unwrap(),
                as_of,
                mode: Mode::Exploratory,
                provenance: Provenance::Synthetic,
                families: ResearchFeatureFamily::ALL
                    .into_iter()
                    .map(|family| {
                        let evidence = if matches!(
                            family,
                            ResearchFeatureFamily::HistoricalIndustry
                                | ResearchFeatureFamily::HistoricalStyle
                        ) {
                            missing()
                        } else {
                            ResearchCapabilityEvidence::Available {
                                source_ref_hash: content_hash(&("synthetic-ref", i, family))
                                    .unwrap(),
                                rule_hash: content_hash(&("synthetic-rule", family)).unwrap(),
                                known_at: TimeEvidence::Trusted {
                                    at: as_of,
                                    evidence: "synthetic-source-proof".into(),
                                },
                                received_at: as_of + Duration::days(30),
                                limitations: vec!["synthetic_original_limitation".into()],
                            }
                        };
                        (family, evidence)
                    })
                    .collect(),
            }
        })
        .collect()
}
fn missing() -> ResearchCapabilityEvidence {
    ResearchCapabilityEvidence::Missing {
        reason: "synthetic_missing_source".into(),
    }
}
fn matrix(days: Vec<ResearchCapabilityDay>) -> ResearchCapabilities {
    derive_capabilities(
        days,
        &ResearchResponse::Continuous {},
        "0123456789abcdef",
        &ResearchRules::baseline(),
    )
    .unwrap()
}
fn schema(original: &ResearchCapabilities) -> ComparisonModelSchema {
    comparison_model_schema(original, &ComparisonRules::baseline()).unwrap()
}
fn keys(fields: &[ComparisonFeatureDefinition]) -> BTreeSet<&str> {
    fields.iter().map(|f| f.key.as_str()).collect()
}

#[test]
fn comparison_models_keep_all_seven_fixed_ordered_subsets_and_full_union() {
    let original = matrix(days());
    let schema = schema(&original);
    assert_eq!(schema.definitions().len(), 52);
    let expected_columns: [Vec<usize>; 7] = [
        vec![],
        (0..4).collect(),
        (0..7).collect(),
        (0..11).collect(),
        (0..7).chain(11..20).collect(),
        (0..7).chain(20..28).collect(),
        (0..7).chain(11..52).collect(),
    ];
    let mut union = BTreeSet::new();
    for (baseline, expected) in ResearchBaseline::ALL.into_iter().zip(expected_columns) {
        let model = schema.model(baseline);
        assert_eq!(model.columns(), expected);
        assert_eq!(model.capability(), &original.baselines[&baseline]);
        assert_eq!(model.definitions().len(), expected.len());
        for (field, index) in model.definitions().iter().zip(model.columns()) {
            assert_eq!(field, &schema.definitions()[*index]);
            union.insert(*index);
        }
    }
    assert_eq!(
        union.into_iter().collect::<Vec<_>>(),
        (0..52).collect::<Vec<_>>()
    );
    assert!(!original.research_eligible);
}

#[test]
fn comparison_models_keep_b3_exclusive_and_b4_b5_independent_extensions() {
    use ResearchBaseline::*;
    let schema = schema(&matrix(days()));
    let b2 = keys(schema.model(B2).definitions());
    let b3 = keys(schema.model(B3).definitions());
    let b4 = keys(schema.model(B4).definitions());
    let b5 = keys(schema.model(B5).definitions());
    let b6 = keys(schema.model(B6).definitions());
    let concepts: BTreeSet<_> = b3.difference(&b2).copied().collect();
    assert_eq!(concepts.len(), 4);
    assert!(concepts.is_disjoint(&b6));
    assert_eq!(b4.intersection(&b5).copied().collect::<BTreeSet<_>>(), b2);
    assert!(b4.is_subset(&b6) && b5.is_subset(&b6));
    assert_eq!(b6.len(), 48);
    let mut incorrect = schema.model(B6).definitions().to_vec();
    incorrect.push(schema.model(B3).definitions().last().unwrap().clone());
    assert!(schema.validate_model_fields(B6, &incorrect).is_err());
}

#[test]
fn comparison_models_members_optional_only_when_whole_original_range_missing() {
    use ResearchFeatureFamily::ValidatedMembers;
    let mut input = days();
    for day in &mut input {
        day.families.insert(ValidatedMembers, missing());
    }
    let original = matrix(input.clone());
    let absent = schema(&original);
    let member_schema = member_feature_schema(&original, &ComparisonRules::baseline()).unwrap();
    assert!(member_schema.definitions().is_empty());
    assert_eq!(absent.definitions().len(), 51);
    assert_eq!(absent.model(ResearchBaseline::B6).definitions().len(), 47);
    assert!(
        !absent
            .model(ResearchBaseline::B6)
            .capability()
            .actual_name
            .contains("validated_members")
    );
    for day_index in 0..input.len() {
        let mut partial = input.clone();
        partial[day_index].families.insert(
            ValidatedMembers,
            days()[day_index].families[&ValidatedMembers].clone(),
        );
        let original = matrix(partial);
        let actual = schema(&original);
        assert_eq!(actual.definitions().len(), 52);
        assert_eq!(actual.model(ResearchBaseline::B6).definitions().len(), 48);
        assert!(
            actual
                .model(ResearchBaseline::B6)
                .capability()
                .partial_families
                .contains(&ValidatedMembers)
        );
        let selected: Vec<_> = actual
            .definitions()
            .iter()
            .filter(|f| f.family == ValidatedMembers)
            .cloned()
            .collect();
        assert_eq!(
            selected,
            member_feature_schema(&original, &ComparisonRules::baseline())
                .unwrap()
                .definitions()
        );
    }
}

#[test]
fn comparison_models_missing_required_sources_never_shrink_columns_or_upgrade_status() {
    use ResearchBaseline::*;
    use ResearchFeatureFamily::*;
    let complete = schema(&matrix(days()));
    for family in [
        PriceHistory,
        TurnoverHistory,
        MarketProxy,
        HistoricalConcept,
        News,
        AbnormalGroups,
        DynamicLinks,
        States,
    ] {
        let mut input = days();
        for day in &mut input {
            day.families.insert(family, missing());
        }
        let original = matrix(input);
        let actual = schema(&original);
        assert_eq!(actual.definitions(), complete.definitions());
        assert_eq!(actual.feature_schema_hash(), complete.feature_schema_hash());
        assert_ne!(actual.content_hash(), complete.content_hash());
        for baseline in ResearchBaseline::ALL {
            assert_eq!(
                actual.model(baseline).definitions(),
                complete.model(baseline).definitions()
            );
            assert_eq!(
                actual.model(baseline).capability(),
                &original.baselines[&baseline]
            );
        }
        let dependent = if family == HistoricalConcept { B3 } else { B6 };
        assert_eq!(
            actual.model(dependent).capability().status,
            ResearchCapabilityStatus::Unsupported
        );
        assert_eq!(
            actual
                .model(B6)
                .definitions()
                .iter()
                .filter(|f| f.family == States)
                .count(),
            14
        );
    }
}

#[test]
fn comparison_models_current_source_gaps_keep_actual_names_and_all_unsupported_models() {
    use ResearchBaseline::*;
    let mut input = days();
    for day in &mut input {
        for family in [
            ResearchFeatureFamily::HistoricalConcept,
            ResearchFeatureFamily::ValidatedMembers,
            ResearchFeatureFamily::States,
        ] {
            day.families.insert(family, missing());
        }
    }
    let original = matrix(input);
    let actual = schema(&original);
    assert_eq!(
        actual.model(B1).capability().status,
        ResearchCapabilityStatus::Supported
    );
    assert_eq!(actual.model(B2).capability().actual_name, "B1+market_proxy");
    assert_eq!(
        actual.model(B2).capability().status,
        ResearchCapabilityStatus::Degraded
    );
    assert_eq!(
        actual.model(B4).capability().actual_name,
        "B1+market_proxy+news"
    );
    assert_eq!(
        actual.model(B5).capability().actual_name,
        "B1+market_proxy+abnormal_groups"
    );
    assert_eq!(
        actual.model(B6).capability().actual_name,
        "B1+market_proxy+news+abnormal_groups+dynamic_links"
    );
    assert_eq!(
        actual.model(B3).capability().status,
        ResearchCapabilityStatus::Unsupported
    );
    assert_eq!(
        actual.model(B6).capability().status,
        ResearchCapabilityStatus::Unsupported
    );
    assert_eq!(actual.model(B3).definitions().len(), 11);
    assert_eq!(actual.model(B6).definitions().len(), 47);
}

#[test]
fn comparison_models_b0_keeps_both_original_controls_and_response_identity() {
    let continuous = matrix(days());
    let binary = derive_capabilities(
        days(),
        &ResearchResponse::Binary {
            comparison: ResearchComparison::Ge,
            threshold: "0.01".into(),
        },
        &continuous.random_seed,
        &ResearchRules::baseline(),
    )
    .unwrap();
    let a = schema(&continuous);
    let b = schema(&binary);
    assert_eq!(
        a.model(ResearchBaseline::B0).capability().actual_name,
        "seeded_random+training_target_mean"
    );
    assert_eq!(
        b.model(ResearchBaseline::B0).capability().actual_name,
        "seeded_random+training_target_rate"
    );
    assert!(a.model(ResearchBaseline::B0).columns().is_empty());
    assert_eq!(a.definitions(), b.definitions());
    assert_ne!(a.content_hash(), b.content_hash());
}

#[test]
fn comparison_models_reject_tampered_complete_matrix_even_with_locally_recomputed_hash() {
    let original = matrix(days());
    let mut modifications = Vec::new();
    let mut changed = original.clone();
    changed
        .baselines
        .get_mut(&ResearchBaseline::B6)
        .unwrap()
        .actual_name = "complete_model".into();
    modifications.push(changed);
    let mut changed = original.clone();
    changed
        .baselines
        .get_mut(&ResearchBaseline::B3)
        .unwrap()
        .status = ResearchCapabilityStatus::Supported;
    modifications.push(changed);
    let mut changed = original.clone();
    changed
        .baselines
        .get_mut(&ResearchBaseline::B6)
        .unwrap()
        .limitations
        .clear();
    modifications.push(changed);
    let mut changed = original.clone();
    changed.research_eligible = true;
    modifications.push(changed);
    let mut changed = original.clone();
    changed.sources[0]
        .families
        .insert(ResearchFeatureFamily::States, missing());
    modifications.push(changed);
    for mut changed in modifications {
        changed.content_hash = content_hash(&(
            "research-capabilities-v1",
            &changed.sources,
            &changed.response,
            &changed.random_seed,
            &changed.rule_version,
            &changed.rule_hash,
            &changed.baselines,
            changed.limited_scope,
            changed.research_eligible,
        ))
        .unwrap();
        let err = comparison_model_schema(&changed, &ComparisonRules::baseline()).unwrap_err();
        assert_eq!(err.field, "comparison_model_capability_matrix");
    }
}

#[test]
fn comparison_models_reject_unregistered_factor_columns_even_on_one_day() {
    for family in [
        ResearchFeatureFamily::HistoricalIndustry,
        ResearchFeatureFamily::HistoricalStyle,
    ] {
        let mut input = days();
        let available = input[1].families[&ResearchFeatureFamily::MarketProxy].clone();
        input[1].families.insert(family, available);
        let original = matrix(input);
        assert!(
            original.baselines[&ResearchBaseline::B2]
                .actual_feature_families
                .contains(&family)
        );
        let err = comparison_model_schema(&original, &ComparisonRules::baseline()).unwrap_err();
        assert_eq!(err.code, "capability_missing");
        assert_eq!(err.field, "comparison_model_factor_definitions");
    }
}

#[test]
fn comparison_models_require_exact_field_semantics_not_just_same_keys_or_count() {
    let schema = schema(&matrix(days()));
    let baseline = ResearchBaseline::B4;
    let original = schema.model(baseline).definitions();
    let mut changes = Vec::new();
    for index in 0..5 {
        let mut fields = original.to_vec();
        match index {
            0 => fields[0].formula = "different_formula_v1".into(),
            1 => fields[0].unit = ComparisonFeatureUnit::SignedScore,
            2 => fields[0].family = ResearchFeatureFamily::News,
            3 => fields[0].known_absence_encoding = Some("0".into()),
            _ => fields[0].not_applicable_encoding = Some("0".into()),
        }
        validate_model_feature_definitions(&fields, &ComparisonRules::baseline()).unwrap();
        changes.push(fields);
    }
    for fields in changes {
        assert_eq!(
            schema
                .validate_model_fields(baseline, &fields)
                .unwrap_err()
                .field,
            "comparison_model_fields"
        );
    }
    schema.validate_model_fields(baseline, original).unwrap();
    let mut reordered = original.to_vec();
    reordered.swap(0, 1);
    assert!(schema.validate_model_fields(baseline, &reordered).is_err());
}

#[test]
fn comparison_models_no_source_still_keeps_controls_and_complete_failure_inventory() {
    let mut input = days();
    for day in &mut input {
        for evidence in day.families.values_mut() {
            *evidence = missing();
        }
    }
    let actual = schema(&matrix(input));
    assert_eq!(actual.definitions().len(), 51);
    assert_eq!(
        actual.model(ResearchBaseline::B0).capability().status,
        ResearchCapabilityStatus::Supported
    );
    for baseline in ResearchBaseline::ALL.into_iter().skip(1) {
        let model = actual.model(baseline);
        assert_eq!(
            model.capability().status,
            ResearchCapabilityStatus::Unsupported
        );
        assert_eq!(model.capability().actual_name, "unavailable");
        assert!(!model.definitions().is_empty());
    }
}

#[test]
fn comparison_models_reject_missing_extra_duplicate_or_reordered_inventory() {
    let schema = schema(&matrix(days()));
    let mut changes = Vec::new();
    let mut fields = schema.definitions().to_vec();
    fields.pop();
    changes.push(fields);
    let mut fields = schema.definitions().to_vec();
    fields.push(fields[0].clone());
    changes.push(fields);
    let mut fields = schema.definitions().to_vec();
    fields[1] = fields[0].clone();
    changes.push(fields);
    let mut fields = schema.definitions().to_vec();
    fields.swap(0, 1);
    changes.push(fields);
    for fields in changes {
        assert!(schema.validate_inventory(&fields).is_err());
    }
    schema.validate_inventory(schema.definitions()).unwrap();
}

#[test]
fn comparison_models_are_repeatable_bind_original_clock_and_keep_legacy_rule_boundary() {
    let original = matrix(days());
    let actual = schema(&original);
    assert_eq!(actual, schema(&original));
    assert_eq!(actual.original_capabilities_hash(), original.content_hash);
    assert_eq!(
        actual.feature_schema_hash(),
        content_hash(&(COMPARISON_FEATURE_VERSION, actual.definitions())).unwrap()
    );
    let mut input = original.sources.clone();
    if let ResearchCapabilityEvidence::Available { received_at, .. } = input[0]
        .families
        .get_mut(&ResearchFeatureFamily::News)
        .unwrap()
    {
        *received_at += Duration::seconds(1);
    }
    let changed = schema(&matrix(input));
    assert_ne!(actual.content_hash(), changed.content_hash());
    assert_eq!(actual.definitions(), changed.definitions());
    let mut old = ComparisonRules::baseline();
    old.version = "m4-baseline-comparison-v1".into();
    assert_eq!(
        comparison_model_schema(&original, &old).unwrap_err().code,
        "version_mismatch"
    );
}
