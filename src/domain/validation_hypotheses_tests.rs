//! Synthetic plans and independently derived integer-ratio boundaries; no research results.
use super::*;
use serde_json::{Value, json};

pub(crate) fn fixture(count: usize) -> ValidationHypothesisPlan {
    let baselines = [
        ValidationComponent::B1,
        ValidationComponent::B2,
        ValidationComponent::B4,
        ValidationComponent::B5,
    ];
    ValidationHypothesisPlan {
        confidence_level: "0.9500".into(),
        families: vec![ValidationHypothesisFamily {
            family_id: "primary".into(),
            alpha: "0.0500".into(),
            hypotheses: (0..count)
                .map(|index| ValidationHypothesis {
                    hypothesis_id: format!("hypothesis-{index:02}"),
                    scope: ValidationHypothesisScope::MainTests {},
                    candidate: ValidationComponent::B6,
                    baseline: baselines[index % 4],
                    loss: ValidationPrimaryLoss::MeanSquaredError,
                    direction: ValidationImprovementDirection::BaselineMinusCandidate,
                    minimum_improvement: format!("0.{index:03}"),
                })
                .collect(),
        }],
    }
}

fn decoded(value: Value) -> ValidationHypothesisPlan {
    serde_json::from_value(value).unwrap()
}

#[test]
fn exact_normalization_sorts_stable_ids_without_dropping_or_moving_hypotheses() {
    let rules = ValidationRules::baseline();
    let mut original = fixture(4);
    let mut other = original.families[0].clone();
    other.family_id = "additional".into();
    other.alpha = "0.0100".into();
    for hypothesis in &mut other.hypotheses {
        hypothesis.hypothesis_id.push_str("-additional");
        hypothesis.scope = ValidationHypothesisScope::ScenarioTest {
            scenario_id: "sensitivity-1".into(),
        };
    }
    original.families.push(other);
    let before = serde_json::to_value(&original).unwrap();
    assert_eq!(decoded(before.clone()), original);
    let canonical = original.normalized(&rules).unwrap();
    assert_eq!(canonical.normalized(&rules).unwrap(), canonical);
    assert_eq!(
        canonical
            .families
            .iter()
            .map(|f| f.family_id.as_str())
            .collect::<Vec<_>>(),
        ["additional", "primary"]
    );
    assert_eq!(
        canonical
            .families
            .iter()
            .map(|f| f.hypotheses.len())
            .sum::<usize>(),
        8
    );
    let mut equivalent = original.clone();
    equivalent.confidence_level = "0.95".into();
    equivalent.families.reverse();
    for family in &mut equivalent.families {
        family.hypotheses.reverse();
        family.alpha = decimal(&family.alpha, "test")
            .unwrap()
            .normalize()
            .to_string();
    }
    equivalent.families[1].hypotheses[3].minimum_improvement = "-0.000".into();
    assert_eq!(equivalent.normalized(&rules).unwrap(), canonical);
    assert_eq!(
        original.resolutions(&rules).unwrap(),
        equivalent.resolutions(&rules).unwrap()
    );
    assert_eq!(serde_json::to_value(&original).unwrap(), before);
    let mut changed = original.clone();
    changed.families[0].hypotheses[0].minimum_improvement = "0.0000000000000000000000000001".into();
    assert_ne!(changed.normalized(&rules).unwrap(), canonical);
    let mut changed = original;
    changed.confidence_level = "0.99".into();
    assert_ne!(changed.normalized(&rules).unwrap(), canonical);
    // Confidence is explicit and independent of family alpha, rather than inferred as 1-alpha.
    assert_eq!(
        changed.resolutions(&rules).unwrap(),
        canonical.resolutions(&rules).unwrap()
    );
}

