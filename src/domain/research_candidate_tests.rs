use super::*;
use crate::domain::{
    episode_contract::{EpisodeObservation, EpisodeTransition, tests::observation},
    episode_inputs::EpisodeInputs,
    episode_match::tests::inputs,
    episode_tracking::track_episodes,
    research_request::tests::fixture as request_fixture,
};
use chrono::Duration;

struct Fixture {
    source: ResearchCandidateSource,
    raw: Vec<ResearchRawObservation>,
    step: EpisodeStep,
}

impl Fixture {
    fn register(&self) -> Result<ResearchCandidateDay> {
        register_day_candidates(
            &self.source,
            &self.raw,
            &self.step,
            &ResearchRules::baseline(),
        )
    }
}

// The independent raw inventory and projection come from synthetic input before
// tracking, not from the output that registration is asked to prove complete.
fn from_input(input: EpisodeInputs) -> Fixture {
    let projection: BTreeMap<_, _> = input
        .observations
        .iter()
        .map(|observation| (observation.theme_id().unwrap(), observation))
        .collect();
    let projection: Vec<_> = projection.into_values().collect();
    let raw: Vec<_> = input
        .observations
        .iter()
        .flat_map(|observation| {
            observation
                .source_observation_ids
                .iter()
                .map(|id| ResearchRawObservation {
                    id: id.clone(),
                    theme_id: observation.theme_id().unwrap(),
                    origin: observation.origin.clone(),
                    content_hash: content_hash(&("synthetic-raw-body", id, &observation.origin))
                        .unwrap(),
                })
        })
        .collect();
    let step = track_episodes(&input, || false).unwrap();
    Fixture {
        source: ResearchCandidateSource {
            episode_run_id: Uuid::from_u128(500),
            episode_hash: step.content_hash.clone(),
            evidence_run_id: input.context.source_run_id,
            evidence_hash: input.context.source_hash.clone(),
            report_id: Uuid::from_u128(600),
            report_hash: content_hash(&"synthetic-sealed-report").unwrap(),
            input_manifest_id: input.context.input_manifest_id,
            as_of: input.context.as_of,
            session_date: input.context.session_date,
            projection_hash: content_hash(&projection).unwrap(),
            raw_observation_count: raw.len(),
            projected_observation_count: input.observations.len(),
            provenance: input.provenance,
        },
        raw,
        step,
    }
}

fn fixture() -> Fixture {
    let mut grouped = observation("grouped", &["000001.SZ"]);
    grouped
        .source_observation_ids
        .push(content_hash(&"second original article").unwrap());
    grouped.source_observation_ids.sort();
    let market = EpisodeObservation::new(
        ThemeOrigin::MarketGroup {
            group_id: content_hash(&"unvalidated-market-group").unwrap(),
        },
        vec![content_hash(&"market-original").unwrap()],
        ["TEST.000002.SZ", "TEST.000003.SZ", "TEST.000004.SZ"]
            .map(str::to_owned)
            .to_vec(),
        0,
        Provenance::Synthetic,
    )
    .unwrap();
    let business = EpisodeObservation::new(
        ThemeOrigin::BusinessTarget {
            namespace: "synthetic-business".into(),
            target: "未核验产业证据".into(),
        },
        vec![content_hash(&"business-original").unwrap()],
        vec!["TEST.000005.SZ".into()],
        0,
        Provenance::Synthetic,
    )
    .unwrap();
    from_input(inputs(
        vec![
            observation("grouped", &["000001.SZ"]),
            observation("absent", &[]),
        ],
        vec![grouped, observation("unmapped", &[]), market, business],
    ))
}

