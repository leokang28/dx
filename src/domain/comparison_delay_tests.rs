//! Exact synthetic time arithmetic and immutable trigger-row composition; physical binding is PG-tested.
use super::*;
use crate::domain::{
    comparison_b0::ComparisonB0ControlKind,
    comparison_detection::tests::{Data, mixed},
    comparison_scaling::tests::identify,
    comparison_trigger::ComparisonTriggerComponentKind,
    comparison_tuning::tests::dataset,
    research_capabilities::ResearchBaselineCapability,
    research_request::ResearchTrack,
};
use chrono::{Duration, TimeZone};

fn point(micros: i64, id: char) -> ComparisonDetectionPoint {
    ComparisonDetectionPoint {
        trigger_at: Utc.with_ymd_and_hms(2026, 11, 13, 8, 0, 0).unwrap()
            + Duration::microseconds(micros),
        sample_id: id.to_string().repeat(64),
        snapshot_id: "e".repeat(64),
    }
}
fn identity() -> ComparisonDetectorIdentity {
    ComparisonDetectorIdentity {
        baseline: ResearchBaseline::B0,
        component: ComparisonTriggerComponentKind::B0(ComparisonB0ControlKind::TrainingMean),
        model_hash: "a".repeat(64),
        tuning_hash: None,
        predictor_available: true,
        original_capability: ResearchBaselineCapability {
            status: ResearchCapabilityStatus::Supported,
            actual_name: "synthetic_delay_control".into(),
            actual_feature_families: vec![],
            missing_families: vec![],
            partial_families: vec![],
            limitations: vec![],
        },
    }
}
fn observe(
    d: &mut Detector,
    point: &ComparisonDetectionPoint,
    population: bool,
    state: ComparisonTriggerState,
) {
    d.counts.registered += 1;
    d.counts.population += usize::from(population);
    d.counts.outside_population += usize::from(!population);
    // The complete counters are separately exercised through actual immutable TriggerRows below.
    d.observe_prediction(point, population, state);
}

#[test]
fn comparison_delay_exact_microseconds_preserve_zero_fraction_and_weekend_time() {
    let reference = point(0, 'a');
    assert_eq!(elapsed(&point(0, 'b'), &reference).unwrap(), "0");
    assert_eq!(elapsed(&point(1, 'b'), &reference).unwrap(), "1");
    assert_eq!(
        elapsed(&point(3 * 86400 * 1_000_000 + 123456, 'b'), &reference).unwrap(),
        "259200123456"
    );
    assert!(elapsed(&reference, &point(1, 'b')).is_err());
    // Beyond an i64 microsecond difference remains exact, not rounded or overflowing.
    let mut left = reference.clone();
    left.trigger_at = DateTime::<Utc>::MIN_UTC;
    let mut right = reference;
    right.trigger_at = DateTime::<Utc>::MAX_UTC - Duration::nanoseconds(999);
    let value: i128 = elapsed(&right, &left).unwrap().parse().unwrap();
    assert!(value > i128::from(i64::MAX));
}

#[test]
fn comparison_delay_first_is_actual_time_then_identity_not_input_order() {
    let mut d = Detector::default();
    observe(
        &mut d,
        &point(9, 'b'),
        true,
        ComparisonTriggerState::Triggered,
    );
    observe(
        &mut d,
        &point(2, 'c'),
        true,
        ComparisonTriggerState::Triggered,
    );
    observe(
        &mut d,
        &point(2, 'a'),
        true,
        ComparisonTriggerState::Triggered,
    );
    observe(
        &mut d,
        &point(0, 'a'),
        false,
        ComparisonTriggerState::Triggered,
    );
    let value = d.finish(Some(&point(0, 'f')), &identity()).unwrap();
    assert_eq!(value.first_observed_trigger, Some(point(2, 'a')));
    assert_eq!(value.relative_microseconds.as_deref(), Some("2"));
    assert_eq!(value.status, ComparisonDelayStatus::Observed);
    assert_eq!(
        (
            value.counts.registered,
            value.counts.population,
            value.counts.outside_population
        ),
        (4, 3, 1)
    );
}

