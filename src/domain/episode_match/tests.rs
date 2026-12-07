use super::*;
use crate::domain::{
    episode_contract::tests::{context, observation},
    episode_inputs::{EpisodeCoverage, EpisodeCoverageStatus, EpisodeEventRelation},
    news_result::EventRelationRequest,
    policy::content_hash,
    record::Provenance,
};
use uuid::Uuid;

pub(crate) fn inputs(
    previous: Vec<EpisodeObservation>,
    current: Vec<EpisodeObservation>,
) -> EpisodeInputs {
    let rules = EpisodeRules::baseline();
    EpisodeInputs {
        context: context(11, 1),
        rules: rules.clone(),
        provenance: Provenance::Synthetic,
        observations: current,
        previous: previous
            .into_iter()
            .map(|o| EpisodePrior {
                snapshot: EpisodeSnapshot::new(
                    context(10, 0),
                    o,
                    EpisodeTransition::Started,
                    vec![],
                    &rules,
                )
                .unwrap(),
                missing_sessions: 0,
                unknown_sessions: 0,
            })
            .collect(),
        restart_candidates: vec![],
        event_relations: vec![],
        coverage: EpisodeCoverage {
            news: EpisodeCoverageStatus::Complete,
            market: EpisodeCoverageStatus::Complete,
            business: EpisodeCoverageStatus::Unavailable,
        },
    }
}

#[test]
fn exact_half_overlap_and_minimum_members_have_distinct_boundaries() {
    let previous = observation(
        "prior",
        &["000001.SZ", "000002.SZ", "000003.SZ", "000004.SZ"],
    );
    let exact = observation(
        "exact",
        &[
            "000001.SZ",
            "000002.SZ",
            "000003.SZ",
            "000005.SZ",
            "000006.SZ",
        ],
    );
    let below = observation(
        "below",
        &[
            "000001.SZ",
            "000002.SZ",
            "000003.SZ",
            "000005.SZ",
            "000006.SZ",
            "000007.SZ",
        ],
    );
    let small = observation("small", &["000001.SZ", "000002.SZ"]);
    let input = inputs(vec![previous], vec![exact.clone(), below, small]);
    let result = match_episodes(&input, || false).unwrap();
    assert_eq!(result.candidate_pairs, 3);
    assert_eq!(result.edges.len(), 1);
    assert_eq!(result.edges[0].current_theme_id, exact.theme_id().unwrap());
    assert_eq!(result.edges[0].evidence.common_members, 3);
    assert_eq!(result.edges[0].evidence.union_members, 6);
    assert!(!result.edges[0].evidence.same_origin);
}

#[test]
fn unmapped_identity_and_visible_event_relation_do_not_invent_members() {
    let prior = observation("prior", &[]);
    let current = observation("updated", &[]);
    let mut input = inputs(vec![prior.clone()], vec![prior.clone(), current.clone()]);
    let relation = EpisodeEventRelation {
        relation: EventRelationRequest {
            from_event: prior.event_id().unwrap().into(),
            to_event: current.event_id().unwrap().into(),
            kind: "updates".into(),
            evidence_id: Uuid::from_u128(8),
            effective_at: input.context.as_of,
            known_at: input.context.as_of,
            reason: "synthetic update".into(),
        },
        provenance: Provenance::Synthetic,
    };
    input.event_relations.push(relation.clone());
    let result = match_episodes(&input, || false).unwrap();
    assert_eq!(result.edges.len(), 2);
    let update = result
        .edges
        .iter()
        .find(|e| e.current_theme_id == current.theme_id().unwrap())
        .unwrap();
    assert_eq!(update.evidence.common_members, 0);
    assert_eq!(
        update.evidence.event_relation_ids,
        [relation.identity().unwrap()]
    );
    input.event_relations[0].relation.kind = "refutes".into();
    let result = match_episodes(&input, || false).unwrap();
    assert_eq!(result.edges.len(), 1);
    assert!(result.edges[0].evidence.same_origin);
    input.event_relations[0].relation.known_at += chrono::Duration::seconds(1);
    assert_eq!(
        match_episodes(&input, || false).unwrap_err().field,
        "episode_event_relation"
    );
}

#[test]
fn duplicated_or_mixed_provenance_sources_cannot_change_matching_scope() {
    let one = observation("one", &["000001.SZ"]);
    let mut input = inputs(vec![one.clone()], vec![one.clone(), one.clone()]);
    assert_eq!(
        input.validate().unwrap_err().field,
        "episode_observation_set"
    );
    input.observations.pop();
    input.previous.push(input.previous[0].clone());
    assert_eq!(input.validate().unwrap_err().field, "episode_prior_set");
    input.previous.pop();
    input.observations[0].provenance = Provenance::Source;
    input.observations[0].members = vec!["000001.SZ".into()];
    assert_eq!(
        input.validate().unwrap_err().field,
        "episode_observation_set"
    );
    input.observations[0] = one;
    input.previous[0].missing_sessions = 4;
    assert!(input.validate().is_err());
}

#[test]
fn matching_is_order_independent_and_expired_evidence_is_separate() {
    let a = observation("one", &["000001.SZ", "000002.SZ", "000003.SZ"]);
    let b = observation("two", &["000001.SZ", "000002.SZ", "000003.SZ"]);
    let mut input = inputs(vec![a.clone(), b.clone()], vec![a, b]);
    let first = match_episodes(&input, || false).unwrap();
    input.previous.reverse();
    input.observations.reverse();
    let second = match_episodes(&input, || false).unwrap();
    assert_eq!(
        content_hash(&first).unwrap(),
        content_hash(&second).unwrap()
    );
    input.context = context(17, 5);
    input.restart_candidates = std::mem::take(&mut input.previous);
    for prior in &mut input.restart_candidates {
        prior.missing_sessions = 4;
    }
    let result = match_episodes(&input, || false).unwrap();
    assert_eq!(result.edges.len(), 4);
    assert!(result.edges.iter().all(|e| e.expired));
}

