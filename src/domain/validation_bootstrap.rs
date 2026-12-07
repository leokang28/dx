//! Deterministic complete-group draws; no independence or statistical release qualification.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    policy::content_hash,
    state_inputs::{conflict, encoded_size},
    validation_rules::ValidationRules,
};
use serde::Serialize;

const VERSION: &str = "combined_group_bootstrap_1024_v1";
const GROUPS_VERSION: &str = "validation-bootstrap-groups-v1";
const WORD_VERSION: &str = "validation-bootstrap-word-v1";
const SCRATCH: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ValidationBootstrapGroup {
    pub group_id: String,
    pub selected_rows: usize,
}

/// A canonical mathematical frame. Physical source authority belongs to its application adapter.
#[derive(Debug, Serialize)]
pub struct ValidationBootstrapGroups {
    version: &'static str,
    scope_hash: String,
    groups: Vec<ValidationBootstrapGroup>,
    selected_rows: usize,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    reference_visits: usize,
}
impl ValidationBootstrapGroups {
    pub fn groups(&self) -> &[ValidationBootstrapGroup] {
        &self.groups
    }
    pub fn selected_rows(&self) -> usize {
        self.selected_rows
    }
    pub fn scope_hash(&self) -> &str {
        &self.scope_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.reference_visits
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationBootstrapDrawStatus {
    Drawn,
    NoEligibleGroups,
}
#[derive(Debug, Serialize)]
pub struct ValidationBootstrapDraw {
    version: &'static str,
    groups_hash: String,
    seed: String,
    replicate: usize,
    replicate_id: String,
    status: ValidationBootstrapDrawStatus,
    /// Complete canonical frame order, including zero weights. Both paired sides use this vector.
    weights: Vec<u32>,
    weighted_rows: u64,
    random_words: usize,
    charged_visits: usize,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    cumulative_visits: usize,
}
impl ValidationBootstrapDraw {
    pub fn groups_hash(&self) -> &str {
        &self.groups_hash
    }
    pub fn replicate(&self) -> usize {
        self.replicate
    }
    pub fn replicate_id(&self) -> &str {
        &self.replicate_id
    }
    pub fn status(&self) -> ValidationBootstrapDrawStatus {
        self.status
    }
    pub fn weights(&self) -> &[u32] {
        &self.weights
    }
    pub fn weighted_rows(&self) -> u64 {
        self.weighted_rows
    }
    pub fn random_words(&self) -> usize {
        self.random_words
    }
    pub fn charged_visits(&self) -> usize {
        self.charged_visits
    }
    pub fn cumulative_visits(&self) -> usize {
        self.cumulative_visits
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
}
fn capacity(field: &str) -> DomainError {
    DomainError::new(
        "capacity_exceeded",
        field,
        "complete group resampling exceeds the registered budget",
    )
}
fn bytes(parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, p| {
        n.checked_add(*p)
            .filter(|n| *n <= ValidationRules::baseline().maximum_frozen_bytes)
            .ok_or_else(|| capacity("validation_bootstrap_bytes"))
    })
}
struct Visits<'a, E> {
    used: usize,
    check: &'a (dyn Fn() -> std::result::Result<(), E> + Sync),
}
impl<E: From<DomainError>> Visits<'_, E> {
    fn tick(&mut self) -> std::result::Result<(), E> {
        (self.check)()?;
        self.used = self
            .used
            .checked_add(1)
            .filter(|n| *n <= ValidationRules::baseline().maximum_visits)
            .ok_or_else(|| capacity("validation_bootstrap_visits"))?;
        Ok(())
    }
}

