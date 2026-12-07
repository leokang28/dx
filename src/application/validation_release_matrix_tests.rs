//! Synthetic classification rules only; actual proof and graph binding use existing PG consumers.
use super::*;
use crate::application::validation_strata_inventory::{
    ValidationStrataCounts, ValidationStrataDenominators,
};
use rules::*;

#[test]
fn each_sensitivity_kind_requires_its_own_actual_parameter_change() {
    use ValidationSensitivityKind as K;
    for (kind, expected) in [
        (K::Threshold, Assessment::ThresholdReusesOriginal),
        (K::TrainingWindow, Assessment::TrainingWindowChanged),
        (K::ModelVersion, Assessment::RegisteredModelRulesChanged),
    ] {
        for actual in [
            Assessment::OriginalSource,
            Assessment::ThresholdReusesOriginal,
            Assessment::TrainingWindowChanged,
            Assessment::RegisteredModelRulesChanged,
            Assessment::FailedOriginalSources,
            Assessment::NoAlternativeSelected,
            Assessment::ModelVersionSensitivityUnavailable,
        ] {
            assert_eq!(verified_change(kind, actual), actual == expected);
        }
    }
}

#[test]
fn coverage_retains_failed_and_unselected_scenarios_without_inventing_changes() {
    let mut row = coverage(ValidationSensitivityKind::ModelVersion);
    finish_coverage(&mut row);
    assert_eq!(
        row.gap,
        Some(ValidationSensitivityCoverageGap::NoDeclaredScenario)
    );
    row.scenario_indices = vec![2, 5];
    finish_coverage(&mut row);
    assert_eq!(
        row.gap,
        Some(ValidationSensitivityCoverageGap::NoVerifiedParameterChange)
    );
    row.verified_parameter_change_indices.push(5);
    finish_coverage(&mut row);
    assert_eq!(row.gap, None);
    assert_eq!(row.scenario_indices, [2, 5]);
    assert_eq!(row.verified_parameter_change_indices, [5]);
}

#[test]
fn all_required_strata_are_annotations_and_unknown_numeric_buckets_stay_independent() {
    let expected = [
        (Dimension::Market, Band::Low, Required::MarketLow),
        (Dimension::Market, Band::Middle, Required::MarketMiddle),
        (Dimension::Market, Band::High, Required::MarketHigh),
        (Dimension::Liquidity, Band::Low, Required::LiquidityLow),
        (
            Dimension::Liquidity,
            Band::Middle,
            Required::LiquidityMiddle,
        ),
        (Dimension::Liquidity, Band::High, Required::LiquidityHigh),
        (
            Dimension::HistoricalRegime,
            Band::Unknown,
            Required::HistoricalRegime,
        ),
        (
            Dimension::HistoricalIndustry,
            Band::Unknown,
            Required::HistoricalIndustry,
        ),
    ];
    for (dimension, band, required) in expected {
        assert_eq!(requirement(dimension, band), Some(required));
    }
    assert_eq!(requirement(Dimension::Market, Band::Unknown), None);
    assert_eq!(requirement(Dimension::Liquidity, Band::Unknown), None);
}

fn bucket(availability: Availability, n: Option<usize>) -> ValidationStrataBucket {
    let mut original = ValidationStrataDenominators::default();
    original.rows.registered = n.unwrap_or(3);
    original.rows.unknown_labels = original.rows.registered;
    original.members = 7;
    original
        .missing_member_reasons
        .insert("synthetic_original_gap".into(), 4);
    ValidationStrataBucket {
        dimension: Dimension::Market,
        band: Band::Low,
        availability,
        counts: ValidationStrataCounts {
            physical: original.clone(),
            represented: n.map(|_| original),
            dependencies: None,
        },
    }
}

#[test]
fn original_classified_counts_do_not_become_metric_eligibility() {
    let original = bucket(Availability::ClassifiedOriginalRows, Some(9));
    let before = content_hash(&original).unwrap();
    let required = stratum(&original, &[Required::MarketLow]);
    assert_eq!(required.required, Some(Required::MarketLow));
    assert!(required.gaps.is_empty());
    assert_eq!(
        required
            .original
            .counts
            .represented
            .as_ref()
            .unwrap()
            .rows
            .unknown_labels,
        9
    );
    assert_eq!(
        required.original.counts.physical.missing_member_reasons["synthetic_original_gap"],
        4
    );
    let optional = stratum(&original, &[Required::MarketHigh]);
    assert_eq!(optional.required, None);
    assert!(std::ptr::eq(optional.original, &original));
    assert_eq!(content_hash(&original).unwrap(), before);
}

