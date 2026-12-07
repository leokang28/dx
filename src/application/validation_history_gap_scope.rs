use super::*;
use std::collections::BTreeSet;

pub(super) struct Row<'a> {
    pub ordinal: usize,
    pub stage: Option<ResearchStage>,
    pub label: usize,
    pub key: &'a ValidationObservationKey,
    pub overlaps: bool,
}
pub(super) fn row(r: &ValidationResearchInputObservation) -> Row<'_> {
    Row {
        ordinal: r.ordinal(),
        stage: r.stage(),
        label: match r.label() {
            None => 2,
            Some(l) if l.value.is_some() => 0,
            Some(_) => 1,
        },
        key: r.key(),
        overlaps: r.scope_source().is_some(),
    }
}
#[derive(Debug, Default)]
pub(super) struct Group {
    pub rows: usize,
    pub labels: [usize; 3],
    pub overlap_rows: usize,
    pub observations: Vec<ValidationObservationKey>,
}
pub(super) fn collect<'a>(
    rows: impl IntoIterator<Item = Row<'a>>,
    held: usize,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<[Group; 5]> {
    let mut groups: [Group; 5] = std::array::from_fn(|_| Group::default());
    let mut keys: [BTreeSet<&ValidationObservationKey>; 5] =
        std::array::from_fn(|_| BTreeSet::new());
    let mut unique = 0usize;
    for (ordinal, row) in rows.into_iter().enumerate() {
        tick(visits, 1, check)?;
        if ordinal != row.ordinal || row.label >= 3 {
            return Err(conflict("validation_history_gap_row").into());
        }
        let at = PURPOSES
            .iter()
            .position(|s| *s == row.stage)
            .ok_or_else(|| conflict("validation_history_gap_stage"))?;
        let group = &mut groups[at];
        group.rows += 1;
        group.labels[row.label] += 1;
        if row.overlaps {
            group.overlap_rows += 1;
            if !keys[at].contains(row.key) {
                unique += 1;
                space(&[
                    held,
                    4096,
                    unique
                        .checked_mul(512)
                        .ok_or_else(|| conflict("validation_history_gap_workspace"))?,
                ])?;
                keys[at].insert(row.key);
            }
        }
    }
    for (group, keys) in groups.iter_mut().zip(keys) {
        for key in keys {
            tick(visits, 1, check)?;
            group.observations.push(key.clone());
        }
    }
    check()?;
    Ok(groups)
}
pub(super) fn stage(value: &Value) -> Result<Option<ResearchStage>> {
    if value.is_null() {
        return Ok(None);
    }
    match value.as_str() {
        Some("train") => Ok(Some(ResearchStage::Train)),
        Some("tune") => Ok(Some(ResearchStage::Tune)),
        Some("calibration") => Ok(Some(ResearchStage::Calibration)),
        Some("test") => Ok(Some(ResearchStage::Test)),
        _ => Err(conflict("validation_history_gap_stage").into()),
    }
}
/// Every saved key was physically checked in its original scope. Intersect it with the
/// original full current/old intersection, so different targets never invent an overlap.
pub(super) fn intersection(
    claim: &Value,
    shared: &[ValidationObservationKey],
    held: usize,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<Vec<ValidationObservationKey>> {
    let keys = claim["observations"]
        .as_array()
        .ok_or_else(|| conflict("validation_history_gap_claim"))?;
    let mut result = Vec::new();
    for key in keys {
        tick(
            visits,
            1 + shared.len().checked_ilog2().unwrap_or(0) as usize,
            check,
        )?;
        let at: chrono::NaiveDate = key["session_date"]
            .as_str()
            .ok_or_else(|| conflict("validation_history_gap_key"))?
            .parse()
            .map_err(|_| conflict("validation_history_gap_key"))?;
        let id = key["observation_id"]
            .as_str()
            .ok_or_else(|| conflict("validation_history_gap_key"))?;
        if let Ok(n) =
            shared.binary_search_by(|k| (k.session_date, k.observation_id.as_str()).cmp(&(at, id)))
        {
            space(&[held, 4096, (result.len() + 1) * 512])?;
            result.push(shared[n].clone());
        }
    }
    check()?;
    Ok(result)
}