#[test]
fn comparison_delay_unknown_before_first_trigger_is_only_an_observed_upper_bound() {
    for (unknown_at, expected) in [
        (1, ComparisonDelayStatus::EarlierPredictionUnknown),
        (2, ComparisonDelayStatus::Observed),
        (3, ComparisonDelayStatus::Observed),
    ] {
        let mut d = Detector::default();
        observe(
            &mut d,
            &point(2, 'b'),
            true,
            ComparisonTriggerState::Triggered,
        );
        observe(
            &mut d,
            &point(unknown_at, 'a'),
            true,
            ComparisonTriggerState::Unknown,
        );
        let value = d.finish(Some(&point(0, 'f')), &identity()).unwrap();
        assert_eq!(value.status, expected);
        assert_eq!(value.relative_microseconds.as_deref(), Some("2"));
        assert_eq!(value.first_unknown_prediction, Some(point(unknown_at, 'a')));
    }
}

#[test]
fn comparison_delay_no_trigger_unknown_unavailable_and_no_population_are_distinct() {
    let p = point(0, 'a');
    let mut no_trigger = Detector::default();
    observe(
        &mut no_trigger,
        &p,
        true,
        ComparisonTriggerState::NotTriggered,
    );
    let known = no_trigger.clone().finish(Some(&p), &identity()).unwrap();
    assert_eq!(known.status, ComparisonDelayStatus::NotTriggered);
    assert_eq!(known.relative_microseconds, None);
    observe(
        &mut no_trigger,
        &point(1, 'b'),
        true,
        ComparisonTriggerState::Unknown,
    );
    assert_eq!(
        no_trigger
            .clone()
            .finish(Some(&p), &identity())
            .unwrap()
            .status,
        ComparisonDelayStatus::Unknown
    );
    let mut absent = identity();
    absent.predictor_available = false;
    assert_eq!(
        no_trigger.clone().finish(Some(&p), &absent).unwrap().status,
        ComparisonDelayStatus::ModelUnavailable
    );
    absent.original_capability.status = ResearchCapabilityStatus::Unsupported;
    assert_eq!(
        no_trigger.finish(Some(&p), &absent).unwrap().status,
        ComparisonDelayStatus::Unsupported
    );
    let mut outside = Detector::default();
    observe(&mut outside, &p, false, ComparisonTriggerState::Unknown);
    let value = outside.finish(None, &absent).unwrap();
    assert_eq!(value.status, ComparisonDelayStatus::NoPopulationSamples);
    assert_eq!(value.first_unknown_prediction, None);
}

#[test]
fn comparison_delay_train_trigger_does_not_become_test_trigger_or_other_episode_trigger() {
    let mut train = Detector::default();
    observe(
        &mut train,
        &point(2, 'a'),
        true,
        ComparisonTriggerState::Triggered,
    );
    let mut test = Detector::default();
    observe(
        &mut test,
        &point(9, 'b'),
        true,
        ComparisonTriggerState::NotTriggered,
    );
    let episode = Episode {
        episode_id: "a".repeat(64),
        registered: 2,
        population: 2,
        reference: Some(point(0, 'f')),
        scopes: vec![
            Scope {
                stage: Some(ResearchStage::Test),
                detectors: vec![test],
            },
            Scope {
                stage: Some(ResearchStage::Train),
                detectors: vec![train],
            },
        ],
    };
    let result = episode.finish(&[identity()]).unwrap();
    assert_eq!(result.scopes[0].stage, Some(ResearchStage::Train));
    assert_eq!(
        result.scopes[0].detectors[0]
            .relative_microseconds
            .as_deref(),
        Some("2")
    );
    assert_eq!(
        result.scopes[1].detectors[0].status,
        ComparisonDelayStatus::NotTriggered
    );
    assert_eq!(result.scopes[1].detectors[0].first_observed_trigger, None);
    assert!(
        Episode::new(&"b".repeat(64))
            .finish(&[identity()])
            .unwrap()
            .reference
            .is_none()
    );
}

