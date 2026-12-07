use super::*;

pub(crate) fn context(day: u32, sequence: u32) -> EpisodeContext {
    EpisodeContext {
        chain_id: "a".repeat(64),
        previous_run_hash: (sequence > 0).then(|| "b".repeat(64)),
        source_run_id: Uuid::from_u128(1 + u128::from(sequence)),
        source_hash: content_hash(&("source", sequence)).unwrap(),
        input_manifest_id: Uuid::from_u128(100 + u128::from(sequence)),
        as_of: format!("2026-11-{day:02}T08:00:00Z").parse().unwrap(),
        mode: Mode::Exploratory,
        session_date: NaiveDate::from_ymd_opt(2026, 11, day).unwrap(),
        sequence,
        policy_hash: "c".repeat(64),
        build_fingerprint: "f".repeat(64),
    }
}

pub(crate) fn observation(name: &str, members: &[&str]) -> EpisodeObservation {
    EpisodeObservation::new(
        ThemeOrigin::NewsEvent {
            event_id: content_hash(&name).unwrap(),
        },
        vec![content_hash(&("evidence", name)).unwrap()],
        members.iter().map(|s| format!("TEST.{s}")).collect(),
        0,
        Provenance::Synthetic,
    )
    .unwrap()
}

#[test]
fn registered_rules_and_postclose_context_are_explicit() {
    let rules = EpisodeRules::baseline();
    assert!(rules.content_hash().is_ok());
    let mut changed = rules.clone();
    changed.max_inactive_sessions = 4;
    assert!(changed.validate().is_err());
    let mut current = context(10, 0);
    current.validate().unwrap();
    current.as_of = "2026-11-10T06:59:59Z".parse().unwrap();
    assert_eq!(current.validate().unwrap_err().field, "episode_session");
    current.as_of = "2026-11-10T07:00:00Z".parse().unwrap();
    current.validate().unwrap();
    current.session_date = NaiveDate::from_ymd_opt(2026, 11, 9).unwrap();
    assert!(current.validate().is_err());
    current = context(10, 0);
    current.sequence = 1;
    assert!(current.validate().is_err());
    current = context(10, 0);
    current.mode = Mode::StrictLive;
    assert_eq!(current.validate().unwrap_err().code, "capability_missing");
}

#[test]
fn canonical_sets_keep_unmapped_candidates_and_reject_duplicates() {
    let a = observation("one", &["000002.SZ", "000001.SZ"]);
    let b = observation("one", &["000001.SZ", "000002.SZ"]);
    assert_eq!(content_hash(&a).unwrap(), content_hash(&b).unwrap());
    let empty = observation("unmapped", &[]);
    assert!(empty.members.is_empty());
    assert!(!empty.source_observation_ids.is_empty());
    assert!(
        EpisodeObservation::new(
            a.origin.clone(),
            a.source_observation_ids.clone(),
            vec!["TEST.000001.SZ".into(), "TEST.000001.SZ".into()],
            0,
            Provenance::Synthetic
        )
        .is_err()
    );
    let mut duplicate = a.clone();
    duplicate
        .source_observation_ids
        .push(duplicate.source_observation_ids[0].clone());
    assert!(duplicate.validate(&EpisodeRules::baseline()).is_err());
    duplicate = a.clone();
    duplicate.members = vec!["000001.SZ".into()];
    assert!(duplicate.validate(&EpisodeRules::baseline()).is_err());
    duplicate = a;
    duplicate.provenance = Provenance::Source;
    duplicate.members = vec!["TEST.000001.SZ".into()];
    assert!(duplicate.validate(&EpisodeRules::baseline()).is_err());
}

#[test]
fn immutable_snapshot_and_predecessor_reject_future_and_cross_chain() {
    let rules = EpisodeRules::baseline();
    let snapshot = EpisodeSnapshot::new(
        context(10, 0),
        observation("one", &["000001.SZ"]),
        EpisodeTransition::Started,
        vec![],
        &rules,
    )
    .unwrap();
    let mut prior = EpisodePrior {
        snapshot: snapshot.clone(),
        missing_sessions: 0,
        unknown_sessions: 0,
    };
    prior.validate_for(&context(11, 1), &rules).unwrap();
    assert!(prior.validate_for(&context(10, 0), &rules).is_err());
    let mut next = context(11, 1);
    next.chain_id = "d".repeat(64);
    assert!(prior.validate_for(&next, &rules).is_err());
    next = context(11, 1);
    next.policy_hash = "e".repeat(64);
    assert!(prior.validate_for(&next, &rules).is_err());
    assert!(prior.validate_for(&context(12, 2), &rules).is_err());
    prior.unknown_sessions = 1;
    prior.validate_for(&context(12, 2), &rules).unwrap();
    prior.snapshot.observation.members.clear();
    assert_eq!(
        prior.snapshot.validate(&rules).unwrap_err().field,
        "episode_hash"
    );
    assert_eq!(snapshot.observation.members, ["TEST.000001.SZ"]);
}

#[test]
fn continuation_keeps_episode_but_snapshot_and_restart_identity_are_new() {
    let rules = EpisodeRules::baseline();
    let first = EpisodeSnapshot::new(
        context(10, 0),
        observation("one", &[]),
        EpisodeTransition::Started,
        vec![],
        &rules,
    )
    .unwrap();
    let parent = EpisodeParent {
        episode_id: first.episode_id.clone(),
        snapshot_id: first.snapshot_id.clone(),
        evidence: EpisodeMatchEvidence {
            common_members: 0,
            union_members: 0,
            same_origin: true,
            event_relation_ids: vec![],
        },
    };
    let next = EpisodeSnapshot::new(
        context(11, 1),
        observation("one", &[]),
        EpisodeTransition::Continued,
        vec![parent.clone()],
        &rules,
    )
    .unwrap();
    assert_eq!(first.episode_id, next.episode_id);
    assert_ne!(first.snapshot_id, next.snapshot_id);
    let restart = EpisodeSnapshot::new(
        context(17, 5),
        observation("one", &[]),
        EpisodeTransition::Restarted,
        vec![parent.clone()],
        &rules,
    )
    .unwrap();
    assert_ne!(first.episode_id, restart.episode_id);
    assert!(
        EpisodeSnapshot::new(
            context(11, 1),
            observation("one", &[]),
            EpisodeTransition::Continued,
            vec![parent.clone(), parent],
            &rules
        )
        .is_err()
    );
    assert!(
        EpisodeSnapshot::new(
            context(11, 1),
            observation("one", &[]),
            EpisodeTransition::Continued,
            vec![],
            &rules
        )
        .is_err()
    );
}
