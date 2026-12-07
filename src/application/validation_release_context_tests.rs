use super::*;
use crate::application::{
    validation_release_matrix::{
        ValidationReleaseRollingGap as R, ValidationReleaseStratumGap as T,
    },
    validation_release_sources::{ValidationModelGap as M, ValidationSourceGap as S},
    validation_sensitivity::ValidationSensitivityAssessment as A,
};

#[test]
fn source_restrictions_preserve_each_original_gap_including_optional_b3_limitations() {
    for (gap, expected) in [
        (S::OriginalSourceFailed, State::Failed),
        (S::ExploratorySource, State::Exploratory),
        (S::SyntheticEvidence, State::Unsupported),
        (S::OriginalSourceNotResearchEligible, State::NotMet),
        (S::LimitedFeatureScope, State::Unsupported),
    ] {
        assert_eq!(rules::source(&[gap]), expected);
    }
    let gaps = [
        S::ExploratorySource,
        S::SyntheticEvidence,
        S::OriginalSourceNotResearchEligible,
        S::LimitedFeatureScope,
    ];
    let (state, reasons) = rules::facts(rules::source(&gaps), "source-0", &gaps).unwrap();
    assert_eq!(state, State::Exploratory);
    assert_eq!(
        reasons
            .iter()
            .map(|r| r.reason.as_str())
            .collect::<Vec<_>>(),
        [
            "\"exploratory_source\"",
            "\"synthetic_evidence\"",
            "\"original_source_not_research_eligible\"",
            "\"limited_feature_scope\""
        ]
    );
    assert_eq!(rules::source(&[]), State::Met);
}
#[test]
fn model_numerical_failure_shortfall_and_unselected_are_distinct_without_dropping_other_gaps() {
    for (gap, state) in [
        (M::NoTrainingSamples, State::Insufficient),
        (M::HistoricalControlUnavailable, State::Insufficient),
        (M::HistoricalNumericalFailure, State::Failed),
        (M::TrainingExcluded, State::NotMet),
        (M::TrainingNumericalFailure, State::Failed),
        (M::NoFittedCandidate, State::Insufficient),
        (M::NoSelectedCandidate, State::Unselected),
        (M::TuningNumericalFailure, State::Failed),
        (M::OriginalBatchNumericalFailure, State::Failed),
    ] {
        assert_eq!(rules::model(&[gap]), state);
    }
    let gaps = [
        M::TrainingExcluded,
        M::NoFittedCandidate,
        M::NoSelectedCandidate,
        M::OriginalBatchNumericalFailure,
    ];
    let (state, reasons) = rules::facts(rules::model(&gaps), "model", &gaps).unwrap();
    assert_eq!(state, State::Failed);
    assert_eq!(reasons.len(), 4);
    assert_eq!(reasons[1].reason, "\"no_fitted_candidate\"");
    assert_eq!(reasons[2].reason, "\"no_selected_candidate\"");
    assert_eq!(rules::model(&[]), State::Met);
}
#[test]
fn actual_terminal_states_are_not_waiting_unknown_or_zero_population() {
    assert_eq!(rules::terminal("failed").unwrap(), State::Failed);
    assert_eq!(rules::terminal("cancelled").unwrap(), State::Cancelled);
    for state in ["succeeded", "running", "retry_wait", "", "unknown"] {
        assert!(rules::terminal(state).is_err());
    }
    for (assessment, expected) in [
        (A::OriginalSource, State::Met),
        (A::ThresholdReusesOriginal, State::Met),
        (A::TrainingWindowChanged, State::Met),
        (A::RegisteredModelRulesChanged, State::Met),
        (A::FailedOriginalSources, State::Failed),
        (A::NoAlternativeSelected, State::Unselected),
        (A::ModelVersionSensitivityUnavailable, State::Unsupported),
    ] {
        assert_eq!(rules::scenario(assessment), expected);
    }
}
#[test]
fn missing_graph_unknown_history_and_empty_represented_strata_are_not_success() {
    for (gap, state) in [
        (T::UnsupportedOriginalHistory, State::Unsupported),
        (T::IncompleteOriginalSources, State::Unknown),
        (T::CompleteDependencyCountsUnavailable, State::Unknown),
        (T::NoRepresentedRows, State::Insufficient),
    ] {
        assert_eq!(rules::stratum(&[gap]), state);
    }
    let gaps = [
        T::UnsupportedOriginalHistory,
        T::CompleteDependencyCountsUnavailable,
    ];
    let (state, reasons) = rules::facts(rules::stratum(&gaps), "stratum", &gaps).unwrap();
    assert_eq!(state, State::Unsupported);
    assert_eq!(reasons.len(), 2);
    assert_eq!(rules::stratum(&[]), State::Met);
    assert_eq!(
        rules::rolling(&[R::CompleteAuditUnavailable]),
        State::Unknown
    );
    assert_eq!(rules::rolling(&[R::FinalHoldoutInFitting]), State::NotMet);
    assert_eq!(rules::rolling(&[]), State::Met);
}
#[test]
fn builder_rejects_false_success_and_keeps_optional_negative_evidence() {
    let hash = "a".repeat(64);
    let mut b = Builder {
        gates: vec![],
        held: 0,
        bytes: 0,
        visits: 0,
        check: &|| Ok(()),
    };
    for (state, reasons, unavailable) in [
        (State::Met, vec![], true),
        (State::Unknown, vec![], false),
        (
            State::Met,
            rules::missing(State::Failed, "s", "failed").1,
            false,
        ),
    ] {
        assert!(
            b.fact(
                Kind::ModelReadiness,
                "s".into(),
                true,
                &hash,
                (state, reasons),
                unavailable
            )
            .is_err()
        );
        assert!(b.gates.is_empty());
    }
    b.fact(
        Kind::ModelReadiness,
        "s".into(),
        false,
        &hash,
        rules::missing(State::Unselected, "s", "no_alternative_selected"),
        true,
    )
    .unwrap();
    assert_eq!(b.gates.len(), 1);
    assert!(!b.gates[0].required);
    assert!(matches!(
        b.gates[0].evidence,
        ValidationContextGateEvidence::Unavailable {
            state: State::Unselected,
            ..
        }
    ));
}
#[test]
fn builder_cancellation_byte_and_visit_failures_do_not_append_partial_gates() {
    let hash = "a".repeat(64);
    let cancelled = || Err(DomainError::new("cancelled", "context", "cancelled").into());
    let ok = || Ok(());
    for (held, visits, check, code) in [
        (0, 0, &cancelled as Check<'_>, "cancelled"),
        (usize::MAX, 0, &ok as Check<'_>, "capacity_exceeded"),
        (
            0,
            ValidationRules::baseline().maximum_visits,
            &ok as Check<'_>,
            "capacity_exceeded",
        ),
    ] {
        let mut b = Builder {
            gates: vec![],
            held,
            bytes: 0,
            visits,
            check,
        };
        assert_eq!(
            b.fact(
                Kind::ModelReadiness,
                "s".into(),
                true,
                &hash,
                (State::Met, vec![]),
                false
            )
            .unwrap_err()
            .code(),
            code
        );
        assert!(b.gates.is_empty());
    }
}
