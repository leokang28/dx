//! Original observation normalization, identities and exact groups, shared by fit and restore.
use super::*;
pub(super) struct PavInput {
    pub direction: Option<ValidationRankingDirection>,
    pub positives: usize,
    pub input_hash: String,
    pub groups: Vec<ValidationPavGroup>,
}

pub(super) fn prepare_input<E: From<DomainError>>(
    policy: &ComparisonTriggerPolicy,
    rows: &[ValidationPavObservation<'_>],
    rules: &ValidationRules,
    reserved: usize,
    check: &dyn Fn() -> std::result::Result<(), E>,
) -> std::result::Result<PavInput, E> {
    check()?;
    rules.validate()?;
    if rows.len() > rules.maximum_samples {
        return Err(capacity().into());
    }
    let direction = validation_ranking_direction(policy);
    if direction.is_none() && !rows.is_empty() {
        return Err(conflict("validation_pav_event").into());
    }
    let input_bytes = rows
        .iter()
        .try_fold(std::mem::size_of_val(rows), |n, row| {
            n.checked_add(row.sample_id.len())
                .and_then(|n| n.checked_add(row.score.len()))
                .ok_or_else(capacity)
        })?;
    let held = budget(
        rules.maximum_frozen_bytes,
        &[
            reserved,
            input_bytes,
            rows.len() * std::mem::size_of::<Parsed<'_>>(),
            rules.maximum_samples / 8,
            SCRATCH_BYTES,
        ],
    )?;
    let mut seen = vec![0u64; rules.maximum_samples / 64];
    let mut parsed = Vec::with_capacity(rows.len());
    let mut positives = 0;
    for (i, row) in rows.iter().enumerate() {
        if i % rules.batch_size == 0 {
            check()?;
        }
        if row.ordinal >= rules.maximum_samples {
            return Err(capacity().into());
        }
        if !digest(row.sample_id) {
            return Err(conflict("validation_pav_sample_id").into());
        }
        // Any supported plain Decimal fits29 coefficient digits plus a sign and decimal point.
        // Bound parser workspace before it formats an oversized invalid coefficient.
        if row.score.len() > 31 {
            return Err(DomainError::invalid(
                "validation_pav_score",
                "supported plain exact Decimal required",
            )
            .into());
        }
        let flag = 1u64 << (row.ordinal % 64);
        if seen[row.ordinal / 64] & flag != 0 {
            return Err(conflict("validation_pav_ordinal").into());
        }
        seen[row.ordinal / 64] |= flag;
        positives += usize::from(row.positive);
        parsed.push(Parsed {
            ordinal: row.ordinal,
            sample_id: row.sample_id,
            score: number(row.score)?.normalize(),
            positive: row.positive,
        });
    }
    check()?;
    parsed.sort_unstable_by_key(|row| row.sample_id);
    check()?;
    let mut input_hash = content_hash(&(
        VERSION,
        policy.content_hash(),
        &rules.calibration_policy,
        rows.len(),
    ))?;
    let mut previous = None;
    for chunk in parsed.chunks(rules.batch_size) {
        check()?;
        let mut values = Vec::with_capacity(chunk.len());
        for row in chunk {
            if previous == Some(row.sample_id) {
                return Err(conflict("validation_pav_sample_id").into());
            }
            previous = Some(row.sample_id);
            values.push((
                row.ordinal,
                row.sample_id,
                row.score.to_string(),
                row.positive,
            ));
        }
        input_hash = content_hash(&(VERSION, input_hash, values))?;
    }
    check()?;
    parsed.sort_unstable_by(|a, b| {
        let order = if direction == Some(ValidationRankingDirection::LowerPositive) {
            b.score.cmp(&a.score)
        } else {
            a.score.cmp(&b.score)
        };
        order.then_with(|| a.sample_id.cmp(b.sample_id))
    });
    check()?;
    let mut group_count = 0;
    for (i, row) in parsed.iter().enumerate() {
        if i % rules.batch_size == 0 {
            check()?;
        }
        group_count += usize::from(i == 0 || parsed[i - 1].score != row.score);
    }
    // Every group may become its own block; account for that before allocating either vector.
    budget(
        rules.maximum_frozen_bytes,
        &[held, group_count * (GROUP_BYTES + BLOCK_BYTES)],
    )?;
    let mut groups = Vec::with_capacity(group_count);
    let mut start = 0;
    while start < parsed.len() {
        check()?;
        let score = parsed[start].score;
        let (mut end, mut positive) = (start, 0);
        while end < parsed.len() && parsed[end].score == score {
            if end % rules.batch_size == 0 {
                check()?;
            }
            positive += usize::from(parsed[end].positive);
            end += 1;
        }
        let oriented = if direction == Some(ValidationRankingDirection::LowerPositive) {
            -score
        } else {
            score
        };
        groups.push(ValidationPavGroup {
            original_score: score.to_string(),
            oriented_score: oriented.normalize().to_string(),
            samples: end - start,
            positive,
        });
        start = end;
    }
    Ok(PavInput {
        direction,
        positives,
        input_hash,
        groups,
    })
}
