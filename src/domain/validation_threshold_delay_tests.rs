use super::*;
use crate::domain::{
    comparison_delay::ComparisonDelayStatus,
    comparison_detection::tests::{Data, mixed},
    comparison_scaling::tests::identify,
    comparison_tuning::tests::dataset,
    research_label_versions::select_label_version,
    research_labels::project_label,
    research_partitions::ResearchStage,
    research_request::ResearchTrack,
    research_rules::ResearchRules,
    validation_threshold::ValidationThresholdRule,
    validation_threshold_detection::{
        ValidationThresholdDetectionBuilder,
        tests::{fixture, reference, rule},
    },
};
use chrono::Duration;
use std::sync::atomic::{AtomicUsize, Ordering};
const EPISODE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const OTHER: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const SNAPSHOT: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
fn detection(
    data: &Data,
    rows: &[Vec<ComparisonTriggerRow>],
    rule: &ValidationThresholdRule,
) -> ValidationThresholdDetection {
    let mut b = ValidationThresholdDetectionBuilder::new(
        data.context(),
        &data.models(),
        rule,
        0,
        0,
        &|| Ok::<(), DomainError>(()),
    )
    .unwrap();
    for page in rows.chunks(128) {
        b.accept_rows(
            &page.iter().map(Vec::as_slice).collect::<Vec<_>>(),
            b.reference_visits(),
            0,
            &|| Ok::<(), DomainError>(()),
        )
        .unwrap();
    }
    b.finish(b.reference_visits(), 0, &|| Ok::<(), DomainError>(()))
        .unwrap()
}
fn inputs(rows: &[Vec<ComparisonTriggerRow>]) -> Vec<ValidationThresholdDelayInput<'_>> {
    rows.iter()
        .map(|r| ValidationThresholdDelayInput {
            episode_id: EPISODE,
            snapshot_id: SNAPSHOT,
            rows: r,
        })
        .collect()
}
fn builder(detection: &ValidationThresholdDetection) -> ValidationThresholdDelayBuilder<'_> {
    ValidationThresholdDelayBuilder::new(detection, detection.reference_visits(), 0, &|| {
        Ok::<(), DomainError>(())
    })
    .unwrap()
}
fn accept(
    b: &mut ValidationThresholdDelayBuilder<'_>,
    inputs: &[ValidationThresholdDelayInput<'_>],
) -> Result<()> {
    b.accept(inputs, b.reference_visits(), 0, &|| {
        Ok::<(), DomainError>(())
    })
}
fn finish(b: &ValidationThresholdDelayBuilder<'_>) -> ValidationThresholdDelay {
    b.finish(b.reference_visits(), 0, &|| Ok::<(), DomainError>(()))
        .unwrap()
}
fn legacy(
    summary: &crate::domain::comparison_detection::ComparisonDetectionSummary,
    inputs: &[ValidationThresholdDelayInput<'_>],
) -> ComparisonDelaySummary {
    let mut b = ComparisonDelayBuilder::new(summary);
    for batch in inputs.chunks(128) {
        let rows: Vec<_> = batch
            .iter()
            .map(|r| ComparisonDelayInput {
                episode_id: r.episode_id,
                snapshot_id: r.snapshot_id,
                rows: r.rows,
            })
            .collect();
        b.accept(&rows).unwrap();
    }
    b.finish().unwrap()
}

#[test]
fn full_frozen_model_reference_preserves_all_five_scopes_counts_and_no_event_onset() {
    for track in [ResearchTrack::Common, ResearchTrack::Detector] {
        let f = fixture(track);
        let rule = rule(&f.data, "1.25");
        let original = detection(&f.data, &f.rows, &rule);
        let mut b = builder(&original);
        assert!(
            b.finish(b.reference_visits(), 0, &|| Ok::<(), DomainError>(()))
                .is_err()
        );
        let inputs = inputs(&f.rows);
        let before = serde_json::to_vec(&inputs).unwrap();
        accept(&mut b, &inputs).unwrap();
        let result = finish(&b);
        let expected_rows = f.data.render_cases(&f.cases, rule.policy());
        let expected_summary = reference(&f.data, &f.cases, &rule);
        let expected = legacy(&expected_summary, &self::inputs(&expected_rows));
        assert_eq!(result.delay().episodes(), expected.episodes());
        assert_eq!(result.delay().detectors(), expected.detectors());
        assert_eq!(result.detection_hash(), original.content_hash());
        assert_eq!(result.delay().event_lead_lag(), None);
        assert_eq!(
            result.delay().event_lead_lag_reason(),
            "no_event_onset_evidence"
        );
        assert!(!result.delay().research_eligible());
        assert_eq!(result.delay().registered_samples(), 46);
        let episode = &result.delay().episodes()[0];
        assert_eq!(episode.scopes.len(), 5);
        for scope in &episode.scopes {
            for (i, detector) in scope.detectors.iter().enumerate() {
                let summary = &original.detection().detectors()[i].total;
                let expected = scope
                    .stage
                    .map_or(&summary.outside_partitions, |s| &summary.stages[&s].counts);
                assert_eq!(&detector.counts, expected);
            }
        }
        assert_eq!(serde_json::to_vec(&inputs).unwrap(), before);
    }
}

#[test]
fn changing_threshold_moves_first_trigger_by_exact_microseconds_without_moving_population_reference()
 {
    let mut cases = mixed();
    for (i, offset, population) in [(40, 2, true), (41, 5, true), (42, 9, true), (45, 1, false)] {
        let c = &mut cases[i];
        c.context.trigger_at += Duration::microseconds(offset);
        let old = c.label.as_ref().unwrap();
        let mut coordinate = old.selection.coordinate.clone();
        coordinate.trigger_at = c.context.trigger_at;
        let selected = select_label_version(
            &coordinate,
            &[],
            old.selection.label_read_as_of,
            &ResearchRules::baseline(),
        )
        .unwrap();
        c.label = Some(project_label(&selected, None, &old.target).unwrap());
        c.isolate(population);
        identify(c, i);
    }
    let data = Data::new(cases, ResearchTrack::Detector);
    let rows = data.render();
    let rule = rule(&data, "0");
    let source = detection(&data, &rows, &rule);
    let mut input = inputs(&rows);
    for (i, r) in input.iter_mut().enumerate() {
        if ![40, 41, 42, 45].contains(&i) {
            r.episode_id = OTHER;
        }
    }
    let old = legacy(&data.finish(&rows), &input);
    let mut b = builder(&source);
    accept(&mut b, &input).unwrap();
    let result = finish(&b);
    let episode = &result.delay().episodes()[0];
    let prior = &old.episodes()[0];
    assert_eq!((episode.registered, episode.population), (4, 3));
    assert_eq!(episode.reference, prior.reference);
    assert_eq!(
        episode.reference.as_ref().unwrap().sample_id,
        rows[40][0].sample_id()
    );
    let detector = &episode
        .scopes
        .iter()
        .find(|s| s.stage == Some(ResearchStage::Tune))
        .unwrap()
        .detectors[2];
    let before = &prior
        .scopes
        .iter()
        .find(|s| s.stage == Some(ResearchStage::Tune))
        .unwrap()
        .detectors[2];
    assert_eq!(
        detector.status,
        ComparisonDelayStatus::EarlierPredictionUnknown
    );
    assert_eq!(
        before.status,
        ComparisonDelayStatus::EarlierPredictionUnknown
    );
    assert_eq!(detector.relative_microseconds.as_deref(), Some("3"));
    assert_eq!(before.relative_microseconds.as_deref(), Some("7"));
    assert_eq!(
        detector.first_observed_trigger.as_ref().unwrap().sample_id,
        rows[41][1].sample_id()
    );
    assert_eq!(
        before.first_observed_trigger.as_ref().unwrap().sample_id,
        rows[42][1].sample_id()
    );
    assert_eq!(
        detector.first_unknown_prediction,
        before.first_unknown_prediction
    );
    assert_eq!(result.delay().event_lead_lag(), None);
}

#[test]
fn actual_first_pass_roots_reject_changed_batches_before_advancing_across_128_rows() {
    let mut cases = dataset(97);
    for (i, c) in cases.iter_mut().enumerate() {
        c.unknown();
        identify(c, i);
    }
    let data = Data::new(cases, ResearchTrack::Detector);
    let rows = data.render();
    let rule = rule(&data, "0");
    let source = detection(&data, &rows, &rule);
    let mut b = builder(&source);
    let initial = b.reference_visits();
    let full = inputs(&rows);
    assert!(accept(&mut b, &full).is_err());
    assert!(accept(&mut b, &full[128..]).is_err());
    let mut wrong = inputs(&rows[..128]);
    wrong.swap(0, 1);
    assert!(accept(&mut b, &wrong).is_err());
    assert_eq!((b.accepted_batches(), b.reference_visits()), (0, initial));
    accept(&mut b, &full[..128]).unwrap();
    let original_state = serde_json::to_vec(&b.delay.clone().into_continuation()).unwrap();
    let previous = b.reference_visits() + 37;
    let state = b.into_continuation();
    let mut full_state = serde_json::to_value(&state).unwrap();
    let object = full_state.as_object_mut().unwrap();
    assert!(object.remove("visits").is_some());
    assert!(object.remove("retained").is_some());
    assert!(
        object
            .get_mut("delay")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("retained_bytes")
            .is_some()
    );
    assert_eq!(
        serde_json::to_value(state.prepared_prefix()).unwrap(),
        full_state
    );
    let logical_prefix = serde_json::to_vec(&state.prepared_prefix()).unwrap();
    b = state
        .resume(&source, previous, 0, &|| Ok::<(), DomainError>(()))
        .unwrap();
    assert_eq!(b.accepted_batches(), 1);
    assert!(b.reference_visits() > previous);
    assert_eq!(
        serde_json::to_vec(&b.delay.clone().into_continuation()).unwrap(),
        original_state
    );
    let state = b.into_continuation();
    assert_eq!(
        serde_json::to_vec(&state.prepared_prefix()).unwrap(),
        logical_prefix
    );
    let visits = state.reference_visits();
    b = state
        .resume(&source, visits, 0, &|| Ok::<(), DomainError>(()))
        .unwrap();
    let prefix = b.reference_visits();
    assert!(b.finish(prefix, 0, &|| Ok::<(), DomainError>(())).is_err());
    assert!(accept(&mut b, &full[..128]).is_err());
    assert!(accept(&mut b, &full[..1]).is_err());
    assert_eq!((b.accepted_batches(), b.reference_visits()), (1, prefix));
    accept(&mut b, &full[128..]).unwrap();
    let result = finish(&b);
    assert_eq!(result.delay().registered_samples(), 129);
    assert!(
        result
            .delay()
            .episodes()
            .iter()
            .flat_map(|e| &e.scopes)
            .flat_map(|s| &s.detectors)
            .all(|d| d.first_observed_trigger.is_none()
                && d.relative_microseconds.is_none()
                && d.counts.predicted == 0)
    );
    assert!(accept(&mut b, &full[128..]).is_err());
    assert_eq!(
        serde_json::to_vec(&finish(&b)).unwrap(),
        serde_json::to_vec(&result).unwrap()
    );
    let previous = b.reference_visits();
    let state = b.into_continuation();
    assert_eq!(state.accepted_batches(), 2);
    let resumed = state
        .resume(&source, previous, 0, &|| Ok::<(), DomainError>(()))
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&finish(&resumed)).unwrap(),
        serde_json::to_vec(&result).unwrap()
    );
}