#[test]
fn missing_fields_and_per_hypothesis_alpha_or_self_reported_results_are_rejected() {
    let original = serde_json::to_value(fixture(4)).unwrap();
    for path in ["", "/families/0", "/families/0/hypotheses/0"] {
        for field in original.pointer(path).unwrap().as_object().unwrap().keys() {
            let mut changed = original.clone();
            changed
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove(field);
            assert!(
                serde_json::from_value::<ValidationHypothesisPlan>(changed).is_err(),
                "{path}/{field}"
            );
        }
        for field in [
            "supported",
            "p_value",
            "significant",
            "release_eligible",
            "bootstrap_replicates",
        ] {
            let mut changed = original.clone();
            changed
                .pointer_mut(path)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert(field.into(), json!(true));
            assert!(
                serde_json::from_value::<ValidationHypothesisPlan>(changed).is_err(),
                "{path}/{field}"
            );
        }
    }
    let mut changed = original.clone();
    changed["families"][0]["hypotheses"][0]["alpha"] = json!("0.99");
    assert!(serde_json::from_value::<ValidationHypothesisPlan>(changed).is_err());
    let mut changed = original.clone();
    changed["families"][0]["hypotheses"][0]["scope"]["scenario_id"] = json!("not-a-scenario-scope");
    assert!(serde_json::from_value::<ValidationHypothesisPlan>(changed).is_err());
    for path in [
        "/confidence_level",
        "/families/0/alpha",
        "/families/0/hypotheses/0/minimum_improvement",
    ] {
        for value in [Value::Null, json!(1), json!([])] {
            let mut changed = original.clone();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(
                serde_json::from_value::<ValidationHypothesisPlan>(changed).is_err(),
                "{path}"
            );
        }
    }
}

#[test]
fn family_and_hypothesis_ids_are_unique_globally_and_scope_ids_are_explicit() {
    let rules = ValidationRules::baseline();
    let original = serde_json::to_value(fixture(4)).unwrap();
    for path in [
        "/families/0/family_id",
        "/families/0/hypotheses/0/hypothesis_id",
    ] {
        for id in ["", "UPPER", "../escape", "空", "-first", &"a".repeat(65)] {
            let mut changed = original.clone();
            *changed.pointer_mut(path).unwrap() = json!(id);
            assert!(decoded(changed).validate(&rules).is_err(), "{path}/{id}");
        }
    }
    let mut duplicate = fixture(2);
    duplicate.families.push(duplicate.families[0].clone());
    assert_eq!(
        duplicate.validate(&rules).unwrap_err().field,
        "validation_family_id"
    );
    duplicate.families[1].family_id = "other".into();
    assert_eq!(
        duplicate.validate(&rules).unwrap_err().field,
        "validation_hypothesis_id"
    );
    let mut duplicate = fixture(2);
    duplicate.families[0].hypotheses[1].hypothesis_id = "hypothesis-00".into();
    assert_eq!(
        duplicate.validate(&rules).unwrap_err().field,
        "validation_hypothesis_id"
    );
    let mut scoped = fixture(1);
    scoped.families[0].hypotheses[0].scope = ValidationHypothesisScope::ScenarioTest {
        scenario_id: "".into(),
    };
    assert_eq!(
        scoped.validate(&rules).unwrap_err().field,
        "validation_hypothesis_scenario"
    );
    scoped.families[0].hypotheses[0].scope = ValidationHypothesisScope::ScenarioTest {
        scenario_id: "a".repeat(64),
    };
    scoped.validate(&rules).unwrap(); // Existence is checked against the actual manifest in1.4b.
}

