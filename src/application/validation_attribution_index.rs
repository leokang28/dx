//! Invocation-local borrowed indexes. These are not a cache across original sources.
use super::*;
use crate::application::{
    comparison_member_sources::ComparisonMemberCandidate, research_members::ResearchMemberInventory,
};

pub(super) struct CandidateEntry<'a> {
    pub candidate: &'a ComparisonLinkCandidate,
    pub members_hash: String,
    pub observation_hash: String,
}

pub(super) fn candidate_index<'a>(
    links: &'a [ComparisonLinkCandidate],
    members: &[ComparisonMemberCandidate],
    bytes: &mut usize,
    maximum: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<BTreeMap<&'a str, CandidateEntry<'a>>> {
    if links.len() != members.len() {
        return Err(conflict("validation_attribution_candidate_inventory").into());
    }
    let mut index = BTreeMap::new();
    for (link, member) in links.iter().zip(members) {
        check()?;
        // Digests plus borrowed key/value and BTree nodes, charged before insertion.
        *bytes = budget(maximum, &[*bytes, 512])?;
        let observation_hash = content_hash(&link.observation)?;
        if link.sample_id != member.sample_id
            || link.snapshot_id != member.snapshot_id
            || link.population_member != member.population_member
            || observation_hash != content_hash(&member.observation)?
        {
            return Err(conflict("validation_attribution_candidate_inventory").into());
        }
        let entry = CandidateEntry {
            candidate: link,
            members_hash: content_hash(&link.observation.members)?,
            observation_hash,
        };
        if index.insert(link.sample_id.as_str(), entry).is_some() {
            return Err(conflict("validation_attribution_duplicate_candidate").into());
        }
    }
    check()?;
    Ok(index)
}

pub(super) fn selected_runs<'a>(
    inventory: &'a ResearchMemberInventory,
    bytes: &mut usize,
    maximum: usize,
    check: &(dyn Fn() -> Result<()> + Sync),
) -> Result<BTreeMap<String, &'a ResearchMemberRun>> {
    let mut selected = BTreeMap::new();
    for item in &inventory.runs {
        check()?;
        if inventory.selected_runs.binary_search(&item.run.id).is_ok() {
            *bytes = budget(maximum, &[*bytes, 512])?;
            if selected
                .insert(item.run.frozen_context.origin.theme_id()?, item)
                .is_some()
            {
                return Err(conflict("validation_attribution_duplicate_member_selection").into());
            }
        }
    }
    if selected.len() != inventory.selected_runs.len() {
        return Err(conflict("validation_attribution_missing_member_selection").into());
    }
    check()?;
    Ok(selected)
}
