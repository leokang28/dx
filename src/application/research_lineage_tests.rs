use super::*;
use crate::domain::{
    episode_contract::tests::observation,
    episode_match::tests::inputs,
    episode_tracking::track_episodes,
    record::Provenance,
    research_candidates::{
        ResearchCandidateSource, ResearchRawObservation, register_day_candidates,
    },
};

fn fixture() -> (ResearchCandidateDay, ResearchLineageInventory) {
    let members = ["000001.SZ", "000002.SZ", "000003.SZ"];
    let input = inputs(
        vec![observation("synthetic ancestor", &members)],
        vec![
            observation("synthetic split left", &members),
            observation("synthetic split right", &members),
        ],
    );
    let step = track_episodes(&input, || false).unwrap();
    assert_eq!(step.snapshots.len(), 2);
    assert!(step.snapshots.iter().all(|s| s.parents.len() == 1));
    let sorted: BTreeMap<_, _> = input
        .observations
        .iter()
        .map(|o| (o.theme_id().unwrap(), o))
        .collect();
    let projection: Vec<_> = sorted.into_values().collect();
    let raw: Vec<_> = projection
        .iter()
        .flat_map(|o| {
            o.source_observation_ids
                .iter()
                .map(|id| ResearchRawObservation {
                    id: id.clone(),
                    theme_id: o.theme_id().unwrap(),
                    origin: o.origin.clone(),
                    content_hash: content_hash(&("synthetic raw", id)).unwrap(),
                })
        })
        .collect();
    let day = register_day_candidates(
        &ResearchCandidateSource {
            episode_run_id: Uuid::from_u128(500),
            episode_hash: step.content_hash.clone(),
            evidence_run_id: input.context.source_run_id,
            evidence_hash: input.context.source_hash.clone(),
            report_id: Uuid::from_u128(600),
            report_hash: content_hash(&"synthetic report").unwrap(),
            input_manifest_id: input.context.input_manifest_id,
            as_of: input.context.as_of,
            session_date: input.context.session_date,
            projection_hash: content_hash(&projection).unwrap(),
            raw_observation_count: raw.len(),
            projected_observation_count: step.snapshots.len(),
            provenance: Provenance::Synthetic,
        },
        &raw,
        &step,
        &ResearchRules::baseline(),
    )
    .unwrap();
    let ancestor = &input.previous[0].snapshot;
    let aliases: [ResearchSnapshotReference; 2] = [1, 2].map(|id| ResearchSnapshotReference {
        run_id: Uuid::from_u128(id),
        snapshot_id: ancestor.snapshot_id.clone(),
    });
    let mut sources: Vec<_> = aliases
        .iter()
        .map(|reference| ResearchLineageSource {
            reference: reference.clone(),
            run_hash: content_hash(&"synthetic sealed ancestor").unwrap(),
            snapshot_hash: content_hash(ancestor).unwrap(),
            parents: vec![],
        })
        .collect();
    for (snapshot, parent) in step.snapshots.iter().zip(aliases) {
        sources.push(ResearchLineageSource {
            reference: ResearchSnapshotReference {
                run_id: day.source.episode_run_id,
                snapshot_id: snapshot.snapshot_id.clone(),
            },
            run_hash: step.content_hash.clone(),
            snapshot_hash: content_hash(snapshot).unwrap(),
            parents: vec![parent],
        });
    }
    sources.sort_by(|a, b| a.reference.cmp(&b.reference));
    let mut snapshots = step.snapshots.clone();
    snapshots.push(ancestor.clone());
    snapshots.sort_by(|a, b| a.snapshot_id.cmp(&b.snapshot_id));
    let mut inventory = ResearchLineageInventory {
        snapshots,
        sources,
        content_hash: "0".repeat(64),
    };
    inventory.content_hash = inventory.fingerprint(&ResearchRules::baseline()).unwrap();
    (day, inventory)
}

#[test]
fn physical_aliases_keep_three_canonical_nodes_and_both_split_branches() {
    let (day, lineage) = fixture();
    lineage.validate(&day, &ResearchRules::baseline()).unwrap();
    assert_eq!(lineage.snapshots.len(), 3);
    assert_eq!(lineage.sources.len(), 4);
    let encoded = serde_json::to_vec(&lineage).unwrap();
    let decoded: ResearchLineageInventory = serde_json::from_slice(&encoded).unwrap();
    decoded.validate(&day, &ResearchRules::baseline()).unwrap();
    assert_eq!(decoded.content_hash, lineage.content_hash);
}

#[test]
fn missing_physical_alias_cannot_be_replaced_by_an_equal_canonical_snapshot() {
    let (day, mut lineage) = fixture();
    lineage.sources.remove(0);
    lineage.content_hash = lineage.fingerprint(&ResearchRules::baseline()).unwrap();
    let error = lineage
        .validate(&day, &ResearchRules::baseline())
        .unwrap_err();
    match error {
        super::super::error::AppError::Domain(e) => {
            assert_eq!(e.field, "research_lineage_physical_parent")
        }
        e => panic!("{e:?}"),
    }
}

#[test]
fn frozen_root_body_and_source_capacity_are_checked_independently_of_canonical_hashes() {
    let (mut day, lineage) = fixture();
    day.samples[0].snapshot.observation.omitted_name_hints += 1;
    match lineage
        .validate(&day, &ResearchRules::baseline())
        .unwrap_err()
    {
        super::super::error::AppError::Domain(e) => assert_eq!(e.field, "research_lineage_root"),
        e => panic!("{e:?}"),
    }
    let (day, mut lineage) = fixture();
    lineage.sources =
        vec![lineage.sources[0].clone(); ResearchRules::baseline().maximum_lineage_snapshots + 1];
    assert_eq!(
        lineage
            .validate(&day, &ResearchRules::baseline())
            .unwrap_err()
            .code(),
        "capacity_exceeded"
    );
}