#[test]
fn primary_contract_preserves_loss_direction_and_nonnegative_original_units() {
    let rules = ValidationRules::baseline();
    for loss in [
        ValidationPrimaryLoss::MeanAbsoluteError,
        ValidationPrimaryLoss::MeanSquaredError,
        ValidationPrimaryLoss::Brier,
        ValidationPrimaryLoss::LogLoss,
    ] {
        let mut request = fixture(1);
        request.families[0].hypotheses[0].loss = loss;
        for minimum in [
            "0",
            "0.0000000000000000000000000001",
            "79228162514264337593543950335",
        ] {
            request.families[0].hypotheses[0].minimum_improvement = minimum.into();
            request.validate(&rules).unwrap();
        }
    }
    let original = serde_json::to_value(fixture(1)).unwrap();
    for (path, value) in [
        ("/families/0/hypotheses/0/loss", "average_precision"),
        ("/families/0/hypotheses/0/loss", "roc_auc"),
        (
            "/families/0/hypotheses/0/direction",
            "candidate_minus_baseline",
        ),
        ("/families/0/hypotheses/0/direction", "absolute_improvement"),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(path).unwrap() = json!(value);
        assert!(
            serde_json::from_value::<ValidationHypothesisPlan>(changed).is_err(),
            "{path}"
        );
    }
    let mut request = fixture(1);
    request.families[0].hypotheses[0].baseline = ValidationComponent::B6;
    assert_eq!(
        request.validate(&rules).unwrap_err().field,
        "validation_hypothesis_contrast"
    );
    request.families[0].hypotheses[0].baseline = ValidationComponent::B0Historical;
    request.validate(&rules).unwrap();
    request.families[0].hypotheses[0].minimum_improvement =
        "-0.0000000000000000000000000001".into();
    assert_eq!(
        request.validate(&rules).unwrap_err().field,
        "validation_minimum_improvement"
    );
}

#[test]
fn exact_decimal_boundaries_reject_rounding_overflow_and_missing_default_thresholds() {
    let rules = ValidationRules::baseline();
    let original = serde_json::to_value(fixture(1)).unwrap();
    for path in [
        "/confidence_level",
        "/families/0/alpha",
        "/families/0/hypotheses/0/minimum_improvement",
    ] {
        for invalid in [
            "",
            "+0.05",
            "01.0",
            "1e-3",
            "NaN",
            "0.",
            ".5",
            "0.00000000000000000000000000001",
            "79228162514264337593543950336",
        ] {
            let mut changed = original.clone();
            *changed.pointer_mut(path).unwrap() = json!(invalid);
            assert!(
                decoded(changed).normalized(&rules).is_err(),
                "{path}: {invalid}"
            );
        }
    }
    for path in ["/confidence_level", "/families/0/alpha"] {
        for invalid in ["0", "-0.000", "-0.1", "1", "1.0000000000000000000000000001"] {
            let mut changed = original.clone();
            *changed.pointer_mut(path).unwrap() = json!(invalid);
            assert!(
                decoded(changed).validate(&rules).is_err(),
                "{path}: {invalid}"
            );
        }
        for valid in [
            "0.0000000000000000000000000001",
            "0.9999999999999999999999999999",
        ] {
            let mut changed = original.clone();
            *changed.pointer_mut(path).unwrap() = json!(valid);
            decoded(changed).validate(&rules).unwrap();
        }
    }
}

#[test]
fn resolution_uses_original_integer_ratios_at_exact_and_display_rounding_boundaries() {
    let rules = ValidationRules::baseline();
    // Independently derived with exact fractions; adjacent 28-digit inputs straddle the true ratio.
    for (count, alpha, permitted) in [
        (1, "0.000975609756", false),
        (1, "0.0009756097560975609756097560", false),
        (1, "0.0009756097560975609756097561", true),
        (41, "0.04", true),
        (41, "0.0399999999999999999999999999", false),
        (64, "0.05", false),
        (64, "0.062439024390", false),
        (64, "0.0624390243902439024390243902", false),
        (64, "0.0624390243902439024390243903", true),
    ] {
        let mut request = fixture(count);
        request.families[0].alpha = alpha.into();
        let before = request.clone();
        let resolution = request.resolutions(&rules).unwrap();
        assert_eq!(resolution.len(), 1);
        let resolution = &resolution[0];
        assert_eq!(resolution.family_id(), "primary");
        assert_eq!(resolution.family_size(), count);
        assert_eq!(resolution.bootstrap_replicates(), 1024);
        assert_eq!(resolution.minimum_adjusted_p(), (count, 1025));
        assert_eq!(
            resolution.alpha(),
            decimal(alpha, "test").unwrap().normalize().to_string()
        );
        assert_eq!(
            resolution.status(),
            if permitted {
                ValidationResolutionStatus::PermitsRejection
            } else {
                ValidationResolutionStatus::InsufficientMonteCarloResolution
            },
            "{count}/{alpha}"
        );
        assert_eq!(request, before);
        let wire = serde_json::to_value(resolution).unwrap();
        assert_eq!(wire["minimum_adjusted_p_numerator"], count);
        assert_eq!(wire["minimum_adjusted_p_denominator"], 1025);
        assert!(wire.get("significant").is_none());
        assert!(wire.get("release_eligible").is_none());
    }
}

