//! Rule compatibility is independent of data availability, seed and run identity.
use super::*;
use crate::domain::{
    comparison_models::comparison_model_schema,
    record::Provenance,
    research_capabilities::{
        ResearchCapabilityDay, ResearchCapabilityEvidence, ResearchFeatureFamily,
        derive_capabilities,
    },
    research_request::{ResearchResponse, tests::fixture},
    time::Mode,
};

#[test]
fn only_current_executable_rule_tuple_is_registered() {
    let [entry] = registered_validation_model_rules().unwrap();
    let research = ResearchRules::baseline();
    let comparison = ComparisonRules::baseline();
    assert_eq!(entry.research_rules_hash, research.content_hash().unwrap());
    assert_eq!(
        entry.comparison_rules_hash,
        comparison.content_hash().unwrap()
    );
    assert_eq!(entry.research_version(), "m4-experiment-v1");
    assert_eq!(entry.comparison_version(), "m4-baseline-comparison-v2");
    assert_eq!(entry.model_fields_version(), "m4-baseline-model-fields-v1");
    assert_eq!(entry.feature_version(), "m4-baseline-features-v1");
    assert_eq!(
        registered(
            &research,
            &comparison,
            COMPARISON_MODEL_VERSION,
            COMPARISON_FEATURE_VERSION
        )
        .unwrap(),
        entry
    );
    assert_eq!(registered_validation_model_rules().unwrap(), [entry]);
}

#[test]
fn legacy_unknown_and_same_version_altered_rules_cannot_claim_compatibility() {
    let research = ResearchRules::baseline();
    let comparison = ComparisonRules::baseline();
    let match_rules = |r: &ResearchRules, c: &ComparisonRules, fields: &str, features: &str| {
        registered(r, c, fields, features)
    };
    let mut legacy = serde_json::to_value(&comparison).unwrap();
    legacy["version"] = "m4-baseline-comparison-v1".into();
    legacy
        .as_object_mut()
        .unwrap()
        .remove("maximum_feature_columns");
    let legacy: ComparisonRules = serde_json::from_value(legacy).unwrap();
    assert_eq!(legacy.maximum_feature_columns, 48);
    assert!(
        match_rules(
            &research,
            &legacy,
            COMPARISON_MODEL_VERSION,
            COMPARISON_FEATURE_VERSION
        )
        .is_err()
    );
    let mut altered = comparison.clone();
    altered.penalties[0] = "0.002".into();
    assert!(
        match_rules(
            &research,
            &altered,
            COMPARISON_MODEL_VERSION,
            COMPARISON_FEATURE_VERSION
        )
        .is_err()
    );
    let mut unknown = research.clone();
    unknown.version = "unregistered-research-v2".into();
    assert!(
        match_rules(
            &unknown,
            &comparison,
            COMPARISON_MODEL_VERSION,
            COMPARISON_FEATURE_VERSION
        )
        .is_err()
    );
    for (fields, features) in [
        ("unknown", COMPARISON_FEATURE_VERSION),
        (COMPARISON_MODEL_VERSION, "unknown"),
    ] {
        assert_eq!(
            match_rules(&research, &comparison, fields, features)
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
}

#[test]
fn changed_capability_roots_do_not_invent_an_alternative_algorithm() {
    let request = fixture();
    let comparison = ComparisonRules::baseline();
    let day = ResearchCapabilityDay {
        source_day_hash: "a".repeat(64),
        as_of: "2026-11-19T08:00:00Z".parse().unwrap(),
        mode: Mode::Exploratory,
        provenance: Provenance::Synthetic,
        families: ResearchFeatureFamily::ALL
            .into_iter()
            .map(|family| {
                (
                    family,
                    ResearchCapabilityEvidence::Missing {
                        reason: "synthetic_missing_source".into(),
                    },
                )
            })
            .collect(),
    };
    let schemas: Vec<_> = [
        (&request.target.response, "0123456789abcdef"),
        (&request.target.response, "fedcba9876543210"),
        (&ResearchResponse::Continuous {}, "0123456789abcdef"),
    ]
    .into_iter()
    .map(|(response, seed)| {
        let capabilities =
            derive_capabilities(vec![day.clone()], response, seed, &request.rules).unwrap();
        comparison_model_schema(&capabilities, &comparison).unwrap()
    })
    .collect();
    let [expected] = registered_validation_model_rules().unwrap();
    for schema in &schemas {
        assert_eq!(
            registered(
                &request.rules,
                &comparison,
                schema.model_fields_version(),
                schema.feature_version()
            )
            .unwrap(),
            expected
        );
    }
    for pair in schemas.windows(2) {
        assert_ne!(
            pair[0].original_capabilities_hash(),
            pair[1].original_capabilities_hash()
        );
        assert_ne!(pair[0].content_hash(), pair[1].content_hash());
    }
}
