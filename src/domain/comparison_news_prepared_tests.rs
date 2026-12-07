//! Regression contracts for sharing an immutable window across different observations.
use super::*;

#[test]
fn comparison_b4_prepared_window_keeps_all_fields_hashes_and_different_observations() {
    let (input, inventory) = fixture(&[
        "000001.SZ签订订单1亿元。",
        "000001.SZ净利润下降20%。",
        "000002.SZ签订合同2亿元。",
        "某公司公告项目进展。",
    ]);
    let rules = ComparisonRules::baseline();
    let w = input.window.as_ref().unwrap();
    let prepared = PreparedNewsWindow::new(
        &input.context,
        w,
        &inventory,
        &rules,
        rules.maximum_frozen_bytes,
    )
    .unwrap();
    let mut observations = vec![input.observation.clone()];
    for candidate in &w.candidates {
        let mut own = input.clone();
        news_origin(&mut own, candidate.candidate.event_id.clone());
        observations.push(own.observation);
    }
    let mut unrelated = input.observation.clone();
    unrelated.members = vec!["TEST.999999.SZ".into()];
    observations.push(unrelated);
    for observation in observations {
        let mut owned = input.clone();
        owned.observation = observation.clone();
        let expected = news_features(&owned, &inventory, &rules).unwrap();
        let actual = prepared.features(&observation).unwrap();
        // All audit roots and original event denominators are part of replay identity.
        assert_eq!(actual, expected);
        assert_eq!(actual, prepared.features(&observation).unwrap());
    }
    assert_eq!(
        prepared.retained_bytes(),
        serde_json::to_vec(&prepared.memo).unwrap().len()
    );
}

#[test]
fn comparison_b4_prepared_window_rejects_bad_unrelated_evidence_before_projection() {
    let (input, inventory) = fixture(&["000002.SZ签订订单1亿元。"]);
    assert_ne!(input.observation.members[0], "TEST.000002.SZ");
    let rules = ComparisonRules::baseline();
    for case in 0..6 {
        let (mut changed, mut inv) = (input.clone(), inventory.clone());
        match case {
            0 => changed.window.as_mut().unwrap().candidates[0]
                .projection
                .links
                .clear(),
            1 => {
                changed.window.as_mut().unwrap().articles.pop();
            }
            2 => changed.window.as_mut().unwrap().articles[0].published_at += Duration::days(2),
            3 => source_change(&mut changed, &mut inv, |s| {
                s.family = ResearchFeatureFamily::States
            }),
            4 => changed.window.as_mut().unwrap().candidates[0]
                .candidate
                .anchor
                .title_excerpt
                .push('错'),
            5 => changed.window.as_mut().unwrap().source = content_hash(&"missing-source").unwrap(),
            _ => unreachable!(),
        }
        let old = news_features(&changed, &inv, &rules).unwrap_err();
        let error = match PreparedNewsWindow::new(
            &changed.context,
            changed.window.as_ref().unwrap(),
            &inv,
            &rules,
            rules.maximum_frozen_bytes,
        ) {
            Err(e) => e,
            Ok(_) => panic!("bad unrelated evidence accepted: {case}"),
        };
        assert_eq!(
            (error.code, error.field),
            (old.code, old.field),
            "case {case}"
        );
    }
}

#[test]
fn comparison_b4_prepared_window_retains_unknown_rejected_empty_and_strict_time_rules() {
    let (input, inv) = fixture(&["000001.SZ签订订单1亿元。"]);
    let rules = ComparisonRules::baseline();
    for case in 0..5 {
        let (mut changed, mut inventory) = (input.clone(), inv.clone());
        match case {
            0 => changed.window.as_mut().unwrap().complete_scan = false,
            1 => {
                let scan = &mut changed.window.as_mut().unwrap().scans[0];
                scan.scanned += 1;
                scan.rejected += 1;
            }
            2 => source_change(&mut changed, &mut inventory, |s| {
                s.known_at = TimeEvidence::Missing {
                    reason: "synthetic missing clock".into(),
                }
            }),
            3 => changed.context.mode = Mode::StrictLive,
            4 => changed.context.trigger_at += Duration::seconds(1),
            _ => unreachable!(),
        }
        let old = news_features(&changed, &inventory, &rules);
        let actual = PreparedNewsWindow::new(
            &changed.context,
            changed.window.as_ref().unwrap(),
            &inventory,
            &rules,
            rules.maximum_frozen_bytes,
        )
        .and_then(|p| p.features(&changed.observation));
        match (old, actual) {
            (Ok(a), Ok(b)) => assert_eq!(a, b, "case {case}"),
            (Err(a), Err(b)) => assert_eq!((a.code, a.field), (b.code, b.field), "case {case}"),
            _ => panic!("legacy and prepared disagree: {case}"),
        }
    }
    let (empty, inv) = fixture(&[]);
    let p = PreparedNewsWindow::new(
        &empty.context,
        empty.window.as_ref().unwrap(),
        &inv,
        &rules,
        rules.maximum_frozen_bytes,
    )
    .unwrap();
    assert_eq!(
        p.features(&empty.observation).unwrap(),
        news_features(&empty, &inv, &rules).unwrap()
    );
}

