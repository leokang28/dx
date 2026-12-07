use super::{
    outcome_input_tests::fixture, outcome_labels::derive_labels, outcome_measure::OutcomeStatus,
    outcome_returns::calculate_returns, outcome_rules::OutcomeRules,
};

#[test]
fn outcome_operational_flags_use_registered_coordinate_thresholds_and_keep_continuous_values() {
    let mut input = fixture();
    let rules = OutcomeRules::baseline();
    for row in &mut input.days[1].observations {
        row.quote.as_mut().unwrap().raw_close = "102".into();
    }
    let returns = calculate_returns(&input, &rules, &mut || Ok(())).unwrap();
    let labels = derive_labels(&returns, &rules).unwrap();
    assert_eq!(labels.one_day_wonder.value, Some(true));
    assert_eq!(labels.startup_failed.value, Some(false));
    assert_eq!(labels.basis, "analysis_price_not_total_return");
    assert_eq!(labels.validation_status, "unvalidated_research_parameters");
    assert_eq!(
        returns.windows[0]
            .analysis_price
            .endpoint_return
            .value
            .as_deref(),
        Some("0.02")
    );
    assert_eq!(
        labels.one_day_wonder.outcome_available_at,
        returns.windows[1]
            .analysis_price
            .endpoint_return
            .outcome_available_at
    );
    for row in &mut input.days[3].observations {
        row.quote.as_mut().unwrap().raw_close = "98".into();
    }
    let returns = calculate_returns(&input, &rules, &mut || Ok(())).unwrap();
    let labels = derive_labels(&returns, &rules).unwrap();
    assert_eq!(labels.startup_failed.value, Some(true));
    assert_eq!(labels.one_day_wonder.value, Some(true));
    for row in &mut input.days[1].observations {
        row.quote.as_mut().unwrap().raw_close = "101.9999999999".into();
    }
    assert_eq!(
        derive_labels(
            &calculate_returns(&input, &rules, &mut || Ok(())).unwrap(),
            &rules
        )
        .unwrap()
        .one_day_wonder
        .value,
        Some(false)
    );
}

#[test]
fn outcome_unknown_and_immature_prerequisites_never_become_negative_flags() {
    let mut input = fixture();
    let rules = OutcomeRules::baseline();
    input.days[1].observations[0].quote = None;
    let returns = calculate_returns(&input, &rules, &mut || Ok(())).unwrap();
    let labels = derive_labels(&returns, &rules).unwrap();
    assert_eq!(labels.one_day_wonder.value, None);
    assert_eq!(labels.one_day_wonder.outcome_available_at, None);
    assert_eq!(labels.startup_failed.value, Some(false));
    assert_eq!(
        returns.windows[1].analysis_price.endpoint_return.status,
        OutcomeStatus::Observed
    );
    input.evaluation_as_of = input.days[1].report.as_ref().unwrap().as_of;
    input.days.truncate(2);
    let returns = calculate_returns(&input, &rules, &mut || Ok(())).unwrap();
    let labels = derive_labels(&returns, &rules).unwrap();
    assert_eq!(labels.startup_failed.value, None);
    assert_eq!(labels.one_day_wonder.value, None);
    assert!(
        labels
            .startup_failed
            .reasons
            .iter()
            .any(|r| r == "horizon_3_not_observed")
    );
    let mut corrupt = returns;
    corrupt.windows.swap(0, 1);
    assert!(derive_labels(&corrupt, &rules).is_err());
}
