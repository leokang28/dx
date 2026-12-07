//! Reuse must preserve full source validation, original proof bytes and ownership.
use super::*;
use crate::application::comparison_state_proof::{
    PreparedStateEpisodeWindow, PreparedStateEpisodes, verify_state_feature_source_prepared,
};
use std::collections::BTreeSet;

fn prepared_verify(
    c: &Case,
    window: &PreparedStateEpisodeWindow,
    cancelled: impl Fn() -> bool,
) -> crate::application::error::Result<ComparisonStateProof> {
    verify_state_feature_source_prepared(
        ComparisonStateVerification {
            state: &c.state,
            reports: &c.reports,
            receipts: &c.receipts,
            episodes: window.sources(),
            members: &c.members,
            member_proofs: &c.proofs,
            previous: None,
        },
        &ComparisonRules::baseline(),
        cancelled,
        window,
    )
}

#[test]
fn comparison_state_episode_reuse_preserves_complete_proofs_and_source_allocations() {
    for (current, prior) in [(true, true), (true, false), (false, true), (false, false)] {
        let c = case(current, prior);
        let original = serde_json::to_vec(&verify(&c, None).unwrap()).unwrap();
        let sources = c.episodes.clone();
        let addresses: BTreeMap<_, _> = sources
            .iter()
            .map(|(id, e)| (*id, e.snapshots.as_ptr()))
            .collect();
        let ids = sources.keys().copied().collect();
        let body = serde_json::to_vec(&sources).unwrap();
        let mut prepared = PreparedStateEpisodes::new(sources, &|| false).unwrap();
        for _ in 0..2 {
            let mut remaining = 7;
            let actual = prepared
                .with_window(&ids, &mut remaining, |window| {
                    for (id, e) in window.sources() {
                        assert_eq!(e.snapshots.as_ptr(), addresses[id]);
                    }
                    prepared_verify(&c, window, || false)
                })
                .unwrap();
            assert_eq!(remaining, 0);
            assert_eq!(serde_json::to_vec(&actual).unwrap(), original);
            assert_eq!(serde_json::to_vec(prepared.sources()).unwrap(), body);
        }
        assert_eq!(serde_json::to_vec(&prepared.into_sources()).unwrap(), body);
    }
}

#[test]
fn comparison_state_episode_reuse_rejects_missing_and_capacity_without_losing_sources() {
    let c = case(false, false);
    let original = serde_json::to_vec(&c.episodes).unwrap();
    let ids: BTreeSet<_> = c.episodes.keys().copied().collect();
    let mut prepared = PreparedStateEpisodes::new(c.episodes, &|| false).unwrap();
    for (selected, mut remaining) in [
        (BTreeSet::from([Uuid::from_u128(99999)]), 100),
        (ids.clone(), 6),
    ] {
        let before = remaining;
        assert!(
            prepared
                .with_window(
                    &selected,
                    &mut remaining,
                    |_| -> crate::application::error::Result<()> {
                        panic!("invalid input must not reach callback")
                    }
                )
                .is_err()
        );
        assert_eq!(remaining, before);
        assert_eq!(serde_json::to_vec(prepared.sources()).unwrap(), original);
    }
    for selected in [
        BTreeSet::new(),
        BTreeSet::from([*ids.first().unwrap()]),
        ids,
    ] {
        assert!(
            prepared
                .with_window(
                    &selected,
                    &mut 7,
                    |_| -> crate::application::error::Result<()> {
                        Err(
                            crate::domain::state_inputs::conflict("synthetic_callback_failure")
                                .into(),
                        )
                    }
                )
                .is_err()
        );
        assert_eq!(serde_json::to_vec(prepared.sources()).unwrap(), original);
    }
}

#[test]
fn comparison_state_episode_reuse_validates_all_snapshots_and_source_identity() {
    let c = case(false, false);
    for change in 0..4 {
        let mut sources = c.episodes.clone();
        let e = sources.values_mut().next().unwrap();
        match change {
            0 => e.id = Uuid::from_u128(99999),
            1 => e.snapshots.push(e.snapshots[0].clone()),
            2 => e.snapshots[0].context.as_of += Duration::microseconds(1),
            _ => {
                let mut unrelated = e.snapshots[0].clone();
                unrelated.episode_id = hash("synthetic_unselected_episode");
                e.snapshots.push(unrelated);
            }
        }
        assert!(
            PreparedStateEpisodes::new(sources, &|| false).is_err(),
            "{change}"
        );
    }
    assert!(PreparedStateEpisodes::new(c.episodes, &|| true).is_err());
}

#[test]
fn comparison_state_episode_reuse_does_not_authorize_foreign_bodies_or_skip_run_checks() {
    let mut c = case(true, true);
    let ids = c.episodes.keys().copied().collect();
    let mut prepared = PreparedStateEpisodes::new(c.episodes.clone(), &|| false).unwrap();
    prepared
        .with_window(&ids, &mut 7, |window| {
            assert!(
                verify_state_feature_source_prepared(
                    ComparisonStateVerification {
                        state: &c.state,
                        reports: &c.reports,
                        receipts: &c.receipts,
                        episodes: &c.episodes,
                        members: &c.members,
                        member_proofs: &c.proofs,
                        previous: None,
                    },
                    &ComparisonRules::baseline(),
                    || false,
                    window,
                )
                .is_err(),
                "same bytes at another owner are not the prepared window"
            );
            assert!(prepared_verify(&c, window, || true).is_err());
            c.state.input.input.days[0].candidate = Some(false);
            assert!(prepared_verify(&c, window, || false).is_err());
            Ok(())
        })
        .unwrap();
}

#[test]
fn comparison_state_episode_reuse_keeps_each_run_future_boundary() {
    let c = case(false, false);
    let mut sources = c.episodes.clone();
    let mut future = sources.values().last().unwrap().clone();
    future.id = Uuid::from_u128(99999);
    future.context.as_of += Duration::days(1);
    future.context.session_date += Duration::days(1);
    future.snapshots = future
        .snapshots
        .iter()
        .map(|s| {
            EpisodeSnapshot::new(
                future.context.clone(),
                s.observation.clone(),
                s.transition,
                s.parents.clone(),
                &EpisodeRules::baseline(),
            )
            .unwrap()
        })
        .collect();
    sources.insert(future.id, future);
    let ids = sources.keys().copied().collect();
    let mut prepared = PreparedStateEpisodes::new(sources, &|| false).unwrap();
    assert!(
        prepared
            .with_window(&ids, &mut 7, |window| prepared_verify(&c, window, || false))
            .is_err()
    );
}