#[test]
fn comparison_b4_prepared_window_still_binds_each_original_news_observation() {
    let (mut input, inventory) = fixture(&["000001.SZ签订订单1亿元。"]);
    let event = input.window.as_ref().unwrap().candidates[0]
        .candidate
        .event_id
        .clone();
    news_origin(&mut input, event);
    let rules = ComparisonRules::baseline();
    let p = PreparedNewsWindow::new(
        &input.context,
        input.window.as_ref().unwrap(),
        &inventory,
        &rules,
        rules.maximum_frozen_bytes,
    )
    .unwrap();
    p.features(&input.observation).unwrap();
    for case in 0..3 {
        let mut changed = input.clone();
        match case {
            0 => changed.observation.members = vec!["TEST.000002.SZ".into()],
            1 => {
                changed.observation.source_observation_ids =
                    vec![content_hash(&"wrong original").unwrap()]
            }
            2 => changed.observation.omitted_name_hints += 1,
            _ => unreachable!(),
        }
        let old = news_features(&changed, &inventory, &rules).unwrap_err();
        let actual = p.features(&changed.observation).unwrap_err();
        assert_eq!((old.code, old.field), (actual.code, actual.field));
    }
}

#[test]
fn comparison_b4_prepared_window_counts_full_memo_and_refuses_insufficient_workspace() {
    let rules = ComparisonRules::baseline();
    let (input, inventory) = fixture(&[]);
    let w = input.window.as_ref().unwrap();
    let p = PreparedNewsWindow::new(
        &input.context,
        w,
        &inventory,
        &rules,
        rules.maximum_frozen_bytes,
    )
    .unwrap();
    let bytes = serde_json::to_vec(&p.memo).unwrap().len();
    assert_eq!(bytes, p.retained_bytes());
    assert!(PreparedNewsWindow::new(&input.context, w, &inventory, &rules, bytes).is_ok());
    assert!(PreparedNewsWindow::new(&input.context, w, &inventory, &rules, bytes - 1).is_err());
    let (large, inv) = fixture(&["000001.SZ签订订单1亿元。"]);
    let result = PreparedNewsWindow::new(
        &large.context,
        large.window.as_ref().unwrap(),
        &inv,
        &rules,
        rules.maximum_sample_bytes,
    );
    assert_eq!(result.err().unwrap().code, "capacity_exceeded");
    assert_eq!(
        serde_json::to_vec(&NewsInputView::from(&large)).unwrap(),
        serde_json::to_vec(&large).unwrap()
    );
}

#[test]
fn comparison_b4_prepared_window_checks_cancellation_during_full_original_inventory() {
    let (input, inv) = fixture(&["000001.SZ签订订单1亿元。", "000002.SZ净利润下降20%。"]);
    assert!(input.window.as_ref().unwrap().candidates.len() >= 2);
    let rules = ComparisonRules::baseline();
    for fail_at in [1, 2, 3] {
        let calls = std::cell::Cell::new(0);
        let result = PreparedNewsWindow::prepare_checked(
            &input.context,
            input.window.as_ref().unwrap(),
            &inv,
            &rules,
            rules.maximum_frozen_bytes,
            || {
                calls.set(calls.get() + 1);
                if calls.get() == fail_at {
                    Err(crate::domain::error::DomainError::new(
                        "cancelled_test",
                        "synthetic_cancel",
                        "cancelled",
                    ))
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(result.err().unwrap().code, "cancelled_test");
        assert_eq!(calls.get(), fail_at);
    }
}