#[test]
fn second_pass_continuation_binds_detection_and_keeps_budget_and_cancellation_boundaries() {
    let data = Data::new(vec![], ResearchTrack::Detector);
    let source = detection(&data, &[], &rule(&data, "0"));
    let other = detection(&data, &[], &rule(&data, "1"));
    let make = || builder(&source).into_continuation();
    let initial = make().reference_visits();
    let unchanged = serde_json::to_vec(&source).unwrap();
    let expected = serde_json::to_vec(&finish(&builder(&source))).unwrap();
    let wrong = make()
        .resume(&other, initial.max(other.reference_visits()), 0, &|| {
            Ok::<(), DomainError>(())
        })
        .err()
        .unwrap();
    assert_eq!(
        wrong.field,
        "validation_threshold_delay_continuation_detection"
    );
    let weak = make()
        .resume(&source, initial - 1, 0, &|| Ok::<(), DomainError>(()))
        .err()
        .unwrap();
    assert_eq!(weak.field, "validation_threshold_delay_visit_prefix");
    let rules = ValidationRules::baseline();
    let available = rules.maximum_frozen_bytes
        - source.retained_bytes()
        - make().retained_bytes().unwrap()
        - SCRATCH;
    assert_eq!(
        make()
            .resume(&source, initial, available + 1, &|| Ok::<(), DomainError>(
                ()
            ))
            .err()
            .unwrap()
            .code,
        "capacity_exceeded"
    );
    let exact = make()
        .resume(&source, rules.maximum_visits - 1, available, &|| {
            Ok::<(), DomainError>(())
        })
        .unwrap();
    assert_eq!(exact.reference_visits(), rules.maximum_visits);
    for visits in [rules.maximum_visits, rules.maximum_visits + 1] {
        assert_eq!(
            make()
                .resume(&source, visits, 0, &|| Ok::<(), DomainError>(()))
                .err()
                .unwrap()
                .code,
            "capacity_exceeded"
        );
    }
    let calls = AtomicUsize::new(0);
    let resumed = make()
        .resume(&source, initial + 37, 0, &|| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok::<(), DomainError>(())
        })
        .unwrap();
    let count = calls.load(Ordering::Relaxed);
    assert_eq!(serde_json::to_vec(&finish(&resumed)).unwrap(), expected);
    for stop in [0, count / 2, count - 1] {
        calls.store(0, Ordering::Relaxed);
        let error = make()
            .resume(&source, initial, 0, &|| {
                if calls.fetch_add(1, Ordering::Relaxed) == stop {
                    Err(conflict("synthetic_resume_cancel"))
                } else {
                    Ok::<(), DomainError>(())
                }
            })
            .err()
            .unwrap();
        assert_eq!(error.field, "synthetic_resume_cancel");
    }
    assert_eq!(serde_json::to_vec(&source).unwrap(), unchanged);
}

