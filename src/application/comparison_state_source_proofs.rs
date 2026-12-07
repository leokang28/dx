//! Rebuild state comparison tokens from the exact physical source closure.
use super::{ComparisonStateMaterial, StateSelection};
use crate::{
    application::{
        comparison_member_sources::verify_original_member,
        comparison_samples::size,
        comparison_state_proof::{
            ComparisonStateProof, ComparisonStateVerification, PreparedStateEpisodes,
            verify_state_feature_source_prepared,
        },
        error::Result,
        research_state_episodes::verify_episode_predecessor,
        research_state_evidence::ResearchStateEvidence,
        research_states::ResearchStateRun,
    },
    domain::{
        comparison_features::ComparisonSourceReference,
        comparison_member_features::ComparisonMemberProof, comparison_rules::ComparisonRules,
        policy::content_hash, research_capabilities::ResearchFeatureFamily,
        state_features::check_cancelled, state_inputs::conflict, time::TimeEvidence,
    },
};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Debug, Serialize)]
pub(super) struct StateSourceProofs {
    pub members: BTreeMap<Uuid, ComparisonMemberProof>,
    /// Complete receipt clocks include each member's physical ancestry.
    pub member_received_at: BTreeMap<Uuid, DateTime<Utc>>,
    pub states: BTreeMap<Uuid, ComparisonStateProof>,
    pub source_by_run: BTreeMap<Uuid, String>,
    pub sources: BTreeMap<String, ComparisonSourceReference>,
}

#[track_caller]
fn retain(value: &impl Serialize, remaining: &mut usize) -> Result<()> {
    let bytes = size(value, *remaining)?;
    *remaining = remaining
        .checked_sub(bytes)
        .ok_or_else(|| conflict("comparison_state_proof_budget"))?;
    Ok(())
}

/// Check each complete subset before allocating another owned copy.
fn subset<T: Clone + Serialize>(
    ids: &BTreeSet<Uuid>,
    values: &BTreeMap<Uuid, T>,
    remaining: &mut usize,
) -> Result<BTreeMap<Uuid, T>> {
    let refs: BTreeMap<_, _> = ids
        .iter()
        .map(|id| {
            Ok((
                *id,
                values
                    .get(id)
                    .ok_or_else(|| conflict("comparison_state_source_subset"))?,
            ))
        })
        .collect::<Result<_>>()?;
    retain(&refs, remaining)?;
    Ok(refs
        .into_iter()
        .map(|(id, value)| (id, value.clone()))
        .collect())
}

/// Move already-accounted bodies, preserving their single retained ownership.
/// Two new map envelopes cost at most the complete encoding of two empty maps.
fn take_subset<T>(
    ids: &BTreeSet<Uuid>,
    values: &mut BTreeMap<Uuid, T>,
    remaining: &mut usize,
) -> Result<BTreeMap<Uuid, T>> {
    if ids.iter().any(|id| !values.contains_key(id)) {
        return Err(conflict("comparison_state_source_subset").into());
    }
    retain(
        &(BTreeMap::<Uuid, ()>::new(), BTreeMap::<Uuid, ()>::new()),
        remaining,
    )?;
    Ok(ids
        .iter()
        .map(|id| (*id, values.remove(id).expect("all source ids checked")))
        .collect())
}

/// Window episodes plus only the original path needed to find the first observation.
fn episode_ids(
    run: &ResearchStateRun,
    episodes: &BTreeMap<
        Uuid,
        crate::application::research_state_episodes::ResearchStateEpisodeSource,
    >,
    cancelled: &impl Fn() -> bool,
) -> Result<BTreeSet<Uuid>> {
    let mut ids: BTreeSet<_> = run
        .input
        .input
        .days
        .iter()
        .map(|d| d.episode_run_id)
        .collect();
    let mut id = run
        .input
        .input
        .days
        .first()
        .ok_or_else(|| conflict("comparison_state_window"))?
        .episode_run_id;
    let mut seen = BTreeSet::new();
    loop {
        check_cancelled(cancelled)?;
        if !seen.insert(id) {
            return Err(conflict("comparison_state_episode_branch").into());
        }
        let source = episodes
            .get(&id)
            .ok_or_else(|| conflict("comparison_state_episode_source"))?;
        ids.insert(id);
        if source
            .snapshots
            .iter()
            .any(|s| s.episode_id == run.request.episode_id)
        {
            break;
        }
        let previous = source
            .previous_run_id
            .and_then(|id| episodes.get(&id))
            .ok_or_else(|| conflict("comparison_state_episode_anchor"))?;
        verify_episode_predecessor(source, previous)?;
        id = previous.id;
    }
    Ok(ids)
}