#[test]
fn every_registered_family_size_keeps_full_membership_and_independent_family_alpha() {
    let rules = ValidationRules::baseline();
    for count in 1..=64 {
        for (alpha, largest_rejectable) in [
            ("0.05", 51),
            ("0.01", 10),
            ("0.04", 41),
            ("0.0000000000000000000000000001", 0),
            ("0.9999999999999999999999999999", 64),
        ] {
            let mut request = fixture(count);
            request.families[0].alpha = alpha.into();
            let result = request.resolutions(&rules).unwrap();
            assert_eq!(
                result[0].status() == ValidationResolutionStatus::PermitsRejection,
                count <= largest_rejectable,
                "{count}/{alpha}"
            );
            assert_eq!(result[0].family_size(), count);
            assert_eq!(request.families[0].hypotheses.len(), count);
        }
    }
    let mut request = fixture(32);
    let mut other = request.families[0].clone();
    other.family_id = "other".into();
    other.alpha = "0.01".into();
    for h in &mut other.hypotheses {
        h.hypothesis_id.push_str("-other");
    }
    request.families.push(other);
    let result = request.resolutions(&rules).unwrap();
    assert_eq!(
        result
            .iter()
            .map(|r| (r.family_id(), r.family_size(), r.status()))
            .collect::<Vec<_>>(),
        [
            (
                "other",
                32,
                ValidationResolutionStatus::InsufficientMonteCarloResolution
            ),
            ("primary", 32, ValidationResolutionStatus::PermitsRejection),
        ]
    );
}

#[test]
fn budgets_count_all_families_jointly_and_no_rule_or_byte_limit_can_be_normalized_away() {
    let rules = ValidationRules::baseline();
    fixture(64).validate(&rules).unwrap();
    assert_eq!(
        fixture(65).validate(&rules).unwrap_err().code,
        "capacity_exceeded"
    );
    assert_eq!(
        fixture(0).validate(&rules).unwrap_err().field,
        "validation_hypotheses"
    );
    let mut empty = fixture(1);
    empty.families.clear();
    assert_eq!(
        empty.validate(&rules).unwrap_err().field,
        "validation_families"
    );
    let mut many = fixture(1);
    many.families.clear();
    for index in 0..64 {
        let mut family = fixture(1).families.remove(0);
        family.family_id = format!("family-{index:02}");
        family.hypotheses[0].hypothesis_id = format!("hypothesis-{index:02}");
        many.families.push(family);
    }
    many.validate(&rules).unwrap();
    let mut extra = many.families[0].hypotheses[0].clone();
    extra.hypothesis_id = "extra".into();
    many.families[63].hypotheses.push(extra);
    assert_eq!(
        many.validate(&rules).unwrap_err().field,
        "validation_hypotheses"
    );
    many.families.push(fixture(1).families.remove(0));
    assert_eq!(
        many.validate(&rules).unwrap_err().field,
        "validation_families"
    );
    let mut wrong_rules = rules.clone();
    wrong_rules.bootstrap_replicates = 2048;
    assert!(fixture(64).resolutions(&wrong_rules).is_err());
    let mut huge = fixture(1);
    huge.families[0].alpha = "0".repeat(rules.maximum_request_bytes);
    assert_eq!(
        huge.normalized(&rules).unwrap_err().field,
        "validation_hypothesis_bytes"
    );
}
