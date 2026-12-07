//! Synthetic projection rules; actual frozen-input binding is checked in PostgreSQL fixtures.
use super::*;
use crate::{
    application::validation_observation_scope::canonical_scope,
    domain::{
        comparison_cohorts::tests::case,
        episode_contract::{
            EpisodeRules, EpisodeTransition,
            tests::{context, observation as observed},
        },
        research_labels::ResearchLabelValue,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn snapshot(name: &str) -> EpisodeSnapshot {
    EpisodeSnapshot::new(
        context(4, 0),
        observed(name, &["000001.SZ"]),
        EpisodeTransition::Started,
        vec![],
        &EpisodeRules::baseline(),
    )
    .unwrap()
}
fn label() -> ResearchLabel {
    let mut value = case(&[]).label.unwrap();
    value.value = Some(ResearchLabelValue::Continuous { value: "0".into() });
    value.content_hash = value.fingerprint().unwrap();
    value
}
fn scope(
    target: ValidationObservationTarget,
    snapshots: &[&EpisodeSnapshot],
) -> ValidationTestObservationScope {
    let keys: Vec<_> = snapshots
        .iter()
        .map(|s| {
            (
                s.context.session_date,
                daily_observation_identity(s).unwrap(),
            )
        })
        .collect();
    canonical_scope(
        target,
        keys.iter().map(|(d, k)| (*d, k.as_str())),
        snapshots.len(),
        0,
        &mut 0,
        &|| Ok(()),
    )
    .unwrap()
}
fn row<'a>(
    ordinal: usize,
    snapshot: &'a EpisodeSnapshot,
    stage: Option<ResearchStage>,
    label: Option<&'a ResearchLabel>,
) -> OriginalRow<'a> {
    OriginalRow {
        ordinal,
        sample_id: "synthetic-sample",
        sample_hash: "synthetic-row",
        snapshot,
        stage,
        label,
    }
}

#[test]
fn original_five_purposes_zero_false_unknown_and_absent_are_not_filtered() {
    let snapshot = snapshot("same");
    let zero = label();
    let target = (&zero.target).into();
    let current = scope(target, &[&snapshot]);
    let protected = [(0, &current)];
    let mut negative = zero.clone();
    negative.value = Some(ResearchLabelValue::Binary {
        measurement: "0".into(),
        positive: false,
    });
    negative.content_hash = negative.fingerprint().unwrap();
    let mut unknown = zero.clone();
    unknown.value = None;
    unknown.reasons = vec![
        "first-original-reason".into(),
        "second-original-reason".into(),
    ];
    unknown.content_hash = unknown.fingerprint().unwrap();
    let labels = [
        Some(&zero),
        Some(&negative),
        Some(&unknown),
        Some(&unknown),
        None,
        Some(&zero),
    ];
    let stages = [
        Some(ResearchStage::Train),
        Some(ResearchStage::Tune),
        Some(ResearchStage::Calibration),
        Some(ResearchStage::Test),
        None,
        Some(ResearchStage::Train),
    ];
    let rows: Vec<_> = labels
        .into_iter()
        .zip(stages)
        .enumerate()
        .map(|(i, (label, stage))| {
            observation(
                row(i, &snapshot, stage, label),
                &protected,
                target,
                &mut 0,
                &|| Ok(()),
            )
            .unwrap()
        })
        .collect();
    let counts = count_rows(&rows, &mut 0, &|| Ok(())).unwrap();
    assert_eq!(
        counts,
        Counts {
            purposes: [2, 1, 1, 1, 1],
            labels: [3, 2, 1],
            physical: 6,
            unique: 1,
            visible: 1
        }
    );
    for (i, r) in rows.iter().enumerate() {
        assert_eq!(r.ordinal, i);
        assert_eq!(r.stage(), stages[i]);
        assert_eq!(r.label(), labels[i]);
        assert_eq!(r.scope_source(), Some(0));
    }
}