impl StateSourceProofs {
    pub(super) fn verify(
        plan: &StateSelection,
        mut material: ComparisonStateMaterial,
        evidence: &ResearchStateEvidence,
        retained: &mut usize,
        cancelled: &impl Fn() -> bool,
    ) -> Result<(Self, ComparisonStateMaterial)> {
        let mut result = Self {
            members: BTreeMap::new(),
            member_received_at: BTreeMap::new(),
            states: BTreeMap::new(),
            source_by_run: BTreeMap::new(),
            sources: BTreeMap::new(),
        };
        result.verify_members(&material, retained, cancelled)?;
        let receipt_refs: BTreeMap<_, _> =
            evidence.receipts.iter().map(|r| (r.report_id, r)).collect();
        let mut receipt_budget = *retained;
        // Check the complete temporary union before copying its bodies.
        retain(&receipt_refs, &mut receipt_budget)?;
        let receipts: BTreeMap<_, _> = receipt_refs
            .into_iter()
            .map(|(id, r)| (id, r.clone()))
            .collect();
        let original: BTreeMap<_, _> = evidence.runs.iter().map(|r| (r.run_id, r)).collect();
        let mut ordered: Vec<_> = material.inputs.inventory.runs.iter().collect();
        ordered.sort_by_key(|r| (r.input.input.days.last().map(|d| d.as_of), r.id));
        if original.len() != ordered.len()
            || original.len() != evidence.runs.len()
            || receipts.len() != evidence.receipts.len()
        {
            return Err(conflict("comparison_state_proof_inventory").into());
        }
        // The owner validates every snapshot once, then exposes only immutable windows.
        // Account for the temporary empty map left in material while it owns the bodies.
        retain(&BTreeMap::<Uuid, ()>::new(), &mut receipt_budget)?;
        let mut episodes =
            PreparedStateEpisodes::new(std::mem::take(&mut material.episodes), cancelled)?;
        for run in ordered {
            check_cancelled(cancelled)?;
            let mut transient = receipt_budget;
            let report_ids = run.input.input.days.iter().map(|d| d.report_id).collect();
            let selected_members = run
                .request
                .sources
                .iter()
                .filter_map(|s| s.member_run_id)
                .chain(run.request.prior_member_run_id)
                .collect();
            let episodes_needed = episode_ids(run, episodes.sources(), cancelled)?;
            let mut reports = take_subset(&report_ids, &mut material.reports, &mut transient)?;
            let window_receipts = subset(&report_ids, &receipts, &mut transient)?;
            let mut members =
                take_subset(&selected_members, &mut material.members, &mut transient)?;
            let mut member_proofs =
                take_subset(&selected_members, &mut result.members, &mut transient)?;
            let previous = run
                .request
                .previous
                .as_ref()
                .map(|p| {
                    result
                        .states
                        .get(&p.run_id)
                        .ok_or_else(|| conflict("comparison_state_proof_order"))
                })
                .transpose()?;
            let (proof, episode_received) =
                episodes.with_window(&episodes_needed, &mut transient, |window| {
                    let proof = verify_state_feature_source_prepared(
                        ComparisonStateVerification {
                            state: run,
                            reports: &reports,
                            receipts: &window_receipts,
                            episodes: window.sources(),
                            members: &members,
                            member_proofs: &member_proofs,
                            previous,
                        },
                        &ComparisonRules::baseline(),
                        cancelled,
                        window,
                    )?;
                    let mut received = None;
                    // Discovery anchors may precede the first report in this state window.
                    for episode in window.sources().values() {
                        let receipt = receipts
                            .get(&episode.report_id)
                            .ok_or_else(|| conflict("comparison_state_episode_receipt"))?;
                        if receipt.report_hash != episode.report_hash {
                            return Err(conflict("comparison_state_episode_receipt").into());
                        }
                        received = Some(
                            received.map_or(receipt.latest_received_at, |at: DateTime<Utc>| {
                                at.max(receipt.latest_received_at)
                            }),
                        );
                    }
                    Ok((proof, received))
                })?;
            if content_hash(&proof.qualification)?
                != content_hash(
                    original
                        .get(&run.id)
                        .ok_or_else(|| conflict("comparison_state_original_proof"))?,
                )?
            {
                return Err(conflict("comparison_state_original_proof").into());
            }
            let mut received = proof
                .latest_supplied_receipt()
                .ok_or_else(|| conflict("comparison_state_receipt"))?;
            for id in &selected_members {
                received = received.max(
                    *result
                        .member_received_at
                        .get(id)
                        .ok_or_else(|| conflict("comparison_state_member_receipt"))?,
                );
            }
            if let Some(at) = episode_received {
                received = received.max(at);
            }
            if let Some(parent) = &run.request.previous {
                received =
                    received.max(result.sources[&result.source_by_run[&parent.run_id]].received_at);
            }
            let at = proof.snapshot.frame.as_of;
            let reference = ComparisonSourceReference {
                family: ResearchFeatureFamily::States,
                source_key: format!("state_run:{}", run.id),
                root_hash: proof.result_hash().into(),
                content_hash: proof.material_hash().into(),
                source_as_of: at,
                known_at: TimeEvidence::Unverified {
                    at,
                    reason: "original_state_window_cutoff; exploratory_source_timing".into(),
                },
                received_at: received,
                provenance: plan.context.provenance,
            };
            reference.validate_for(&plan.context)?;
            let id = reference.fingerprint()?;
            retain(&(&proof, &reference, &id, &id), &mut transient)?;
            retain(&(&proof, &reference, &id, &id), retained)?;
            retain(&(&proof, &reference, &id, &id), &mut receipt_budget)?;
            material.reports.append(&mut reports);
            material.members.append(&mut members);
            result.members.append(&mut member_proofs);
            result.states.insert(run.id, proof);
            result.source_by_run.insert(run.id, id.clone());
            result.sources.insert(id, reference);
        }
        material.episodes = episodes.into_sources();
        check_cancelled(cancelled)?;
        Ok((result, material))
    }

