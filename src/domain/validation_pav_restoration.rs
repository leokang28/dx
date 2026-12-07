//! Reconstitute the exact stored numeric fit. No observations are selected and no fit is rerun.
use super::*;
use crate::domain::state_inputs::encoded_size;
use serde_json::Value;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredFit {
    version: String,
    calibration_policy: String,
    original_policy: Value,
    direction: Option<String>,
    status: ValidationPavStatus,
    eligible_samples: usize,
    positive_samples: usize,
    negative_samples: usize,
    input_hash: String,
    #[serde(deserialize_with = "exact_vec")]
    groups: Vec<ValidationPavGroup>,
    #[serde(deserialize_with = "exact_vec")]
    blocks: Vec<ValidationPavBlock>,
    content_hash: String,
}

// The input is an already measured Value array. Default serde Vec deserialization caps its
// first allocation and may grow past the admitted length. Reserve this exact native vector.
fn exact_vec<'de, D, T>(d: D) -> std::result::Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Exact<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Exact<T> {
        type Value = Vec<T>;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("measured frozen PAV array")
        }
        fn visit_seq<A: serde::de::SeqAccess<'de>>(
            self,
            mut seq: A,
        ) -> std::result::Result<Self::Value, A::Error> {
            use serde::de::Error;
            let n = seq
                .size_hint()
                .filter(|n| *n <= ValidationRules::baseline().maximum_samples)
                .ok_or_else(|| A::Error::custom("bounded exact array length required"))?;
            let mut result = Vec::with_capacity(n);
            for _ in 0..n {
                result.push(
                    seq.next_element()?
                        .ok_or_else(|| A::Error::custom("short frozen array"))?,
                );
            }
            if seq.next_element::<serde::de::IgnoredAny>()?.is_some() {
                return Err(A::Error::custom("long frozen array"));
            }
            Ok(result)
        }
    }
    d.deserialize_seq(Exact(std::marker::PhantomData))
}

/// Numeric consistency only; a saved document cannot attest original Calibration or publication.
/// `reserved` includes the borrowed JSON tree and every other live object. Native groups and
/// exact-ratio validation workspace are admitted here before deserializing their vectors.
pub fn restore_validation_pav<E: From<DomainError>>(
    body: &Value,
    policy: &ComparisonTriggerPolicy,
    rules: &ValidationRules,
    reserved: usize,
    check: &dyn Fn() -> std::result::Result<(), E>,
) -> std::result::Result<ValidationPavFit, E> {
    check()?;
    rules.validate()?;
    let groups = body["groups"]
        .as_array()
        .ok_or_else(|| conflict("validation_pav_saved_groups"))?;
    let blocks = body["blocks"]
        .as_array()
        .ok_or_else(|| conflict("validation_pav_saved_blocks"))?;
    if groups.len() > rules.maximum_samples || blocks.len() > groups.len() {
        return Err(capacity().into());
    }
    let bytes = encoded_size(body, rules.maximum_frozen_bytes)?;
    budget(
        rules.maximum_frozen_bytes,
        &[
            reserved,
            bytes,
            bytes,
            SCRATCH_BYTES,
            groups.len() * GROUP_BYTES,
            blocks.len() * BLOCK_BYTES,
        ],
    )?;
    check()?;
    let saved = StoredFit::deserialize(body).map_err(|_| conflict("validation_pav_saved_shape"))?;
    let direction = validation_ranking_direction(policy);
    let expected_direction = direction.map(|d| match d {
        ValidationRankingDirection::HigherPositive => "higher_positive",
        ValidationRankingDirection::LowerPositive => "lower_positive",
    });
    if saved.version != VERSION
        || saved.calibration_policy != rules.calibration_policy
        || saved.original_policy
            != serde_json::to_value(policy).map_err(|_| conflict("validation_pav_saved_policy"))?
        || saved.direction.as_deref() != expected_direction
        || !digest(&saved.input_hash)
        || !digest(&saved.content_hash)
        || saved.eligible_samples > rules.maximum_samples
        || saved.positive_samples.checked_add(saved.negative_samples)
            != Some(saved.eligible_samples)
    {
        return Err(conflict("validation_pav_saved_identity").into());
    }
    let status = if direction.is_none() {
        ValidationPavStatus::NotApplicable
    } else if saved.eligible_samples == 0 {
        ValidationPavStatus::NoEligibleSamples
    } else if saved.positive_samples == 0 {
        ValidationPavStatus::NegativeOnly
    } else if saved.negative_samples == 0 {
        ValidationPavStatus::PositiveOnly
    } else {
        ValidationPavStatus::Fitted
    };
    if saved.status != status || (direction.is_none() && saved.eligible_samples != 0) {
        return Err(conflict("validation_pav_saved_status").into());
    }
    let mut previous_score = None;
    let (mut samples, mut positive) = (0usize, 0usize);
    for group in &saved.groups {
        check()?;
        if group.original_score.len() > 31 || group.oriented_score.len() > 31 {
            return Err(conflict("validation_pav_saved_score").into());
        }
        let score = number(&group.original_score)?.normalize();
        let oriented = if direction == Some(ValidationRankingDirection::LowerPositive) {
            -score
        } else {
            score
        };
        if group.original_score != score.to_string()
            || group.oriented_score != oriented.normalize().to_string()
            || previous_score.is_some_and(|p| p >= oriented)
            || group.samples == 0
            || group.positive > group.samples
        {
            return Err(conflict("validation_pav_saved_group").into());
        }
        samples = samples
            .checked_add(group.samples)
            .filter(|n| *n <= saved.eligible_samples)
            .ok_or_else(|| conflict("validation_pav_saved_group_counts"))?;
        positive = positive
            .checked_add(group.positive)
            .filter(|n| *n <= saved.positive_samples)
            .ok_or_else(|| conflict("validation_pav_saved_group_counts"))?;
        previous_score = Some(oriented);
    }
    if (samples, positive) != (saved.eligible_samples, saved.positive_samples) {
        return Err(conflict("validation_pav_saved_group_counts").into());
    }
    verify_blocks(&saved, check)?;
    let group_root = hash_chain("groups", &saved.groups, rules.batch_size, check)?;
    let block_root = hash_chain("blocks", &saved.blocks, rules.batch_size, check)?;
    let root = content_hash(&(
        VERSION,
        policy.content_hash(),
        &rules.calibration_policy,
        direction,
        saved.status,
        saved.eligible_samples,
        saved.positive_samples,
        &saved.input_hash,
        group_root,
        block_root,
    ))?;
    if root != saved.content_hash {
        return Err(conflict("validation_pav_saved_root").into());
    }
    check()?;
    let result = ValidationPavFit {
        version: VERSION,
        calibration_policy: saved.calibration_policy,
        original_policy: policy.clone(),
        direction,
        status: saved.status,
        eligible_samples: saved.eligible_samples,
        positive_samples: saved.positive_samples,
        negative_samples: saved.negative_samples,
        input_hash: saved.input_hash,
        groups: saved.groups,
        blocks: saved.blocks,
        content_hash: saved.content_hash,
    };
    budget(
        rules.maximum_frozen_bytes,
        &[reserved, bytes, bytes, result.retained_bytes()],
    )?;
    check()?;
    Ok(result)
}

