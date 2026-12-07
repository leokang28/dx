use super::*;
use crate::domain::state_inputs::encoded_size;

/// Original hand-checked scenarios also exercise the prepared path, including
/// complete-zero, partial sources, repeated observations and all polarity counts.
pub(super) fn equivalent(
    input: &ComparisonLinkInput,
    inv: &Inventory,
    expected: &ComparisonLinkFeatures,
) {
    let Some(window) = &input.window else { return };
    let rules = ComparisonRules::baseline();
    let prepared = PreparedLinkWindow::new(
        &input.context,
        window,
        inv,
        &rules,
        rules.maximum_frozen_bytes,
    )
    .unwrap();
    let actual = prepared.features(&input.observation).unwrap();
    assert_eq!(
        serde_json::to_vec(&actual).unwrap(),
        serde_json::to_vec(expected).unwrap()
    );
    assert_eq!(
        prepared.retained_bytes(),
        encoded_size(&prepared.memo, rules.maximum_frozen_bytes).unwrap()
    );
    assert_eq!(
        serde_json::to_vec(input).unwrap(),
        serde_json::to_vec(&LinkInputView::from(input)).unwrap()
    );
}

#[test]
fn comparison_prepared_links_bind_every_origin_and_preserve_complete_audits() {
    let (input, inv) = fixture();
    let rules = ComparisonRules::baseline();
    let prepared = PreparedLinkWindow::new(
        &input.context,
        input.window.as_ref().unwrap(),
        &inv,
        &rules,
        rules.maximum_frozen_bytes,
    )
    .unwrap();
    for observation in &input.window.as_ref().unwrap().observations {
        let mut changed = input.clone();
        changed.observation.origin = observation.content.origin().clone();
        original(&mut changed);
        let expected = link_features(&changed, &inv, &rules).unwrap();
        assert_eq!(
            serde_json::to_vec(&prepared.features(&changed.observation).unwrap()).unwrap(),
            serde_json::to_vec(&expected).unwrap()
        );
    }
}

#[test]
fn comparison_prepared_links_do_not_authorize_changed_members_ids_hints_or_origin() {
    let (input, inv) = fixture();
    let rules = ComparisonRules::baseline();
    let prepared = PreparedLinkWindow::new(
        &input.context,
        input.window.as_ref().unwrap(),
        &inv,
        &rules,
        rules.maximum_frozen_bytes,
    )
    .unwrap();
    for case in 0..4 {
        let mut changed = input.clone();
        match case {
            0 => {
                changed.observation.members.pop();
            }
            1 => {
                changed.observation.source_observation_ids =
                    vec![hash("other-original-observation")]
            }
            2 => changed.observation.omitted_name_hints += 1,
            3 => {
                changed.observation.origin = ThemeOrigin::NewsEvent {
                    event_id: hash("not-in-original"),
                }
            }
            _ => unreachable!(),
        }
        let old = link_features(&changed, &inv, &rules).unwrap_err();
        let actual = prepared.features(&changed.observation).unwrap_err();
        assert_eq!(actual.field, "comparison_link_original_observation");
        assert_eq!((actual.code, actual.field), (old.code, old.field));
    }
}

#[test]
fn comparison_prepared_links_validate_unrelated_rows_and_reject_rehashed_corruption() {
    for case in 0..4 {
        let (mut input, mut inv) = fixture();
        match case {
            0 => {
                let w = input.window.as_mut().unwrap();
                let row = w
                    .links
                    .iter_mut()
                    .find(|l| l.evidence.link_kind == LinkKind::TradingLink)
                    .unwrap();
                assert_ne!(row.evidence.origin, input.observation.origin);
                row.evidence.support = EvidenceSupport::Supports;
                forge(&mut input, &mut inv);
            }
            1 => {
                mutate_business(&mut input, |link| link.observed_at += Duration::days(1));
                forge(&mut input, &mut inv);
            }
            2 => {
                input.window.as_mut().unwrap().links.pop();
                // Physical inventory is incomplete even though a caller recomputes its source hash.
                bind(&mut input, &mut inv);
            }
            3 => {
                let w = input.window.as_mut().unwrap();
                w.run.prepared_hash = hash("forged-output-manifest");
                w.run.content_hash = Some(w.run.prepared_hash.clone());
                bind(&mut input, &mut inv);
            }
            _ => unreachable!(),
        }
        let rules = ComparisonRules::baseline();
        let old = link_features(&input, &inv, &rules).unwrap_err();
        match PreparedLinkWindow::new(
            &input.context,
            input.window.as_ref().unwrap(),
            &inv,
            &rules,
            rules.maximum_frozen_bytes,
        ) {
            Ok(_) => panic!("incomplete or corrupt original window authorized"),
            Err(actual) => assert_eq!((actual.code, actual.field), (old.code, old.field)),
        }
    }
}