    fn verify_members(
        &mut self,
        material: &ComparisonStateMaterial,
        retained: &mut usize,
        cancelled: &impl Fn() -> bool,
    ) -> Result<()> {
        let by_run: BTreeMap<_, _> = material.members.iter().map(|(id, r)| (*id, r)).collect();
        let by_report: BTreeMap<_, _> = material
            .member_reports
            .iter()
            .map(|r| (r.report.id, r))
            .collect();
        let by_fact: BTreeMap<_, _> = material
            .member_facts
            .iter()
            .map(|r| (r.evidence.id, r))
            .collect();
        let receipts: BTreeMap<_, _> = material
            .member_receipts
            .iter()
            .map(|r| (r.report_id, r))
            .collect();
        let original: BTreeMap<_, _> = material
            .inputs
            .proofs
            .iter()
            .map(|p| (p.run_id, p))
            .collect();
        if by_run.len() != original.len()
            || original.len() != material.inputs.proofs.len()
            || receipts.len() != material.member_receipts.len()
            || by_report.len() != material.member_reports.len()
            || by_fact.len() != material.member_facts.len()
        {
            return Err(conflict("comparison_state_member_inventory").into());
        }
        let mut ordered: Vec<_> = material.members.values().collect();
        ordered.sort_by_key(|r| (r.run.context.as_of, r.run.id));
        for item in ordered {
            check_cancelled(cancelled)?;
            let fact = by_fact
                .get(&item.run.evidence_run_id)
                .ok_or_else(|| conflict("comparison_state_member_fact"))?;
            let freeze = by_report
                .get(&item.run.freeze_report_id)
                .ok_or_else(|| conflict("comparison_state_member_report"))?;
            let evaluation = by_report
                .get(&item.run.evaluation_report_id)
                .ok_or_else(|| conflict("comparison_state_member_report"))?;
            let mut transient = *retained;
            let proof = verify_original_member(
                item,
                fact,
                freeze,
                evaluation,
                &by_run,
                &self.members,
                &mut transient,
            )?;
            if content_hash(proof.independence())?
                != content_hash(
                    original
                        .get(&item.run.id)
                        .ok_or_else(|| conflict("comparison_state_member_original_proof"))?,
                )?
            {
                return Err(conflict("comparison_state_member_original_proof").into());
            }
            let mut received = fact
                .latest_received_at
                .max(freeze.latest_received_at)
                .max(evaluation.latest_received_at);
            for report in [&freeze.report, &evaluation.report, &fact.report] {
                let receipt = receipts
                    .get(&report.id)
                    .ok_or_else(|| conflict("comparison_state_member_receipt"))?;
                if receipt.report_hash != report.content_hash
                    || receipt.manifest_id != report.input_manifest_id
                    || receipt.manifest_hash != report.summary.input_content_hash
                {
                    return Err(conflict("comparison_state_member_receipt").into());
                }
                received = received.max(receipt.latest_received_at);
            }
            if let Some(id) = item.run.previous_member_run_id {
                received = received.max(
                    *self
                        .member_received_at
                        .get(&id)
                        .ok_or_else(|| conflict("comparison_state_member_receipt_order"))?,
                );
            }
            retain(&(&proof, received), &mut transient)?;
            retain(&(&proof, received), retained)?;
            self.member_received_at.insert(item.run.id, received);
            self.members.insert(item.run.id, proof);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[derive(Serialize)]
    struct Body {
        content: String,
        #[serde(skip)]
        copies: Arc<AtomicUsize>,
    }
    impl Clone for Body {
        fn clone(&self) -> Self {
            self.copies.fetch_add(1, Ordering::Relaxed);
            Self {
                content: self.content.clone(),
                copies: self.copies.clone(),
            }
        }
    }

    #[test]
    fn comparison_state_source_subset_checks_shared_budget_before_copying() {
        let copies = Arc::new(AtomicUsize::new(0));
        let values = BTreeMap::from([(
            Uuid::from_u128(1),
            Body {
                content: "actual_body".into(),
                copies: copies.clone(),
            },
        )]);
        let ids = values.keys().copied().collect();
        let bytes = size(&values, 4096).unwrap();
        assert!(subset(&ids, &values, &mut (bytes - 1)).is_err());
        assert_eq!(copies.load(Ordering::Relaxed), 0);
        let mut remaining = bytes;
        let result = subset(&ids, &values, &mut remaining).unwrap();
        assert_eq!(copies.load(Ordering::Relaxed), 1);
        assert_eq!(remaining, 0);
        assert_eq!(result[&Uuid::from_u128(1)].content, "actual_body");
        assert!(subset(&ids, &values, &mut remaining).is_err());
        assert_eq!(copies.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn comparison_state_source_subset_missing_id_never_copies_partial_material() {
        let copies = Arc::new(AtomicUsize::new(0));
        let values = BTreeMap::from([(
            Uuid::from_u128(1),
            Body {
                content: "actual_body".into(),
                copies: copies.clone(),
            },
        )]);
        let ids = BTreeSet::from([Uuid::from_u128(1), Uuid::from_u128(2)]);
        let mut remaining = 4096;
        assert!(subset(&ids, &values, &mut remaining).is_err());
        assert_eq!(remaining, 4096);
        assert_eq!(copies.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn comparison_state_source_move_preserves_complete_bodies_without_copying() {
        let copies = Arc::new(AtomicUsize::new(0));
        let mut values = BTreeMap::from([
            (
                Uuid::from_u128(1),
                Body {
                    content: "原始正文".repeat(1024),
                    copies: copies.clone(),
                },
            ),
            (
                Uuid::from_u128(2),
                Body {
                    content: "second independent body".repeat(256),
                    copies: copies.clone(),
                },
            ),
        ]);
        let original = serde_json::to_vec(&values).unwrap();
        let all = values.keys().copied().collect::<BTreeSet<_>>();
        for ids in [BTreeSet::new(), BTreeSet::from([Uuid::from_u128(1)]), all] {
            let mut remaining = 7;
            let mut selected = take_subset(&ids, &mut values, &mut remaining).unwrap();
            assert_eq!(remaining, 0);
            assert!(selected.keys().eq(ids.iter()));
            assert!(values.keys().all(|id| !ids.contains(id)));
            assert!(serde_json::to_vec(&(&values, &selected)).unwrap().len() <= original.len() + 7);
            values.append(&mut selected);
            assert_eq!(serde_json::to_vec(&values).unwrap(), original);
            assert_eq!(copies.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn comparison_state_source_move_checks_all_ids_and_space_before_mutation() {
        let copies = Arc::new(AtomicUsize::new(0));
        let id = Uuid::from_u128(1);
        let mut values = BTreeMap::from([(
            id,
            Body {
                content: "untouched original".into(),
                copies: copies.clone(),
            },
        )]);
        let original = serde_json::to_vec(&values).unwrap();
        for (ids, allowance) in [
            (BTreeSet::from([id, Uuid::from_u128(2)]), 7),
            (BTreeSet::from([id]), 6),
        ] {
            let mut remaining = allowance;
            assert!(take_subset(&ids, &mut values, &mut remaining).is_err());
            assert_eq!(remaining, allowance);
            assert_eq!(serde_json::to_vec(&values).unwrap(), original);
            assert_eq!(copies.load(Ordering::Relaxed), 0);
        }
    }
}