#[test]
fn complete_registration_separates_population_without_dropping_any_origin() {
    let f = fixture();
    let day = f.register().unwrap();
    assert_eq!(
        day.counts,
        ResearchCandidateCounts {
            registered_samples: 4,
            population_samples: 3,
            excluded_samples: 1,
            raw_observations: 5,
            covered_raw_observations: 5,
            member_references: 5,
        }
    );
    assert_eq!(day.source, f.source);
    assert_eq!(
        day.content_hash,
        day.fingerprint(&ResearchRules::baseline()).unwrap()
    );
    assert_eq!(f.step.absences.len(), 1);
    assert!(
        !day.samples
            .iter()
            .any(|s| s.snapshot.episode_id == f.step.absences[0].episode_id)
    );
    let business = day
        .samples
        .iter()
        .find(|s| {
            matches!(
                s.snapshot.observation.origin,
                ThemeOrigin::BusinessTarget { .. }
            )
        })
        .unwrap();
    assert!(!business.population_member);
    assert_eq!(business.discovery_path, None);
    assert_eq!(
        business.exclusions,
        [ResearchCandidateExclusion::OriginOutsidePopulation]
    );
    assert_eq!(business.snapshot.observation.members, ["TEST.000005.SZ"]);
    let unmapped = day
        .samples
        .iter()
        .find(|s| s.snapshot.observation.members.is_empty())
        .unwrap();
    assert!(unmapped.population_member);
    assert_eq!(unmapped.discovery_path, Some(ResearchDiscoveryPath::News));
    assert!(unmapped.exclusions.is_empty());
    assert_eq!(
        unmapped.registration_notes,
        [ResearchRegistrationNote::NoMappedMembers]
    );
    let grouped = day
        .samples
        .iter()
        .find(|s| s.snapshot.observation.source_observation_ids.len() == 2)
        .unwrap();
    assert_eq!(grouped.snapshot.transition, EpisodeTransition::Continued);
    assert_eq!(grouped.snapshot.parents.len(), 1);
    assert_eq!(grouped.discovery_path, Some(ResearchDiscoveryPath::News));
    let market = day
        .samples
        .iter()
        .find(|s| s.discovery_path == Some(ResearchDiscoveryPath::Market))
        .unwrap();
    assert!(market.population_member && market.exclusions.is_empty());
    for sample in &day.samples {
        let original = f
            .step
            .snapshots
            .iter()
            .find(|s| s.snapshot_id == sample.snapshot.snapshot_id)
            .unwrap();
        assert_eq!(
            content_hash(&sample.snapshot).unwrap(),
            content_hash(original).unwrap()
        );
    }
}

#[test]
fn raw_index_order_is_irrelevant_but_exact_inventory_is_mandatory() {
    let mut f = fixture();
    let first = f.register().unwrap();
    f.raw.reverse();
    let reordered = f.register().unwrap();
    assert_eq!(
        serde_json::to_value(&first).unwrap(),
        serde_json::to_value(&reordered).unwrap()
    );
    assert!(first.raw_observations.windows(2).all(|p| p[0].id < p[1].id));
    assert!(
        first
            .samples
            .windows(2)
            .all(|p| p[0].sample_id < p[1].sample_id)
    );
    f.raw[0].id = content_hash(&"same count but unrelated observation").unwrap();
    assert_eq!(f.register().unwrap_err().field, "research_raw_coverage");
    let mut f = fixture();
    f.raw[0] = f.raw[1].clone();
    assert_eq!(f.register().unwrap_err().field, "research_raw_observation");
    let mut f = fixture();
    f.raw.pop();
    assert_eq!(f.register().unwrap_err().field, "research_candidate_source");
}

#[test]
fn original_discovery_order_keeps_the_same_sealed_trigger_and_sample_identity() {
    let mut input = inputs(
        vec![observation("prior", &["000001.SZ"])],
        vec![
            observation("first", &[]),
            observation("second", &["000002.SZ"]),
        ],
    );
    let first = from_input(input.clone()).register().unwrap();
    input.observations.reverse();
    let second = from_input(input).register().unwrap();
    assert_eq!(first.source.episode_hash, second.source.episode_hash);
    assert_eq!(
        serde_json::to_value(first).unwrap(),
        serde_json::to_value(second).unwrap()
    );
}