fn inputs(rows: &[Vec<ComparisonTriggerRow>]) -> Vec<ComparisonDelayInput<'_>> {
    const EPISODE: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const SNAPSHOT: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    rows.iter()
        .map(|r| ComparisonDelayInput {
            episode_id: EPISODE,
            snapshot_id: SNAPSHOT,
            rows: r,
        })
        .collect()
}
#[test]
fn comparison_delay_complete_real_trigger_rows_keep_counts_stages_and_absent_event_onset() {
    let data = Data::new(mixed(), ResearchTrack::Detector);
    let rows = data.render();
    let detection = data.finish(&rows);
    let mut builder = ComparisonDelayBuilder::new(&detection);
    builder.accept(&inputs(&rows)).unwrap();
    let result = builder.finish().unwrap();
    assert_eq!(result.registered_samples(), 46);
    assert_eq!(result.episodes().len(), 1);
    assert_eq!(result.detectors().len(), 8);
    assert_eq!(result.event_lead_lag(), None);
    assert_eq!(result.event_lead_lag_reason(), "no_event_onset_evidence");
    assert!(!result.research_eligible());
    let episode = &result.episodes()[0];
    assert_eq!((episode.registered, episode.population), (46, 45));
    for scope in &episode.scopes {
        for (i, detector) in scope.detectors.iter().enumerate() {
            assert_eq!(
                detector.counts,
                detection.detectors()[i].total.stages[&scope.stage.unwrap()].counts
            );
            if detector.first_observed_trigger.is_some() {
                assert_eq!(detector.relative_microseconds.as_deref(), Some("0"));
            }
        }
    }
    let mut repeat = ComparisonDelayBuilder::new(&detection);
    repeat.accept(&inputs(&rows)).unwrap();
    assert_eq!(result, repeat.finish().unwrap());
    // Different declared original episodes remain separate; no inferred merge or split.
    let mut split = inputs(&rows);
    let other = "c".repeat(64);
    split.last_mut().unwrap().episode_id = &other;
    let mut builder = ComparisonDelayBuilder::new(&detection);
    builder.accept(&split).unwrap();
    let separated = builder.finish().unwrap();
    assert_eq!(separated.episodes().len(), 2);
    let outside = &separated.episodes()[1];
    assert_eq!(outside.population, 0);
    assert!(outside.reference.is_none());
    assert!(
        outside
            .scopes
            .iter()
            .flat_map(|s| &s.detectors)
            .all(|d| d.status == ComparisonDelayStatus::NoPopulationSamples)
    );
}

#[test]
fn comparison_delay_failed_batch_is_atomic_and_changed_complete_root_never_finishes() {
    let data = Data::new(mixed(), ResearchTrack::Common);
    let rows = data.render();
    let summary = data.finish(&rows);
    let mut builder = ComparisonDelayBuilder::new(&summary);
    let mut bad = inputs(&rows);
    bad.last_mut().unwrap().snapshot_id = "invalid";
    assert!(builder.accept(&bad).is_err());
    assert_eq!(builder.processed, 0);
    assert!(builder.episodes.is_empty());
    let valid = inputs(&rows);
    let budget = builder.rules.maximum_frozen_bytes;
    builder.rules.maximum_frozen_bytes = 10;
    assert!(builder.accept(&valid).is_err());
    assert_eq!(builder.processed, 0);
    assert!(builder.episodes.is_empty());
    builder.rules.maximum_frozen_bytes = budget;
    builder.accept(&valid).unwrap();
    let expected = builder.finish().unwrap();
    let mut reordered = inputs(&rows);
    reordered.swap(0, 1);
    let mut builder = ComparisonDelayBuilder::new(&summary);
    builder.accept(&reordered).unwrap();
    assert!(builder.finish().is_err());
    let mut duplicate = inputs(&rows);
    duplicate[1].rows = duplicate[0].rows;
    let mut builder = ComparisonDelayBuilder::new(&summary);
    builder.accept(&duplicate).unwrap();
    assert!(builder.finish().is_err());
    let mut builder = ComparisonDelayBuilder::new(&summary);
    builder.accept(&valid).unwrap();
    assert_eq!(expected, builder.finish().unwrap());
}