#[test]
fn comparison_prepared_links_preserve_missing_reason_precedence_for_unmapped_targets() {
    for case in 0..4 {
        let (mut input, mut inv) = fixture();
        let w = input.window.as_mut().unwrap();
        w.links
            .retain(|row| row.evidence.origin != input.observation.origin);
        w.observed_news_links = None;
        if case == 1 || case == 3 {
            w.complete_inventory = false;
        }
        seal(&mut input, &mut inv);
        original(&mut input);
        assert!(input.observation.members.is_empty());
        if case == 2 || case == 3 {
            let w = input.window.as_mut().unwrap();
            let mut source = inv.remove(&w.source).unwrap();
            source.known_at = TimeEvidence::Missing {
                reason: "unknown_derived_time".into(),
            };
            w.source = source.fingerprint().unwrap();
            inv.insert(w.source.clone(), source);
        }
        let expected = match case {
            0 => "link_target_members_missing",
            1 | 3 => "original_link_inventory_incomplete",
            2 => "link_source_time_unknown",
            _ => unreachable!(),
        };
        let out = compute(&input, &inv);
        missing(&out, &[0, 1, 2, 3, 4, 5, 6, 7, 8], expected);
    }
}

#[test]
fn comparison_prepared_links_exact_budget_covers_multibyte_origins_and_hint_growth() {
    let (mut input, mut inv) = fixture();
    let w = input.window.as_mut().unwrap();
    for index in 0..w.observations.len() {
        let previous = &w.observations[index];
        let ThemeObservation::Business { link } = &previous.content else {
            continue;
        };
        let mut link = link.clone();
        if let ThemeOrigin::BusinessTarget { namespace, .. } = &mut link.origin {
            *namespace = "synthetic-中文命名空间".into();
        }
        let replacement =
            ThemeObservationRow::new(ThemeObservation::Business { link: link.clone() }).unwrap();
        for row in &mut w.links {
            if row.observation_id == previous.id {
                row.observation_id = replacement.id.clone();
                row.evidence = link.clone();
            }
        }
        w.observations[index] = replacement;
    }
    let hint = w
        .links
        .iter()
        .find(|row| row.evidence.quality == EvidenceQuality::CurrentNameHint)
        .unwrap()
        .clone();
    for index in 10..30 {
        let mut row = hint.clone();
        if let ThemeEvidenceRef::News { entity_index, .. } = &mut row.evidence.evidence {
            *entity_index = index;
        }
        w.links.push(row);
    }
    seal(&mut input, &mut inv);
    original(&mut input);
    assert!(input.observation.omitted_name_hints >= 20);
    compute(&input, &inv);
    let rules = ComparisonRules::baseline();
    let window = input.window.as_ref().unwrap();
    let prepared = PreparedLinkWindow::new(
        &input.context,
        window,
        &inv,
        &rules,
        rules.maximum_frozen_bytes,
    )
    .unwrap();
    assert!(
        serde_json::to_string(&prepared.memo)
            .unwrap()
            .contains("中文命名空间")
    );
    for maximum in [0, 1, prepared.retained_bytes() - 1] {
        match PreparedLinkWindow::new(&input.context, window, &inv, &rules, maximum) {
            Ok(_) => panic!("unfunded binding memo"),
            Err(error) => assert_eq!(error.code, "capacity_exceeded"),
        }
    }
    let mut future = input.context.clone();
    future.trigger_at += Duration::days(1);
    assert!(
        PreparedLinkWindow::new(&future, window, &inv, &rules, rules.maximum_frozen_bytes).is_err()
    );
}

#[test]
fn comparison_prepared_links_cancel_before_and_during_complete_binding_index() {
    let (input, inv) = fixture();
    let rules = ComparisonRules::baseline();
    let window = input.window.as_ref().unwrap();
    let calls_expected = 3 + window.observations.len() + window.links.len();
    for stop in [
        1,
        2,
        3,
        2 + window.observations.len(),
        3 + window.observations.len(),
        calls_expected,
    ] {
        let calls = std::cell::Cell::new(0);
        let result = PreparedLinkWindow::prepare_checked(
            &input.context,
            window,
            &inv,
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
