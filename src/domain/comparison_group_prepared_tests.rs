use super::*;
use crate::domain::state_inputs::encoded_size;

fn equivalent(input: &ComparisonGroupInput, inventory: &Inventory) {
    let rules = ComparisonRules::baseline();
    let prepared = PreparedGroupWindow::new(
        &input.context,
        input.window.as_ref().unwrap(),
        inventory,
        &rules,
        rules.maximum_frozen_bytes,
    )
    .unwrap();
    let old = group_features(input, inventory, &rules).unwrap();
    let actual = prepared.features(&input.observation).unwrap();
    assert_eq!(actual, old);
    assert_eq!(
        serde_json::to_vec(&actual).unwrap(),
        serde_json::to_vec(&old).unwrap()
    );
    assert_eq!(
        prepared.retained_bytes(),
        encoded_size(&prepared.memo, rules.maximum_frozen_bytes).unwrap()
    );
    assert_eq!(
        serde_json::to_vec(input).unwrap(),
        serde_json::to_vec(&GroupInputView::from(input)).unwrap()
    );
}

#[test]
fn comparison_prepared_groups_preserve_all_matches_original_audits_and_multiple_candidates() {
    let (mut input, inventory) = fixture();
    equivalent(&input, &inventory);
    let rules = ComparisonRules::baseline();
    let window = input.window.clone().unwrap();
    let context = input.context.clone();
    let prepared = PreparedGroupWindow::new(
        &context,
        &window,
        &inventory,
        &rules,
        rules.maximum_frozen_bytes,
    )
    .unwrap();
    for members in [
        vec!["TEST.000001.SZ".into()],
        vec!["TEST.000005.SZ".into()],
        vec![],
    ] {
        input.observation.members = members;
        assert_eq!(
            prepared.features(&input.observation).unwrap(),
            group_features(&input, &inventory, &rules).unwrap()
        );
    }
    group_origin(&mut input);
    assert_eq!(
        prepared.features(&input.observation).unwrap(),
        group_features(&input, &inventory, &rules).unwrap()
    );
}

#[test]
fn comparison_prepared_groups_preserve_incomplete_empty_untested_and_missing_residuals() {
    for case in 0..7 {
        let (mut input, inventory) = fixture();
        match case {
            0 => input.observation.members.clear(),
            1 => input.window.as_mut().unwrap().complete_inventory = false,
            2 => input.window.as_mut().unwrap().member_features = None,
            3 => {
                input
                    .window
                    .as_mut()
                    .unwrap()
                    .member_features
                    .as_mut()
                    .unwrap()[0]
                    .residuals
                    .last_mut()
                    .unwrap()
                    .z = None
            }
            4 => {
                let window = input.window.as_mut().unwrap();
                window.groups.clear();
                window.expected_groups = 0;
                window.member_features = Some(vec![]);
                refresh(&mut input, &inventory);
            }
            5 => make_untested(&mut input, &inventory),
            6 => input.observation.members = vec!["TEST.000005.SZ".into()],
            _ => unreachable!(),
        }
        equivalent(&input, &inventory);
    }
    let (mut input, mut inventory) = fixture();
    source_change(&mut input, &mut inventory, |source| {
        source.known_at = TimeEvidence::Missing {
            reason: "not_observed".into(),
        }
    });
    equivalent(&input, &inventory);
}

#[test]
fn comparison_prepared_groups_reject_corruption_even_when_no_candidate_matches() {
    for case in 0..5 {
        let (mut input, inventory) = fixture();
        input.observation.members = vec!["TEST.000005.SZ".into()];
        let window = input.window.as_mut().unwrap();
        match case {
            0 => {
                window.member_features.as_mut().unwrap()[0].residuals[0].z =
                    Some("not-a-number".into())
            }
            1 => {
                window.member_features.as_mut().unwrap().pop();
            }
            2 => window.groups[0].density = "0.001".into(),
            3 => window.projection.observations.clear(),
            4 => window.graph.null.maxima[0] = "2".into(),
            _ => unreachable!(),
        }
        let rules = ComparisonRules::baseline();
        let error = group_features(&input, &inventory, &rules).unwrap_err();
        let prepared = PreparedGroupWindow::new(
            &input.context,
            input.window.as_ref().unwrap(),
            &inventory,
            &rules,
            rules.maximum_frozen_bytes,
        );
        match prepared {
            Ok(_) => panic!("unmatched corruption authorized"),
            Err(actual) => assert_eq!((actual.code, actual.field), (error.code, error.field)),
        }
    }
}

#[test]
fn comparison_prepared_groups_bind_each_original_observation_and_context() {
    let (mut input, inventory) = fixture();
    group_origin(&mut input);
    let rules = ComparisonRules::baseline();
    let prepared = PreparedGroupWindow::new(
        &input.context,
        input.window.as_ref().unwrap(),
        &inventory,
        &rules,
        rules.maximum_frozen_bytes,
    )
    .unwrap();
    for case in 0..3 {
        let mut observation = input.observation.clone();
        match case {
            0 => {
                observation.members.pop();
            }
            1 => observation.source_observation_ids = vec![content_hash(&"wrong-row").unwrap()],
            2 => observation.omitted_name_hints = 1,
            _ => unreachable!(),
        }
        let mut original = input.clone();
        original.observation = observation.clone();
        assert_eq!(
            prepared.features(&observation).unwrap_err().field,
            group_features(&original, &inventory, &rules)
                .unwrap_err()
                .field
        );
    }
    for case in 0..2 {
        let mut context = input.context.clone();
        if case == 0 {
            context.trigger_at += Duration::days(1);
        } else {
            context.mode = Mode::StrictLive;
        }
        assert!(
            PreparedGroupWindow::new(
                &context,
                input.window.as_ref().unwrap(),
                &inventory,
                &rules,
                rules.maximum_frozen_bytes
            )
            .is_err()
        );
    }
}

#[test]
fn comparison_prepared_groups_charge_memo_and_hash_workspace_before_publication() {
    let (input, inventory) = fixture();
    let rules = ComparisonRules::baseline();
    let window = input.window.as_ref().unwrap();
    let prepared = PreparedGroupWindow::new(
        &input.context,
        window,
        &inventory,
        &rules,
        rules.maximum_frozen_bytes,
    )
    .unwrap();
    for maximum in [
        0,
        1,
        prepared.retained_bytes() - 1,
        rules.maximum_sample_bytes,
    ] {
        match PreparedGroupWindow::new(&input.context, window, &inventory, &rules, maximum) {
            Ok(_) => panic!("unfunded prepared window"),
            Err(error) => assert_eq!(error.code, "capacity_exceeded"),
        }
    }
}

#[test]
fn comparison_prepared_groups_cancellation_keeps_no_partial_window() {
    let (input, inventory) = fixture();
    let rules = ComparisonRules::baseline();
    // Entry, complete validation, both groups, and final publication boundaries.
    for stop in 1..=5 {
        let calls = std::cell::Cell::new(0);
        let result = PreparedGroupWindow::prepare_checked(
            &input.context,
            input.window.as_ref().unwrap(),
            &inventory,
            &rules,
            rules.maximum_frozen_bytes,
            || {
                calls.set(calls.get() + 1);
                if calls.get() == stop {
                    Err(crate::application::error::AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            },
        );
        assert!(matches!(
            result,
            Err(crate::application::error::AppError::WorkTimeout)
        ));
        assert_eq!(calls.get(), stop);
    }
}