#[test]
fn empty_unselected_and_no_population_keep_distinct_statuses_and_unchanged_detection() {
    for cases in [vec![], dataset(0)] {
        let data = Data::new(cases, ResearchTrack::Detector);
        let rows = data.render();
        let rule = rule(&data, "0");
        let source = detection(&data, &rows, &rule);
        let before = serde_json::to_vec(&source).unwrap();
        let mut b = builder(&source);
        let input = inputs(&rows);
        if !input.is_empty() {
            accept(&mut b, &input).unwrap();
        }
        let result = finish(&b);
        assert_eq!(result.delay().registered_samples(), rows.len());
        assert_eq!(result.delay().detectors().len(), 8);
        if rows.is_empty() {
            assert!(result.delay().episodes().is_empty());
        } else {
            for s in &result.delay().episodes()[0].scopes {
                for d in &s.detectors[2..] {
                    assert_eq!(d.status, ComparisonDelayStatus::ModelUnavailable);
                    assert_eq!(d.first_observed_trigger, None);
                }
            }
        }
        assert!(accept(&mut b, &[]).is_err());
        assert_eq!(serde_json::to_vec(&source).unwrap(), before);
    }
    let f = fixture(ResearchTrack::Detector);
    let rule = rule(&f.data, "0");
    let source = detection(&f.data, &f.rows, &rule);
    let mut input = inputs(&f.rows);
    input[45].episode_id = OTHER;
    let mut b = builder(&source);
    accept(&mut b, &input).unwrap();
    let result = finish(&b);
    let outside = &result.delay().episodes()[1];
    assert_eq!((outside.registered, outside.population), (1, 0));
    assert_eq!(outside.reference, None);
    assert!(
        outside
            .scopes
            .iter()
            .flat_map(|s| &s.detectors)
            .all(|d| d.status == ComparisonDelayStatus::NoPopulationSamples)
    );
}