#[test]
fn empty_classified_unsupported_history_and_incomplete_sources_remain_distinct() {
    let empty = bucket(Availability::ClassifiedOriginalRows, Some(0));
    assert_eq!(
        stratum(&empty, &[]).gaps,
        [ValidationReleaseStratumGap::NoRepresentedRows]
    );
    let mut unsupported = bucket(Availability::UnsupportedOriginalHistory, Some(0));
    unsupported.dimension = Dimension::HistoricalIndustry;
    unsupported.band = Band::Unknown;
    let value = stratum(&unsupported, &[Required::HistoricalIndustry]);
    assert_eq!(value.required, Some(Required::HistoricalIndustry));
    assert_eq!(
        value.gaps,
        [ValidationReleaseStratumGap::UnsupportedOriginalHistory]
    );
    let mut failed = bucket(Availability::IncompleteOriginalSources, None);
    failed.dimension = Dimension::HistoricalIndustry;
    failed.band = Band::Unknown;
    let value = stratum(&failed, &[Required::HistoricalIndustry]);
    assert_eq!(
        value.gaps,
        [
            ValidationReleaseStratumGap::IncompleteOriginalSources,
            ValidationReleaseStratumGap::CompleteDependencyCountsUnavailable,
        ]
    );
    assert!(value.original.counts.represented.is_none());
    assert_eq!(value.original.counts.physical.rows.registered, 3);
    unsupported.counts.represented = None;
    assert_eq!(
        stratum(&unsupported, &[Required::HistoricalIndustry]).gaps,
        [
            ValidationReleaseStratumGap::UnsupportedOriginalHistory,
            ValidationReleaseStratumGap::CompleteDependencyCountsUnavailable,
        ]
    );
}

#[test]
fn unknown_and_excluded_fitting_declarations_do_not_prove_actual_leakage() {
    let mut counts = ValidationRollingSourceCounts {
        registered_rows: 9,
        fitting_rows: 7,
        reused_train_rows: 7,
        eligible_reused_train_rows: 2,
        unknown_reused_train_rows: 3,
        excluded_reused_train_rows: 2,
        final_holdout_fitting_rows: 0,
    };
    let value = rolling(1, Some(&counts));
    assert!(value.gaps.is_empty());
    assert!(std::ptr::eq(value.original.unwrap(), &counts));
    counts.final_holdout_fitting_rows = 1;
    assert_eq!(
        rolling(1, Some(&counts)).gaps,
        [ValidationReleaseRollingGap::FinalHoldoutInFitting]
    );
    let absent = rolling(1, None);
    assert!(absent.original.is_none());
    assert_eq!(
        absent.gaps,
        [ValidationReleaseRollingGap::CompleteAuditUnavailable]
    );
    assert!(
        rolling(0, Some(&ValidationRollingSourceCounts::default()))
            .gaps
            .is_empty()
    );
}

#[test]
fn source_selection_mode_is_not_inferred_from_parameter_change_or_success() {
    let manifest = crate::application::validation_manifest::tests::fixture();
    let registered = &manifest.scenarios[0].evaluation;
    assert!(!retrospective(registered));
    let review = ValidationScenarioKind::Main {
        source: Box::new(crate::application::validation_manifest::tests::original(1)),
    };
    assert!(retrospective(&review));
    assert_eq!(kind(&review), None);
    let unselected = ValidationScenarioKind::ModelVersion {
        main_scenario_id: "main".into(),
        alternative: ValidationModelAlternative::NoAlternativeSelected {},
    };
    assert!(!retrospective(&unselected));
    assert_eq!(
        kind(&unselected),
        Some(ValidationSensitivityKind::ModelVersion)
    );
}

#[test]
fn complete_local_classification_survives_an_unavailable_protocol_dependency_graph() {
    // A different sensitivity source failed. This actual main scope still has complete
    // classification, while protocol-wide representatives/groups are deliberately unknown.
    let original = bucket(Availability::ClassifiedOriginalRows, None);
    let before = content_hash(&original).unwrap();
    let value = stratum(&original, &[Required::MarketLow]);
    assert_eq!(value.required, Some(Required::MarketLow));
    assert_eq!(
        value.original.availability,
        Availability::ClassifiedOriginalRows
    );
    assert_eq!(value.original.counts.physical.rows.registered, 3);
    assert!(value.original.counts.represented.is_none());
    assert!(value.original.counts.dependencies.is_none());
    assert_eq!(
        value.gaps,
        [ValidationReleaseStratumGap::CompleteDependencyCountsUnavailable]
    );
    assert!(
        !value
            .gaps
            .contains(&ValidationReleaseStratumGap::NoRepresentedRows)
    );
    assert_eq!(content_hash(&original).unwrap(), before);
}
