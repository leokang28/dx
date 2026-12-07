//! Scope projection uses original trigger membership, never label or model eligibility.
use super::*;
use crate::application::validation_observation_scope::canonical_scope;
use crate::domain::{
    episode_contract::EpisodeSnapshot, research_partitions::ResearchStage,
    research_request::ResearchPartitions,
    validation_dependency_projection::daily_observation_identity,
};
use std::collections::BTreeMap;

pub(super) fn project(
    request: &ResearchRunRequest,
    source: &ResearchSourceIndex,
    held: usize,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<([usize; 5], ValidationTestObservationScope)> {
    let n = source.counts.registered_samples;
    if n > ValidationRules::baseline().maximum_samples {
        return Err(capacity("validation_registration_scope_rows").into());
    }
    let extra = budget(
        ValidationRules::baseline().maximum_frozen_bytes,
        &[
            source
                .lineage
                .snapshots
                .len()
                .checked_mul(128)
                .ok_or_else(|| capacity("validation_registration_scope_snapshots"))?,
            n.checked_mul(16)
                .ok_or_else(|| capacity("validation_registration_scope_rows"))?,
        ],
    )?;
    let held = space(&[held, extra, SCRATCH])?;
    let mut by_id = BTreeMap::new();
    for s in &source.lineage.snapshots {
        tick(visits, 1, check)?;
        if by_id.insert(s.snapshot_id.as_str(), s).is_some() {
            return Err(conflict("validation_registration_scope_snapshot").into());
        }
    }
    let mut rows = Vec::with_capacity(n);
    for day in &source.candidates {
        tick(visits, 1, check)?;
        for sample in &day.samples {
            tick(visits, 1, check)?;
            let snapshot = *by_id
                .get(sample.snapshot_id.as_str())
                .ok_or_else(|| conflict("validation_registration_scope_snapshot"))?;
            if rows.len() == n
                || snapshot.context.as_of != day.source.as_of
                || snapshot.context.session_date != day.source.session_date
            {
                return Err(conflict("validation_registration_scope_row").into());
            }
            rows.push(snapshot);
        }
    }
    if rows.len() != n {
        return Err(conflict("validation_registration_scope_count").into());
    }
    project_rows(
        (&request.target).into(),
        &request.partitions,
        &rows,
        held,
        visits,
        check,
    )
}
fn project_rows(
    target: ValidationObservationTarget,
    partitions: &ResearchPartitions,
    rows: &[&EpisodeSnapshot],
    held: usize,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<([usize; 5], ValidationTestObservationScope)> {
    check()?;
    partitions.validate()?;
    if rows.len() > ValidationRules::baseline().maximum_samples {
        return Err(capacity("validation_registration_scope_rows").into());
    }
    let held = space(&[held, rows.len() * 512, SCRATCH])?;
    let mut counts = [0; 5];
    let mut keys = Vec::new();
    for snapshot in rows {
        tick(visits, 1, check)?;
        let stage = partitions.stage_at(snapshot.context.as_of)?;
        let slot = stage.map_or(4, |s| {
            ResearchStage::ALL.iter().position(|v| *v == s).unwrap()
        });
        counts[slot] += 1;
        if stage == Some(ResearchStage::Test) {
            keys.push((
                snapshot.context.session_date,
                daily_observation_identity(snapshot)?,
            ));
        }
    }
    let scope = canonical_scope(
        target,
        keys.iter().map(|(day, id)| (*day, id.as_str())),
        counts[3],
        held,
        visits,
        check,
    )?;
    check()?;
    Ok((counts, scope))
}

#[cfg(test)]
#[path = "validation_registration_scope_tests.rs"]
mod tests;