#[test]
fn invalid_grouping_policy_and_model_mix_fail_atomically_and_same_source_can_continue() {
    let f = fixture(ResearchTrack::Detector);
    let rule = rule(&f.data, "1.25");
    let source = detection(&f.data, &f.rows, &rule);
    let mut b = builder(&source);
    let initial = b.reference_visits();
    let mut bad = inputs(&f.rows);
    bad.last_mut().unwrap().snapshot_id = "invalid";
    assert!(accept(&mut b, &bad).is_err());
    let different = f.data.render_cases(&f.cases, rule.policy());
    assert!(accept(&mut b, &inputs(&different)).is_err());
    let mut swapped = f.rows.clone();
    swapped.last_mut().unwrap().swap(1, 2);
    assert!(accept(&mut b, &inputs(&swapped)).is_err());
    assert_eq!((b.accepted_batches(), b.reference_visits()), (0, initial));
    accept(&mut b, &inputs(&f.rows)).unwrap();
    let result = finish(&b);
    let mut expected = builder(&source);
    accept(&mut expected, &inputs(&f.rows)).unwrap();
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&finish(&expected)).unwrap()
    );
    assert!(
        ValidationThresholdDelayBuilder::new(&source, source.reference_visits() - 1, 0, &|| Ok::<
            (),
            DomainError,
        >(
            ()
        ))
        .is_err()
    );
}