#[test]
fn budgets_and_cancellation_fail_without_publishing_partial_matches() {
    let one = observation("one", &["000001.SZ", "000002.SZ", "000003.SZ"]);
    let input = inputs(vec![one.clone()], vec![one]);
    for (pairs, operations, edges, field) in [
        (0, 100, 100, "episode_candidate_pairs"),
        (100, 1, 100, "episode_match_operations"),
        (100, 100, 0, "episode_edges"),
    ] {
        let budget = MatchBudget {
            max_pairs: pairs,
            max_operations: operations,
            max_edges: edges,
            ..MatchBudget::new(&input.rules)
        };
        let error = match_with_budget(&input, budget, &mut || false).unwrap_err();
        assert_eq!(error.code, "capacity_exceeded");
        assert_eq!(error.field, field);
    }
    assert_eq!(
        match_episodes(&input, || true).unwrap_err().code,
        "cancelled"
    );
}

#[test]
fn repeated_relation_evidence_exceeds_output_budget_before_returning_matches() {
    let old = observation("historical-event", &[]);
    let current = observation("updated-event", &[]);
    let mut input = inputs(vec![], vec![current.clone()]);
    input.context = context(27, 20);
    for index in 0..4 {
        let parents = input
            .restart_candidates
            .iter()
            .map(|prior| EpisodeParent {
                episode_id: prior.snapshot.episode_id.clone(),
                snapshot_id: prior.snapshot.snapshot_id.clone(),
                evidence: EpisodeMatchEvidence {
                    common_members: 0,
                    union_members: 0,
                    same_origin: true,
                    event_relation_ids: vec![],
                },
            })
            .collect();
        input.restart_candidates.push(EpisodePrior {
            snapshot: EpisodeSnapshot::new(
                context(1 + index * 5, index * 5),
                old.clone(),
                if index == 0 {
                    EpisodeTransition::Started
                } else {
                    EpisodeTransition::Restarted
                },
                parents,
                &input.rules,
            )
            .unwrap(),
            missing_sessions: 19 - index * 5,
            unknown_sessions: 0,
        });
    }
    input.event_relations = (1..=32)
        .map(|id| EpisodeEventRelation {
            relation: EventRelationRequest {
                from_event: old.event_id().unwrap().into(),
                to_event: current.event_id().unwrap().into(),
                kind: "updates".into(),
                evidence_id: Uuid::from_u128(id),
                effective_at: input.context.as_of,
                known_at: input.context.as_of,
                reason: "synthetic independent evidence".into(),
            },
            provenance: Provenance::Synthetic,
        })
        .collect();
    input.validate().unwrap();
    let matches = match_episodes(&input, || false).unwrap();
    assert_eq!(matches.edges.len(), 4);
    assert_eq!(matches.match_operations, 128);
    assert!(serde_json::to_vec(&matches).unwrap().len() > 4096);

    // Scale only the private computation budget; public rules stay registered.
    // A production-sized variant has 100 parents x 100000 relations: it fits
    // input/pair/operation limits but creates more than 64 MiB of output IDs.
    input.rules.max_output_bytes = 4096;
    let budget = MatchBudget::new(&input.rules);
    let error = match_with_budget(&input, budget, &mut || false).unwrap_err();
    assert_eq!(error.code, "capacity_exceeded");
    assert_eq!(error.field, "episode_output_bytes");
}

#[test]
fn relation_byte_budget_counts_each_parent_once_and_rejects_before_insertion() {
    let mut budget = MatchBudget {
        max_output_bytes: 132, // Exactly two JSON strings containing SHA-256 hashes.
        ..MatchBudget::new(&EpisodeRules::baseline())
    };
    let mut candidates = BTreeMap::new();
    let relation_id = content_hash(&"synthetic relation").unwrap();
    budget
        .add_relation(&mut candidates, 0, &relation_id, &mut || false)
        .unwrap();
    budget
        .add_relation(&mut candidates, 0, &relation_id, &mut || false)
        .unwrap();
    budget
        .add_relation(&mut candidates, 1, &relation_id, &mut || false)
        .unwrap();
    assert_eq!(budget.relation_bytes, 132);
    assert_eq!(candidates[&0].relations.len(), 1);
    assert_eq!(candidates[&1].relations.len(), 1);

    let error = budget
        .add_relation(&mut candidates, 2, &relation_id, &mut || false)
        .unwrap_err();
    assert_eq!(error.code, "capacity_exceeded");
    assert_eq!(error.field, "episode_output_bytes");
    assert_eq!(budget.relation_bytes, 132);
    assert!(candidates[&2].relations.is_empty());
}

#[test]
fn unmapped_unrelated_news_do_not_create_a_quadratic_candidate_matrix() {
    let previous = (0..200)
        .map(|i| observation(&format!("old{i}"), &[]))
        .collect();
    let current = (0..200)
        .map(|i| observation(&format!("new{i}"), &[]))
        .collect();
    let result = match_episodes(&inputs(previous, current), || false).unwrap();
    assert!(result.edges.is_empty());
    assert_eq!(result.candidate_pairs, 0);
    assert_eq!(result.match_operations, 0);
}