#[test]
fn complete_partial_intersection_and_first_current_alias_are_preserved() {
    let (a, b, c) = (snapshot("A"), snapshot("B"), snapshot("C"));
    let label = label();
    let target = (&label.target).into();
    let first = scope(target, &[&a, &b]);
    let alias = scope(target, &[&a]);
    let protected = [(2, &first), (7, &alias)];
    let rows: Vec<_> = [&a, &c, &a, &b]
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            observation(
                row(i, s, Some(ResearchStage::Tune), Some(&label)),
                &protected,
                target,
                &mut 0,
                &|| Ok(()),
            )
            .unwrap()
        })
        .collect();
    assert_eq!(
        rows.iter().map(|r| r.scope_source()).collect::<Vec<_>>(),
        [Some(2), None, Some(2), Some(2)]
    );
    let counts = count_rows(&rows, &mut 0, &|| Ok(())).unwrap();
    assert_eq!(counts.purposes, [0, 4, 0, 0, 0]);
    assert_eq!((counts.physical, counts.unique, counts.visible), (3, 2, 2));
    let mut reversed = rows;
    reversed.reverse();
    assert_eq!(count_rows(&reversed, &mut 0, &|| Ok(())).unwrap(), counts);
}

#[test]
fn target_and_empty_scope_are_explicit_without_erasing_original_rows() {
    let snapshot = snapshot("same");
    let label = label();
    let target: ValidationObservationTarget = (&label.target).into();
    let current = scope(target, &[&snapshot]);
    let empty = scope(target, &[]);
    let mut other = target;
    other.horizon = if target.horizon == 3 { 5 } else { 3 };
    for (protected, old_target) in [
        (vec![(0, &current)], other),
        (vec![(0, &empty)], target),
        (vec![], target),
    ] {
        let row = observation(
            row(0, &snapshot, Some(ResearchStage::Calibration), Some(&label)),
            &protected,
            old_target,
            &mut 0,
            &|| Ok(()),
        )
        .unwrap();
        assert!(row.scope_source().is_none());
        assert_eq!(row.label(), Some(&label));
        let count = count_rows(&[row], &mut 0, &|| Ok(())).unwrap();
        assert_eq!(count.purposes, [0, 0, 1, 0, 0]);
        assert_eq!(count.labels, [1, 0, 0]);
        assert_eq!(count.unique, 0);
    }
    assert_eq!(
        count_rows(&[], &mut 0, &|| Ok(())).unwrap(),
        Counts::default()
    );
}

#[test]
fn unknown_labels_remain_complete_without_becoming_visible_numeric_values() {
    let snapshot = snapshot("unknown");
    let mut label = label();
    let target = (&label.target).into();
    let current = scope(target, &[&snapshot]);
    label.value = None;
    label.reasons = vec!["original-missing".into(), "original-late".into()];
    label.content_hash = label.fingerprint().unwrap();
    let rows = [observation(
        row(0, &snapshot, Some(ResearchStage::Train), Some(&label)),
        &[(0, &current)],
        target,
        &mut 0,
        &|| Ok(()),
    )
    .unwrap()];
    let count = count_rows(&rows, &mut 0, &|| Ok(())).unwrap();
    assert_eq!((count.physical, count.unique, count.visible), (1, 1, 0));
    assert_eq!(
        serde_json::to_value(rows[0].label()).unwrap(),
        serde_json::to_value(&label).unwrap()
    );
}

#[test]
fn all_small_cancel_points_and_cumulative_visit_boundary_refuse_partial_output() {
    let snapshot = snapshot("cancel");
    let label = label();
    let target = (&label.target).into();
    let current = scope(target, &[&snapshot]);
    let run = |visits: &mut usize, check: RegistrationSourceCheck<'_>| -> Result<Counts> {
        let rows = [observation(
            row(0, &snapshot, Some(ResearchStage::Test), Some(&label)),
            &[(0, &current)],
            target,
            visits,
            check,
        )?];
        count_rows(&rows, visits, check)
    };
    let calls = AtomicUsize::new(0);
    let mut visits = 0;
    run(&mut visits, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    })
    .unwrap();
    for stop in 0..calls.load(Ordering::SeqCst) {
        let next = AtomicUsize::new(0);
        assert_eq!(
            run(&mut 0, &|| if next.fetch_add(1, Ordering::SeqCst) == stop {
                Err(crate::application::error::AppError::WorkTimeout)
            } else {
                Ok(())
            })
            .unwrap_err()
            .code(),
            "work_timeout"
        );
    }
    let max = ValidationRules::baseline().maximum_visits;
    assert_eq!(run(&mut (max - visits), &|| Ok(())).unwrap().unique, 1);
    assert_eq!(
        run(&mut (max - visits + 1), &|| Ok(())).unwrap_err().code(),
        "capacity_exceeded"
    );
}