fn verify_blocks<E: From<DomainError>>(
    fit: &StoredFit,
    check: &dyn Fn() -> std::result::Result<(), E>,
) -> std::result::Result<(), E> {
    if fit.status != ValidationPavStatus::Fitted {
        if !fit.blocks.is_empty() {
            return Err(conflict("validation_pav_saved_unfitted_blocks").into());
        }
        return Ok(());
    }
    let mut next = 0;
    let mut previous: Option<&ValidationPavBlock> = None;
    for block in &fit.blocks {
        check()?;
        if block.first_group != next
            || block.through_group <= next
            || block.through_group > fit.groups.len()
            || block.samples == 0
            || block.samples > fit.eligible_samples
            || block.positive > block.samples
            || previous.is_some_and(|p| {
                p.positive as u128 * block.samples as u128
                    > block.positive as u128 * p.samples as u128
            })
        {
            return Err(conflict("validation_pav_saved_block").into());
        }
        let (mut samples, mut positive) = (0usize, 0usize);
        for (offset, group) in fit.groups[next..block.through_group].iter().enumerate() {
            check()?;
            samples += group.samples;
            positive += group.positive;
            // The original weighted isotonic block's cumulative graph lies strictly above
            // its chord at every internal boundary. Equality is a retained finest boundary,
            // so merging equal-ratio blocks is rejected without running PAV again.
            if next + offset + 1 < block.through_group
                && positive as u128 * block.samples as u128
                    <= block.positive as u128 * samples as u128
            {
                return Err(conflict("validation_pav_saved_block_prefix").into());
            }
        }
        if (samples, positive) != (block.samples, block.positive) {
            return Err(conflict("validation_pav_saved_block_counts").into());
        }
        next = block.through_group;
        previous = Some(block);
    }
    if next != fit.groups.len() {
        return Err(conflict("validation_pav_saved_incomplete_blocks").into());
    }
    Ok(())
}

/// Bind the preserved numeric result to the complete selected original observations. The
/// caller still establishes their Calibration/source membership. This only normalizes and
/// groups inputs; it neither pools blocks nor replaces any stored fitted value.
/// `reserved` excludes `fit`, which is counted here alongside the original input workspace.
pub fn verify_validation_pav_observations<E: From<DomainError>>(
    fit: &ValidationPavFit,
    policy: &ComparisonTriggerPolicy,
    rows: &[ValidationPavObservation<'_>],
    rules: &ValidationRules,
    reserved: usize,
    check: &dyn Fn() -> std::result::Result<(), E>,
) -> std::result::Result<(), E> {
    check()?;
    rules.validate()?;
    if fit.original_policy.content_hash() != policy.content_hash()
        || fit.calibration_policy != rules.calibration_policy
    {
        return Err(conflict("validation_pav_original_policy").into());
    }
    let held = budget(
        rules.maximum_frozen_bytes,
        &[reserved, fit.retained_bytes()],
    )?;
    let input = input::prepare_input(policy, rows, rules, held, check)?;
    if input.direction != fit.direction
        || input.positives != fit.positive_samples
        || rows.len() != fit.eligible_samples
        || input.input_hash != fit.input_hash
        || input.groups != fit.groups
    {
        return Err(conflict("validation_pav_original_observations").into());
    }
    check()?;
    Ok(())
}

#[cfg(test)]
#[path = "validation_pav_restoration_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "validation_pav_observation_tests.rs"]
mod observation_tests;