#[test]
fn raw_origin_and_projection_cannot_be_relabelled_to_enter_the_population() {
    let mut f = fixture();
    let business = f
        .raw
        .iter_mut()
        .find(|r| matches!(r.origin, ThemeOrigin::BusinessTarget { .. }))
        .unwrap();
    business.origin = ThemeOrigin::NewsEvent {
        event_id: content_hash(&"forged-news-origin").unwrap(),
    };
    business.theme_id = business.origin.theme_id().unwrap();
    assert_eq!(f.register().unwrap_err().field, "research_raw_coverage");
    let mut f = fixture();
    f.raw[0].theme_id = "b".repeat(64);
    assert_eq!(f.register().unwrap_err().field, "research_raw_observation");
    let mut f = fixture();
    f.source.projection_hash = "0".repeat(64);
    assert_eq!(
        f.register().unwrap_err().field,
        "research_candidate_projection"
    );
    let mut f = fixture();
    f.raw[0].content_hash = "not-a-sha256".into();
    assert_eq!(f.register().unwrap_err().field, "research_raw_observation");
}

#[test]
fn bound_source_coordinates_and_hashes_cannot_be_substituted() {
    for mutation in 0..10 {
        let mut f = fixture();
        match mutation {
            0 => f.source.episode_hash = "0".repeat(64),
            1 => f.source.evidence_hash = "0".repeat(64),
            2 => f.source.evidence_run_id = Uuid::from_u128(999),
            3 => f.source.input_manifest_id = Uuid::from_u128(999),
            4 => f.source.as_of += Duration::microseconds(1),
            5 => f.source.session_date = f.source.session_date.succ_opt().unwrap(),
            6 => f.source.episode_run_id = Uuid::nil(),
            7 => f.source.report_id = Uuid::nil(),
            8 => f.source.report_hash = "invalid".into(),
            _ => f.source.projected_observation_count -= 1,
        }
        assert_eq!(
            f.register().unwrap_err().field,
            "research_candidate_source",
            "{mutation}"
        );
    }
    let mut f = fixture();
    f.source.as_of += Duration::nanoseconds(1);
    assert_eq!(f.register().unwrap_err().code, "invalid_timestamp");
    let mut f = fixture();
    f.source.provenance = Provenance::Source;
    assert_eq!(
        f.register().unwrap_err().field,
        "research_candidate_projection"
    );
    // Valid report/episode UUIDs are external identities: changing them changes
    // registration identity; only the source adapter can prove their DB binding.
    let mut f = fixture();
    let original = f.register().unwrap();
    f.source.report_hash = content_hash(&"another sealed report").unwrap();
    assert_ne!(
        f.register().unwrap().samples[0].sample_id,
        original.samples[0].sample_id
    );
}

#[test]
fn exact_counts_do_not_replace_episode_integrity_or_complete_components() {
    let mut f = fixture();
    f.step
        .snapshots
        .iter_mut()
        .find(|s| !s.observation.members.is_empty())
        .unwrap()
        .observation
        .members
        .clear();
    assert_eq!(f.register().unwrap_err().field, "history_episode_hash");
    let mut f = fixture();
    f.step.components.pop();
    f.step.content_hash = f.step.fingerprint().unwrap();
    f.source.episode_hash = f.step.content_hash.clone();
    assert_eq!(
        f.register().unwrap_err().field,
        "history_episode_components"
    );
    let mut f = fixture();
    f.step.rule_hash = "0".repeat(64);
    f.step.content_hash = f.step.fingerprint().unwrap();
    f.source.episode_hash = f.step.content_hash.clone();
    assert_eq!(f.register().unwrap_err().field, "history_episode_hash");
}

#[test]
fn registration_has_no_future_label_or_query_clock_selection() {
    let f = fixture();
    let mut request = request_fixture();
    let first = register_day_candidates(&f.source, &f.raw, &f.step, &request.rules).unwrap();
    // Later query/label versions may affect a future experiment's qualification,
    // but the candidate function intentionally receives none of those selections.
    request.histories[0].as_of += Duration::days(90);
    request.histories[0].prefix_hash = "c".repeat(64);
    request.outcome_version_ids = vec![Uuid::from_u128(9000)];
    request.target.horizon = 10;
    let later = register_day_candidates(&f.source, &f.raw, &f.step, &request.rules).unwrap();
    assert_eq!(
        serde_json::to_value(first).unwrap(),
        serde_json::to_value(later).unwrap()
    );
    let mut injected = serde_json::to_value(&f.source).unwrap();
    injected["require_supported_state"] = serde_json::json!(true);
    assert!(serde_json::from_value::<ResearchCandidateSource>(injected).is_err());
}