#[test]
fn comparison_delay_crosses_128_rows_without_omitting_unknowns_and_requires_last_batch() {
    let mut cases = dataset(97);
    for (i, c) in cases.iter_mut().enumerate() {
        c.unknown();
        identify(c, i);
    }
    let data = Data::new(cases, ResearchTrack::Detector);
    let rows = data.render();
    let summary = data.finish(&rows);
    let mut incomplete = ComparisonDelayBuilder::new(&summary);
    incomplete.accept(&inputs(&rows[..128])).unwrap();
    assert!(incomplete.finish().is_err());
    let mut builder = ComparisonDelayBuilder::new(&summary);
    assert!(builder.accept(&inputs(&rows)).is_err());
    assert!(builder.accept(&inputs(&rows[128..])).is_err());
    builder.accept(&inputs(&rows[..128])).unwrap();
    let state = builder.into_continuation();
    let saved = serde_json::to_vec(&state).unwrap();
    let mut builder = state.resume(&summary).unwrap();
    assert_eq!(
        serde_json::to_vec(&builder.clone().into_continuation()).unwrap(),
        saved,
        "all counters, exact first points, scopes and original input root survive transfer"
    );
    builder.accept(&inputs(&rows[128..])).unwrap();
    let result = builder.finish().unwrap();
    assert_eq!(result.registered_samples(), 129);
    for detector in &result.episodes()[0].scopes[0].detectors {
        assert_eq!(detector.counts.predicted, 0);
        assert!(detector.first_observed_trigger.is_none());
        assert!(detector.relative_microseconds.is_none());
    }
    assert_eq!(
        result.episodes()[0]
            .scopes
            .iter()
            .map(|s| s.detectors[0].counts.unknown_labels)
            .sum::<usize>(),
        129
    );
}

#[test]
fn comparison_delay_zero_samples_keep_all_model_identities_and_no_invented_reference() {
    let data = Data::new(vec![], ResearchTrack::Detector);
    let summary = data.finish(&[]);
    let result = ComparisonDelayBuilder::new(&summary).finish().unwrap();
    assert_eq!(result.detectors().len(), 8);
    assert!(result.episodes().is_empty());
    assert_eq!(result.registered_samples(), 0);
    assert!(result.event_lead_lag().is_none());
    assert!(ComparisonDelayBuilder::new(&summary).accept(&[]).is_err());
}

#[test]
fn comparison_delay_workspace_counts_owned_state_and_preserves_original_result() {
    let data = Data::new(mixed(), ResearchTrack::Detector);
    let rows = data.render();
    let detection = data.finish(&rows);
    let mut builder = ComparisonDelayBuilder::new(&detection);
    let before = builder
        .workspace_bytes(ComparisonRules::baseline().maximum_frozen_bytes)
        .unwrap();
    builder.accept(&inputs(&rows)).unwrap();
    let held = builder
        .workspace_bytes(ComparisonRules::baseline().maximum_frozen_bytes)
        .unwrap();
    assert!(held > before);
    assert_eq!(
        builder.workspace_bytes(held - 1).unwrap_err().code,
        "capacity_exceeded"
    );
    let mut reference = ComparisonDelayBuilder::new(&detection);
    reference.accept(&inputs(&rows)).unwrap();
    assert_eq!(builder.finish().unwrap(), reference.finish().unwrap());
}
