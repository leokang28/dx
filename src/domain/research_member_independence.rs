//! Trace original confirmations after local derivation and actual source verification.
//! A predecessor proof is produced by this same traversal, never supplied by a research request.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    member_pools::{Confirmation, ConfirmationBasis},
    member_reference::{ReferenceKind, ReferenceMember},
    member_request::MemberRunRequest,
    member_result::{MemberOutputManifest, MemberRows},
    member_state::MemberRole,
    member_window::WindowStatus,
    policy::content_hash,
    research_member_verification::VerifiedMemberDerivation,
    research_rules::ResearchRules,
    state_inputs::bounded_encoding,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use uuid::Uuid;

pub const INDEPENDENCE_POLICY: &str = "original-member-confirmation-ancestry-v1";

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchConfirmationProof {
    pub confirmation: Confirmation,
    pub origin_run_id: Uuid,
    pub origin_run_hash: String,
    pub independent: bool,
    pub limitations: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchReferenceProof {
    pub original: ReferenceMember,
    /// All confirmations active at the original freeze, including unqualified ancestry.
    pub confirmations: Vec<ResearchConfirmationProof>,
    pub independent: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchMemberAssessment {
    pub security_id: String,
    pub original_role: MemberRole,
    pub confirmations: Vec<ResearchConfirmationProof>,
    /// None means the original independent response could not be established, not a failure.
    pub independent_response_passed: Option<bool>,
    /// False requires a complete independent test; missing ancestry remains unknown.
    pub independently_confirmed: Option<bool>,
    pub limitations: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResearchMemberIndependence {
    pub run_id: Uuid,
    pub original_run_hash: String,
    pub as_of: DateTime<Utc>,
    pub origin_hash: String,
    pub policy_hash: String,
    pub previous_proof_hash: Option<String>,
    pub reference_kind: ReferenceKind,
    /// Original ranked pool, never filtered or replaced after observing eligibility.
    pub references: Vec<ResearchReferenceProof>,
    pub members: Vec<ResearchMemberAssessment>,
    pub content_hash: String,
}

impl ResearchMemberIndependence {
    pub fn fingerprint(&self) -> Result<String> {
        bounded_encoding(self, ResearchRules::baseline().maximum_frozen_bytes)?;
        content_hash(&(
            INDEPENDENCE_POLICY,
            self.run_id,
            &self.original_run_hash,
            self.as_of,
            &self.origin_hash,
            &self.policy_hash,
            &self.previous_proof_hash,
            self.reference_kind,
            &self.references,
            &self.members,
        ))
    }
}

fn conflict() -> DomainError {
    DomainError::new(
        "context_conflict",
        "research_member_ancestry",
        "original confirmation must resolve to its actual verified source",
    )
}

fn retain(value: &impl Serialize, remaining: &mut usize) -> Result<()> {
    bounded_encoding(value, *remaining)?;
    let bytes = serde_json::to_vec(value).map_err(|_| conflict())?.len();
    *remaining = remaining.checked_sub(bytes).ok_or_else(conflict)?;
    Ok(())
}

/// Call only after verify_recorded_members and actual source proofs for this run and parent.
/// The full registered response control keeps every original reference, even when unsuitable.
pub fn assess_independent_members(
    run_id: Uuid,
    request: &MemberRunRequest,
    output: &MemberOutputManifest,
    rows: &MemberRows,
    verified: &VerifiedMemberDerivation,
    previous: Option<&ResearchMemberIndependence>,
) -> Result<ResearchMemberIndependence> {
    output.validate()?;
    request.validate_recorded()?;
    let origin_hash = content_hash(&verified.pools.origin)?;
    let policy_hash = content_hash(&(INDEPENDENCE_POLICY, request.rules.content_hash()?))?;
    if run_id.is_nil()
        || !digest(&output.content_hash)
        || rows.members.len() != output.member_hashes.len()
        || rows
            .members
            .windows(2)
            .any(|m| m[0].security_id >= m[1].security_id)
        || rows
            .members
            .iter()
            .any(|m| content_hash(m).ok().as_ref() != output.member_hashes.get(&m.security_id))
    {
        return Err(conflict());
    }
    match (request.previous_member_run_id, previous) {
        (None, None) if output.frozen_context.previous_content_hash.is_none() => {}
        (Some(id), Some(p))
            if p.run_id == id
                && p.original_run_hash.as_str()
                    == output
                        .frozen_context
                        .previous_content_hash
                        .as_deref()
                        .unwrap_or("")
                && p.as_of < output.frozen_context.freeze_context.as_of
                && p.origin_hash == origin_hash
                && p.policy_hash == policy_hash
                && p.content_hash == p.fingerprint()? => {}
        _ => return Err(conflict()),
    }
    let mut parent = BTreeMap::new();
    if let Some(p) = previous {
        for member in &p.members {
            for proof in &member.confirmations {
                if parent
                    .insert(
                        (
                            member.security_id.as_str(),
                            content_hash(&proof.confirmation)?,
                        ),
                        proof,
                    )
                    .is_some()
                {
                    return Err(conflict());
                }
            }
        }
    }
    let inherited = |security: &str, c: &Confirmation| -> Result<ResearchConfirmationProof> {
        parent
            .get(&(security, content_hash(c)?))
            .map(|proof| (*proof).clone())
            .ok_or_else(conflict)
    };
    let prior: BTreeMap<_, _> = verified
        .pools
        .prior_assessments
        .iter()
        .map(|m| (m.security_id.as_str(), m))
        .collect();
    let mut retained = ResearchRules::baseline().maximum_frozen_bytes;
    let mut references = Vec::new();
    for original in &verified.references.response {
        let confirmations = prior
            .get(original.security_id.as_str())
            .map(|p| {
                p.active
                    .iter()
                    .map(|c| inherited(&original.security_id, c))
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()?
            .unwrap_or_default();
        let reference = ResearchReferenceProof {
            original: original.clone(),
            independent: confirmations.iter().any(|p| p.independent),
            confirmations,
        };
        retain(&reference, &mut retained)?;
        references.push(reference);
    }
    let mut response_limits = Vec::new();
    if verified.references.response_kind == ReferenceKind::Bootstrap {
        response_limits.push("bootstrap_reference_pool".to_owned());
    }
    // Do not prune either a peer or part of the original family-wise control.
    for reference in &references {
        if !reference.independent {
            response_limits.push(format!(
                "reference_not_independently_confirmed:{}",
                reference.original.security_id
            ));
        }
    }
    if references.len() <= usize::from(request.rules.minimum_peers) {
        response_limits.push("independent_reference_pool_too_small".into());
    }
    if verified.window.status != WindowStatus::Ready {
        response_limits.push("validation_window_not_ready".into());
    }
    if verified.response.null.status != "complete" {
        response_limits.push("response_control_not_complete".into());
    }
    let core: BTreeMap<_, _> = verified
        .core
        .iter()
        .map(|c| (c.security_id.as_str(), c))
        .collect();
    let response: BTreeMap<_, _> = verified
        .response
        .results
        .iter()
        .map(|r| (r.observation.security_id.as_str(), r))
        .collect();
    let response_hash = content_hash(&verified.response)?;
    let mut members = Vec::new();
    for member in &rows.members {
        let mut limitations = response_limits.clone();
        let tested = response.get(member.security_id.as_str());
        match tested {
            Some(r) if r.observation.status == "qualified" => {}
            Some(r) => limitations.push(format!("response_status:{}", r.observation.status)),
            None => limitations.push("no_current_response_trial".into()),
        }
        let independent_response_passed = if limitations.is_empty() {
            tested.map(|r| r.passed)
        } else {
            None
        };
        let expected_response = Confirmation {
            confirmed_at: request.evaluation_context.as_of,
            basis: ConfirmationBasis::Responsive {
                validation_hash: content_hash(&(
                    &output.business_hash,
                    &response_hash,
                    &member.security_id,
                ))?,
                session_date: verified.window.evaluation_date,
            },
        };
        let mut confirmations = Vec::new();
        for c in &member.confirmations {
            let fact = core
                .get(member.security_id.as_str())
                .is_some_and(|p| p.eligible && !p.conflict && p.confirmations.contains(c));
            let proof = if fact || (tested.is_some_and(|r| r.passed) && *c == expected_response) {
                ResearchConfirmationProof {
                    confirmation: c.clone(),
                    origin_run_id: run_id,
                    origin_run_hash: output.content_hash.clone(),
                    independent: fact || independent_response_passed == Some(true),
                    limitations: if fact { vec![] } else { limitations.clone() },
                }
            } else {
                inherited(&member.security_id, c)?
            };
            retain(&proof, &mut retained)?;
            confirmations.push(proof);
        }
        let independently_confirmed = if confirmations.iter().any(|c| c.independent) {
            Some(true)
        } else if independent_response_passed == Some(false) {
            Some(false)
        } else {
            None
        };
        retain(&(&member.security_id, &limitations), &mut retained)?;
        members.push(ResearchMemberAssessment {
            security_id: member.security_id.clone(),
            original_role: member.membership,
            confirmations,
            independent_response_passed,
            independently_confirmed,
            limitations,
        });
    }
    let mut result = ResearchMemberIndependence {
        run_id,
        original_run_hash: output.content_hash.clone(),
        as_of: request.evaluation_context.as_of,
        origin_hash,
        policy_hash,
        previous_proof_hash: previous.map(|p| p.content_hash.clone()),
        reference_kind: verified.references.response_kind,
        references,
        members,
        content_hash: String::new(),
    };
    result.content_hash = result.fingerprint()?;
    Ok(result)
}

#[cfg(test)]
#[path = "research_member_independence_tests.rs"]
pub(crate) mod tests;
