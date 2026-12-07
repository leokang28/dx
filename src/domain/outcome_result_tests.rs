use super::{
    outcome_access::OutcomeTarget,
    outcome_context::OutcomeContexts,
    outcome_input_tests::fixture,
    outcome_measure::OutcomeStatus,
    outcome_result::calculate_outcomes,
    outcome_rules::OutcomeRules,
    outcome_version::{OutcomeData, OutcomePrevious, OutcomeRevisionKind, OutcomeVersion},
};
use chrono::Duration;
use uuid::Uuid;

fn initial(data: &OutcomeData) -> OutcomeVersion {
    OutcomeVersion {
        kind: OutcomeRevisionKind::Initial,
        previous: None,
        visible_from: data.input.evaluation_as_of,
        correction_known_at: None,
        reason: "synthetic initial replay".into(),
    }
}
#[test]
fn outcome_artifact_is_repeatable_and_rejects_even_rehashed_incorrect_metrics() {
    let data = OutcomeData {
        input: fixture(),
        contexts: OutcomeContexts::default(),
    };
    let version = initial(&data);
    let rules = OutcomeRules::baseline();
    let result = calculate_outcomes(&data, &version, &rules, &mut || Ok(())).unwrap();
    let repeated = calculate_outcomes(&data, &version, &rules, &mut || Ok(())).unwrap();
    assert_eq!(result.content_hash, repeated.content_hash);
    assert_eq!(result.returns.windows.len(), 4);
    assert_eq!(result.observations.len(), 11);
    assert_eq!(result.contexts.len(), 11);
    assert_eq!(result.labels.startup_failed.value, Some(false));
    result.validate_for(&data, &version, &rules).unwrap();
    let read = result.window_at(3, version.visible_from).unwrap();
    assert!(read.eligibility[&OutcomeTarget::AnalysisPriceReturn].temporal_eligible);
    assert!(!read.eligibility[&OutcomeTarget::AnalysisPriceReturn].research_eligible);
    assert!(!read.eligibility[&OutcomeTarget::ExcessReturn].temporal_eligible);
    assert!(result.window_at(2, version.visible_from).is_err());
    let mut forged = result.clone();
    forged.returns.windows[0]
        .analysis_price
        .endpoint_return
        .value = Some("0.5".into());
    forged.content_hash = forged.fingerprint().unwrap();
    assert!(forged.validate_for(&data, &version, &rules).is_err());
    let mut incomplete = result;
    incomplete.contexts.pop();
    incomplete.content_hash = incomplete.fingerprint().unwrap();
    assert!(incomplete.validate_for(&data, &version, &rules).is_err());
}

#[test]
fn outcome_corrections_cannot_borrow_old_metric_or_version_visibility() {
    let data = OutcomeData {
        input: fixture(),
        contexts: OutcomeContexts::default(),
    };
    let rules = OutcomeRules::baseline();
    let old_version = initial(&data);
    let original = calculate_outcomes(&data, &old_version, &rules, &mut || Ok(())).unwrap();
    let mut corrected = data.clone();
    let known = old_version.visible_from + Duration::days(1);
    corrected.input.evaluation_as_of = known;
    corrected.input.days[1].observations[0]
        .quote
        .as_mut()
        .unwrap()
        .raw_close = "106".into();
    let version = OutcomeVersion {
        kind: OutcomeRevisionKind::Correction,
        previous: Some(OutcomePrevious {
            run_id: Uuid::from_u128(100),
            result_hash: original.content_hash.clone(),
            plan_hash: original.plan.content_hash.clone(),
            evaluation_as_of: original.evaluation_as_of,
            visible_from: old_version.visible_from,
            correction_floor: old_version.knowledge_floor(),
        }),
        visible_from: known,
        correction_known_at: Some(known),
        reason: "synthetic corrected source value".into(),
    };
    version
        .validate_transition(&data, &corrected, &rules)
        .unwrap();
    let result = calculate_outcomes(&corrected, &version, &rules, &mut || Ok(())).unwrap();
    assert_eq!(
        result
            .window_at(1, known - Duration::microseconds(1))
            .unwrap_err()
            .code,
        "version_not_visible"
    );
    let read = result.window_at(1, known).unwrap();
    assert_eq!(
        read.window.analysis_price.endpoint_return.value.as_deref(),
        Some("0.02")
    );
    for target in OutcomeTarget::ALL {
        let metric = target.measure(&read.window);
        if metric.status == OutcomeStatus::Observed {
            assert!(metric.required_evidence_available_at.unwrap() >= known);
            assert!(metric.outcome_available_at.unwrap() >= known);
        }
    }
    assert_eq!(
        result.labels.one_day_wonder.outcome_available_at,
        Some(known)
    );
    assert_eq!(
        result.observations[1].mean_residual.outcome_available_at,
        Some(known)
    );
    assert_eq!(
        original
            .window_at(1, old_version.visible_from)
            .unwrap()
            .window
            .analysis_price
            .endpoint_return
            .value
            .as_deref(),
        Some("0")
    );
    assert_ne!(original.content_hash, result.content_hash);
    let mut completion_data = corrected.clone();
    completion_data.input.evaluation_as_of += Duration::hours(1);
    let completion = OutcomeVersion {
        kind: OutcomeRevisionKind::Completion,
        previous: Some(OutcomePrevious {
            run_id: Uuid::from_u128(101),
            result_hash: result.content_hash.clone(),
            plan_hash: result.plan.content_hash.clone(),
            evaluation_as_of: result.evaluation_as_of,
            visible_from: version.visible_from,
            correction_floor: version.knowledge_floor(),
        }),
        visible_from: completion_data.input.evaluation_as_of,
        correction_known_at: None,
        reason: "synthetic completion after correction".into(),
    };
    completion
        .validate_transition(&corrected, &completion_data, &rules)
        .unwrap();
    let completed =
        calculate_outcomes(&completion_data, &completion, &rules, &mut || Ok(())).unwrap();
    assert!(
        completed.returns.windows[0]
            .analysis_price
            .endpoint_return
            .required_evidence_available_at
            .unwrap()
            >= known
    );
    assert!(
        completed
            .labels
            .one_day_wonder
            .outcome_available_at
            .unwrap()
            >= known
    );
}

#[test]
fn outcome_later_queries_do_not_mature_old_pending_versions_or_grant_research_eligibility() {
    let mut data = OutcomeData {
        input: fixture(),
        contexts: OutcomeContexts::default(),
    };
    data.input.evaluation_as_of = data.input.days[1].report.as_ref().unwrap().as_of;
    data.input.days.truncate(2);
    let version = initial(&data);
    let result =
        calculate_outcomes(&data, &version, &OutcomeRules::baseline(), &mut || Ok(())).unwrap();
    assert_eq!(
        result
            .window_at(1, version.visible_from - Duration::microseconds(1))
            .unwrap_err()
            .code,
        "version_not_visible"
    );
    let later = result
        .window_at(10, version.visible_from + Duration::days(30))
        .unwrap();
    assert_eq!(
        later.window.analysis_price.endpoint_return.status,
        OutcomeStatus::Pending
    );
    assert!(
        later
            .eligibility
            .values()
            .all(|e| !e.temporal_eligible && !e.research_eligible)
    );
    assert_eq!(result.labels.startup_failed.value, None);
}
