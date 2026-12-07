//! Synthetic metadata tests do not grant physical source authority.
use super::*;
use crate::{
    application::{
        comparison_member_sources::ComparisonMemberCandidate,
        research_members::ResearchMemberInventory,
    },
    domain::{comparison_link_features::tests::fixture, record::Provenance, time::Mode},
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn candidates() -> (ComparisonLinkCandidate, ComparisonMemberCandidate) {
    let (input, _) = fixture();
    let link = ComparisonLinkCandidate {
        sample_id: "synthetic-sample".into(),
        snapshot_id: "synthetic-snapshot".into(),
        population_member: true,
        observation: input.observation,
    };
    let member = ComparisonMemberCandidate {
        sample_id: link.sample_id.clone(),
        snapshot_id: link.snapshot_id.clone(),
        population_member: true,
        observation: link.observation.clone(),
    };
    (link, member)
}

#[test]
fn original_candidate_binding_checks_identity_members_clock_mode_and_population() {
    let (candidate, _) = candidates();
    let entry = CandidateEntry {
        members_hash: content_hash(&candidate.observation.members).unwrap(),
        observation_hash: content_hash(&candidate.observation).unwrap(),
        candidate: &candidate,
    };
    let mut original = crate::application::validation_row::tests::fixture()
        .bound_row(0)
        .original()
        .clone();
    original.sample_id = candidate.sample_id.clone();
    original.snapshot_id = candidate.snapshot_id.clone();
    original.member_count = candidate.observation.members.len();
    original.members_hash = entry.members_hash.clone();
    original.population_member = true;
    let context = original.context.clone();
    check_candidate(&original, &context, &entry).unwrap();
    for variant in 0..9 {
        let mut changed = original.clone();
        match variant {
            0 => changed.sample_id.push('x'),
            1 => changed.snapshot_id.push('x'),
            2 => changed.member_count += 1,
            3 => changed.members_hash = "f".repeat(64),
            4 => changed.population_member = false,
            5 => changed.context.trigger_at += chrono::Duration::microseconds(1),
            6 => changed.context.mode = Mode::StrictLive,
            7 => changed.context.provenance = Provenance::Source,
            8 => {
                changed.outcome.label = None;
                changed.isolation.stage = None;
            }
            _ => unreachable!(),
        }
        // Future qualification does not remove original observations from descriptive diagnostics.
        if variant == 8 {
            check_candidate(&changed, &context, &entry).unwrap();
        } else {
            assert_eq!(
                check_candidate(&changed, &context, &entry)
                    .unwrap_err()
                    .code(),
                "context_conflict"
            );
        }
    }
}

#[test]
fn candidate_index_rejects_incomplete_duplicate_and_different_original_observations() {
    let (link, member) = candidates();
    let links = [link];
    let mut members = [member];
    let mut bytes = 0;
    let index = candidate_index(&links, &members, &mut bytes, 512, &|| Ok(())).unwrap();
    assert_eq!(bytes, 512);
    assert!(std::ptr::eq(
        index[links[0].sample_id.as_str()].candidate,
        &links[0]
    ));
    assert!(candidate_index(&links, &members, &mut 0, 511, &|| Ok(())).is_err());
    assert!(candidate_index(&links, &[], &mut 0, 4096, &|| Ok(())).is_err());
    let original = members[0].observation.clone();
    for variant in 0..6 {
        members[0].observation = original.clone();
        members[0].sample_id = links[0].sample_id.clone();
        members[0].snapshot_id = links[0].snapshot_id.clone();
        members[0].population_member = true;
        match variant {
            0 => members[0].sample_id.push('x'),
            1 => members[0].snapshot_id.push('x'),
            2 => members[0].population_member = false,
            3 => members[0].observation.members.pop().map(|_| ()).unwrap(),
            4 => members[0].observation.omitted_name_hints += 1,
            5 => members[0].observation.source_observation_ids[0] = "f".repeat(64),
            _ => unreachable!(),
        }
        assert!(candidate_index(&links, &members, &mut 0, 4096, &|| Ok(())).is_err());
    }
    let (a, b) = candidates();
    let (c, d) = candidates();
    assert!(candidate_index(&[a, c], &[b, d], &mut 0, 4096, &|| Ok(())).is_err());
}

#[test]
fn candidate_index_last_cancellation_does_not_return_partial_index() {
    let (a, b) = candidates();
    let calls = AtomicUsize::new(0);
    let links = [a];
    let result = candidate_index(&links, &[b], &mut 0, 4096, &|| {
        if calls.fetch_add(1, Ordering::SeqCst) == 1 {
            Err(super::super::error::AppError::WorkTimeout)
        } else {
            Ok(())
        }
    });
    assert!(result.is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn selected_member_index_excludes_predecessors_and_rejects_missing_or_duplicate_origins() {
    let case = crate::domain::comparison_member_features::tests::case(
        41,
        "000001.SZ签订订单。000002.SZ签订订单。000003.SZ签订订单。000004.SZ签订订单。",
        "2026-11-17",
        "2026-11-30",
        None,
    );
    let selected = ResearchMemberRun {
        run: case.run,
        request: case.f.request,
        business_hash: "a".repeat(64),
        build_fingerprint: env!("DX_BUILD_FINGERPRINT").into(),
        rows: case.prepared.rows,
    };
    let mut predecessor = selected.clone();
    predecessor.run.id = uuid::Uuid::from_u128(40);
    let mut inventory = ResearchMemberInventory {
        source_day_hash: "b".repeat(64),
        selected_runs: vec![selected.run.id],
        selected_pool_rows: selected.rows.members.len(),
        closure_pool_rows: selected.rows.members.len() * 2,
        runs: vec![predecessor, selected],
        limitations: vec!["synthetic index metadata only".into()],
        content_hash: "c".repeat(64),
    };
    let index = selected_runs(&inventory, &mut 0, 512, &|| Ok(())).unwrap();
    assert_eq!(index.len(), 1);
    assert!(std::ptr::eq(
        *index.values().next().unwrap(),
        &inventory.runs[1]
    ));
    assert!(selected_runs(&inventory, &mut 0, 511, &|| Ok(())).is_err());
    inventory.selected_runs = vec![uuid::Uuid::from_u128(42)];
    assert!(selected_runs(&inventory, &mut 0, 4096, &|| Ok(())).is_err());
    inventory.selected_runs = inventory.runs.iter().map(|r| r.run.id).collect();
    assert!(selected_runs(&inventory, &mut 0, 4096, &|| Ok(())).is_err());
    inventory.selected_runs.clear();
    assert!(
        selected_runs(&inventory, &mut 0, 0, &|| Ok(()))
            .unwrap()
            .is_empty()
    );
}