#[test]
fn shared_space_cumulative_references_and_final_cancellation_preserve_recoverable_prefix() {
    let f = fixture(ResearchTrack::Detector);
    let rule = rule(&f.data, "1.25");
    let source = detection(&f.data, &f.rows, &rule);
    let input = inputs(&f.rows);
    let mut probe = builder(&source);
    let initial = probe.reference_visits();
    let calls = AtomicUsize::new(0);
    probe
        .accept(&input, initial, 0, &|| {
            calls.fetch_add(1, Ordering::Relaxed);
            Ok::<(), DomainError>(())
        })
        .unwrap();
    let cost = probe.reference_visits() - initial;
    let total = calls.load(Ordering::Relaxed);
    let expected = finish(&probe);
    for cancel in [1, total / 2, total] {
        let mut b = builder(&source);
        let calls = AtomicUsize::new(0);
        let e = b
            .accept(&input, initial, 0, &|| {
                if calls.fetch_add(1, Ordering::Relaxed) + 1 == cancel {
                    Err(conflict("synthetic_cancel"))
                } else {
                    Ok::<(), DomainError>(())
                }
            })
            .unwrap_err();
        assert_eq!(e.field, "synthetic_cancel");
        assert_eq!((b.accepted_batches(), b.reference_visits()), (0, initial));
        accept(&mut b, &input).unwrap();
        assert_eq!(finish(&b).content_hash(), expected.content_hash());
    }
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let max_visits = ValidationRules::baseline().maximum_visits;
    let mut b = builder(&source);
    for (prefix, reserved) in [
        (initial - 1, 0),
        (initial, maximum),
        (max_visits - cost + 1, 0),
    ] {
        assert!(
            b.accept(&input, prefix, reserved, &|| Ok::<(), DomainError>(()))
                .is_err()
        );
        assert_eq!((b.accepted_batches(), b.reference_visits()), (0, initial));
    }
    b.accept(&input, max_visits - cost, 0, &|| Ok::<(), DomainError>(()))
        .unwrap();
    assert_eq!(b.reference_visits(), max_visits);
    assert!(
        b.finish(max_visits, 0, &|| Ok::<(), DomainError>(()))
            .is_err()
    );
    let mut low = 0;
    let mut high = maximum;
    while low + 1 < high {
        let mid = low + (high - low) / 2;
        let mut p = builder(&source);
        if p.accept(&input, p.reference_visits(), mid, &|| {
            Ok::<(), DomainError>(())
        })
        .is_ok()
        {
            low = mid;
        } else {
            high = mid;
        }
    }
    let mut b = builder(&source);
    assert!(
        b.accept(&input, initial, high, &|| Ok::<(), DomainError>(()))
            .is_err()
    );
    b.accept(&input, initial, low, &|| Ok::<(), DomainError>(()))
        .unwrap();
    assert_eq!(finish(&b).content_hash(), expected.content_hash());
    assert!(
        b.finish(b.reference_visits(), maximum, &|| Ok::<(), DomainError>(()))
            .is_err()
    );
    let calls = AtomicUsize::new(0);
    b.finish(b.reference_visits(), 0, &|| {
        calls.fetch_add(1, Ordering::Relaxed);
        Ok::<(), DomainError>(())
    })
    .unwrap();
    let end = calls.load(Ordering::Relaxed);
    let calls = AtomicUsize::new(0);
    assert!(
        b.finish(
            b.reference_visits(),
            0,
            &|| if calls.fetch_add(1, Ordering::Relaxed) + 1 == end {
                Err(conflict("synthetic_cancel"))
            } else {
                Ok::<(), DomainError>(())
            }
        )
        .is_err()
    );
    assert_eq!(finish(&b).content_hash(), expected.content_hash());
    assert!(
        ValidationThresholdDelayBuilder::new(&source, max_visits, 0, &|| Ok::<(), DomainError>(()))
            .is_err()
    );
    assert!(
        ValidationThresholdDelayBuilder::new(
            &source,
            source.reference_visits(),
            maximum,
            &|| Ok::<(), DomainError>(())
        )
        .is_err()
    );
}