#[test]
fn empty_complete_day_and_business_only_day_have_explicit_counts() {
    let empty = from_input(inputs(vec![observation("previous-only", &[])], vec![]));
    let day = empty.register().unwrap();
    assert_eq!(day.counts, ResearchCandidateCounts::default());
    assert!(day.samples.is_empty() && day.raw_observations.is_empty());
    assert_eq!(
        day.content_hash,
        day.fingerprint(&ResearchRules::baseline()).unwrap()
    );
    let f = fixture();
    let business = f
        .step
        .snapshots
        .iter()
        .find(|s| matches!(s.observation.origin, ThemeOrigin::BusinessTarget { .. }))
        .unwrap()
        .observation
        .clone();
    let only = from_input(inputs(vec![], vec![business]))
        .register()
        .unwrap();
    assert_eq!(only.counts.registered_samples, 1);
    assert_eq!(only.counts.population_samples, 0);
    assert_eq!(only.counts.excluded_samples, 1);
    assert_eq!(only.counts.covered_raw_observations, 1);
}

#[test]
fn declaration_limits_fail_before_using_corrupt_bodies_or_allocating_sets() {
    let mut f = fixture();
    f.source.raw_observation_count = usize::MAX;
    f.step.content_hash.clear();
    assert_eq!(f.register().unwrap_err().field, "research_candidate_count");
    let mut f = fixture();
    f.source.projected_observation_count = ResearchRules::baseline().maximum_samples + 1;
    assert_eq!(f.register().unwrap_err().field, "research_candidate_count");
    let mut changed = ResearchRules::baseline();
    changed.maximum_sample_bytes += 1;
    let f = fixture();
    assert_eq!(
        register_day_candidates(&f.source, &f.raw, &f.step, &changed)
            .unwrap_err()
            .field,
        "research_rules"
    );
}

#[test]
fn legal_episode_with_large_raw_aggregation_cannot_exceed_one_sample_budget() {
    let mut aggregated = observation("many-original-observations", &[]);
    aggregated.source_observation_ids = (0..16000)
        .map(|i| content_hash(&("synthetic-original", i)).unwrap())
        .collect();
    aggregated.source_observation_ids.sort();
    let f = from_input(inputs(vec![], vec![aggregated]));
    assert_eq!(f.step.snapshots.len(), 1);
    assert_eq!(f.source.raw_observation_count, 16000);
    state_targets(&f.step, f.raw.len(), &EpisodeRules::baseline()).unwrap();
    assert!(
        serde_json::to_vec(&f.step.snapshots[0]).unwrap().len()
            > ResearchRules::baseline().maximum_sample_bytes
    );
    assert_eq!(f.register().unwrap_err().field, "research_sample_bytes");
}

#[test]
fn borrowed_output_budget_counts_exact_json_and_matches_persisted_output() {
    let f = fixture();
    let day = f.register().unwrap();
    let raw: Vec<_> = day.raw_observations.iter().collect();
    let candidates: Vec<_> = day
        .samples
        .iter()
        .map(|sample| CandidateView {
            sample_id: sample.sample_id.clone(),
            snapshot: &sample.snapshot,
            population_member: sample.population_member,
            discovery_path: sample.discovery_path,
            exclusions: sample.exclusions.clone(),
            registration_notes: sample.registration_notes.clone(),
        })
        .collect();
    let view = DayView {
        source: &day.source,
        rule_hash: &day.rule_hash,
        raw_observations: &raw,
        samples: &candidates,
        counts: &day.counts,
        content_hash: &day.content_hash,
    };
    assert_eq!(
        serde_json::to_value(&view).unwrap(),
        serde_json::to_value(&day).unwrap()
    );
    let bytes = serde_json::to_vec(&view).unwrap().len();
    check_bytes(&view, bytes, "research_candidate_day_bytes").unwrap();
    assert_eq!(
        check_bytes(&view, bytes - 1, "research_candidate_day_bytes")
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    for sample in &candidates {
        let bytes = serde_json::to_vec(sample).unwrap().len();
        check_bytes(sample, bytes, "research_sample_bytes").unwrap();
        assert_eq!(
            check_bytes(sample, bytes - 1, "research_sample_bytes")
                .unwrap_err()
                .field,
            "research_sample_bytes"
        );
    }
}