pub fn prepare_bootstrap_groups<E: From<DomainError>>(
    scope_hash: &str,
    groups: &[ValidationBootstrapGroup],
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationBootstrapGroups, E> {
    check()?;
    let rules = ValidationRules::baseline();
    if !digest(scope_hash) {
        return Err(conflict("validation_bootstrap_scope").into());
    }
    if groups.len() > rules.maximum_total_samples || previous_visits > rules.maximum_visits {
        return Err(capacity("validation_bootstrap_groups").into());
    }
    let mut visits = Visits {
        used: previous_visits,
        check,
    };
    let mut selected_rows = 0usize;
    for group in groups {
        visits.tick()?;
        if !digest(&group.group_id) || group.selected_rows == 0 {
            return Err(conflict("validation_bootstrap_group").into());
        }
        selected_rows = selected_rows
            .checked_add(group.selected_rows)
            .filter(|n| *n <= rules.maximum_total_samples)
            .ok_or_else(|| capacity("validation_bootstrap_samples"))?;
    }
    let n = groups.len();
    let work = bytes(&[
        encoded_size(&groups, rules.maximum_frozen_bytes)?,
        n.checked_mul(128)
            .ok_or_else(|| capacity("validation_bootstrap_bytes"))?,
        SCRATCH,
    ])?;
    bytes(&[reserved, work, work, work])?;
    let mut ordered = groups.to_vec();
    check()?;
    ordered.sort_by(|a, b| a.group_id.cmp(&b.group_id));
    for adjacent in ordered.windows(2) {
        visits.tick()?;
        if adjacent[0].group_id == adjacent[1].group_id {
            return Err(conflict("validation_bootstrap_duplicate_group").into());
        }
    }
    let mut result = ValidationBootstrapGroups {
        version: GROUPS_VERSION,
        scope_hash: scope_hash.into(),
        groups: ordered,
        selected_rows,
        content_hash: String::new(),
        retained: 0,
        reference_visits: 0,
    };
    visits.tick()?;
    result.content_hash = content_hash(&(GROUPS_VERSION, &result))?;
    result.retained = bytes(&[
        encoded_size(&result, rules.maximum_frozen_bytes)?,
        n * 128,
        SCRATCH,
    ])?;
    result.reference_visits = visits.used;
    check()?;
    Ok(result)
}

/// Reject the incomplete final residue block in the full 2^64 domain; no floating conversion.
fn uniform_index(word: u64, groups: usize) -> Option<usize> {
    if groups == 0 {
        return None;
    }
    let modulus = groups as u128;
    let domain = 1u128 << 64;
    let limit = domain - domain % modulus;
    (u128::from(word) < limit).then_some((u128::from(word) % modulus) as usize)
}
fn random_word(replicate: &str, draw: usize, attempt: usize) -> Result<u64> {
    let hash = content_hash(&(WORD_VERSION, replicate, draw, attempt))?;
    u64::from_str_radix(&hash[..16], 16).map_err(|_| conflict("validation_bootstrap_random_word"))
}

pub fn draw_bootstrap_replicate<E: From<DomainError>>(
    groups: &ValidationBootstrapGroups,
    seed: u64,
    replicate: usize,
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationBootstrapDraw, E> {
    draw_using(
        groups,
        seed,
        replicate,
        previous_visits,
        reserved,
        check,
        &mut |id, draw, attempt| random_word(id, draw, attempt).map_err(E::from),
    )
}
fn draw_using<E: From<DomainError>>(
    groups: &ValidationBootstrapGroups,
    seed: u64,
    replicate: usize,
    previous_visits: usize,
    reserved: usize,
    check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
    word: &mut impl FnMut(&str, usize, usize) -> std::result::Result<u64, E>,
) -> std::result::Result<ValidationBootstrapDraw, E> {
    check()?;
    let rules = ValidationRules::baseline();
    if replicate >= rules.bootstrap_replicates || previous_visits < groups.reference_visits {
        return Err(conflict("validation_bootstrap_replicate").into());
    }
    if previous_visits > rules.maximum_visits {
        return Err(capacity("validation_bootstrap_visits").into());
    }
    let n = groups.groups.len();
    let work = bytes(&[
        n.checked_mul(32)
            .ok_or_else(|| capacity("validation_bootstrap_bytes"))?,
        SCRATCH,
    ])?;
    bytes(&[reserved, groups.retained, work, work, work])?;
    let mut visits = Visits {
        used: previous_visits,
        check,
    };
    let seed = format!("{seed:016x}");
    let replicate_id = content_hash(&(
        VERSION,
        &seed,
        &groups.scope_hash,
        &groups.content_hash,
        replicate,
    ))?;
    let mut weights = vec![0u32; n];
    let mut random_words = 0usize;
    for draw in 0..n {
        let mut attempt = 0usize;
        loop {
            visits.tick()?;
            random_words += 1;
            let value = word(&replicate_id, draw, attempt)?;
            if let Some(index) = uniform_index(value, n) {
                weights[index] = weights[index]
                    .checked_add(1)
                    .ok_or_else(|| capacity("validation_bootstrap_weights"))?;
                break;
            }
            attempt = attempt
                .checked_add(1)
                .ok_or_else(|| capacity("validation_bootstrap_attempts"))?;
        }
    }
    let mut drawn = 0usize;
    let mut weighted_rows = 0u64;
    for (group, &weight) in groups.groups.iter().zip(&weights) {
        visits.tick()?;
        drawn = drawn
            .checked_add(weight as usize)
            .ok_or_else(|| capacity("validation_bootstrap_weights"))?;
        weighted_rows = weighted_rows
            .checked_add(
                (group.selected_rows as u64)
                    .checked_mul(u64::from(weight))
                    .ok_or_else(|| capacity("validation_bootstrap_weighted_rows"))?,
            )
            .ok_or_else(|| capacity("validation_bootstrap_weighted_rows"))?;
    }
    if drawn != n {
        return Err(conflict("validation_bootstrap_draw_count").into());
    }
    visits.tick()?;
    let mut result = ValidationBootstrapDraw {
        version: VERSION,
        groups_hash: groups.content_hash.clone(),
        seed,
        replicate,
        replicate_id,
        status: if n == 0 {
            ValidationBootstrapDrawStatus::NoEligibleGroups
        } else {
            ValidationBootstrapDrawStatus::Drawn
        },
        weights,
        weighted_rows,
        random_words,
        charged_visits: visits.used - previous_visits,
        content_hash: String::new(),
        retained: 0,
        cumulative_visits: visits.used,
    };
    result.content_hash = content_hash(&(VERSION, &result))?;
    result.retained = bytes(&[
        encoded_size(&result, rules.maximum_frozen_bytes)?,
        n * 4,
        SCRATCH,
    ])?;
    check()?;
    Ok(result)
}

#[cfg(test)]
#[path = "validation_bootstrap_tests.rs"]
mod tests;
