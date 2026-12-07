//! Exact compact interval observations captured while the original typed batch is still alive.
use super::*;
use crate::domain::{
    validation_resampling_batch::ValidationResamplingStatistic,
    validation_resampling_packet::ValidationResamplingCoordinate,
};

const EVIDENCE_VERSION: &str = "m4-validation-interval-batch-evidence-v1";
const PROJECTION_SCRATCH: usize = 64 * 1024;

#[derive(Debug, Serialize)]
struct SelectionEvidence {
    selection: ValidationIntervalSelection,
    observations: Vec<ValidationIntervalObservation>,
}

/// A projection of an actual original batch, not a proof of database/source publication.
/// It retains every replicate and original entry identity, including undefined/failed values.
/// ```compile_fail
/// let _: dx::domain::validation_interval::ValidationIntervalBatchEvidence = serde_json::from_str("{}").unwrap();
/// ```
/// ```compile_fail
/// fn replace(e: &mut dx::domain::validation_interval::ValidationIntervalBatchEvidence) {
///     e.coordinate().seed = "0000000000000000".into();
/// }
/// ```
#[derive(Debug, Serialize)]
pub struct ValidationIntervalBatchEvidence {
    version: &'static str,
    coordinate: ValidationResamplingCoordinate,
    original_hash: String,
    first_replicate: usize,
    next_replicate: usize,
    selections: Vec<SelectionEvidence>,
    content_hash: String,
    #[serde(skip)]
    retained: usize,
    #[serde(skip)]
    visits: usize,
}
impl ValidationIntervalBatchEvidence {
    pub fn coordinate(&self) -> &ValidationResamplingCoordinate {
        &self.coordinate
    }
    pub fn original_hash(&self) -> &str {
        &self.original_hash
    }
    pub fn first_replicate(&self) -> usize {
        self.first_replicate
    }
    pub fn next_replicate(&self) -> usize {
        self.next_replicate
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn retained_bytes(&self) -> usize {
        self.retained
    }
    pub fn reference_visits(&self) -> usize {
        self.visits
    }
    pub fn observations(
        &self,
        selection: ValidationIntervalSelection,
    ) -> Option<&[ValidationIntervalObservation]> {
        self.selections
            .iter()
            .find(|s| s.selection == selection)
            .map(|s| s.observations.as_slice())
    }
    /// Crate-private: only a complete mathematical batch can grant this runtime evidence.
    pub(crate) fn capture<E: From<DomainError>>(
        batch: &ValidationResamplingBatch,
        coordinate: &ValidationResamplingCoordinate,
        previous_visits: usize,
        reserved: usize,
        check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
    ) -> std::result::Result<Self, E> {
        check()?;
        visit_prefix(previous_visits, batch.reference_visits())?;
        let rules = ValidationRules::baseline();
        if !batch.context_matches(
            &coordinate.groups_hash,
            &coordinate.input_hash,
            coordinate.kind,
            &coordinate.seed,
        ) || coordinate.scope_hash != batch.scope_hash()
            || coordinate.batch_index != batch.batch_index()
            || batch.entries().len() != rules.bootstrap_batch_size
            || batch.first_replicate() != batch.batch_index() * rules.bootstrap_batch_size
            || batch.next_replicate() != batch.first_replicate() + rules.bootstrap_batch_size
            || batch.next_replicate() > rules.bootstrap_replicates
        {
            return Err(conflict("validation_interval_evidence_batch").into());
        }
        use ValidationIntervalSelection as S;
        let selections = match batch.entries()[0].statistic() {
            ValidationResamplingStatistic::Additive(v) => {
                if v.baseline.is_some() != v.paired_improvement.is_some() {
                    return Err(conflict("validation_interval_evidence_pair").into());
                }
                if v.baseline.is_some() {
                    vec![S::CandidateMean, S::BaselineMean, S::PairedImprovement]
                } else {
                    vec![S::CandidateMean]
                }
            }
            ValidationResamplingStatistic::Ranking(_) => vec![S::AveragePrecision],
            ValidationResamplingStatistic::Reliability(_) => vec![S::ExpectedCalibrationError],
        };
        let native = selections.len()
            * rules.bootstrap_batch_size
            * (std::mem::size_of::<ValidationIntervalObservation>() + 128)
            + std::mem::size_of::<Self>()
            + 2048;
        let held = bytes(&[reserved, batch.retained_bytes(), native, PROJECTION_SCRATCH])?;
        let mut visits = previous_visits;
        let mut values = Vec::with_capacity(selections.len());
        for selection in selections {
            let mut observations = Vec::with_capacity(rules.bootstrap_batch_size);
            for (offset, entry) in batch.entries().iter().enumerate() {
                tick(&mut visits, check)?;
                if entry.replicate() != batch.first_replicate() + offset {
                    return Err(conflict("validation_interval_evidence_replicate").into());
                }
                // Same exact numerical/status projection as direct accept_batch; no JSON parsing.
                let projection = value::project(entry.statistic(), selection)?;
                observations.push(ValidationIntervalObservation {
                    replicate: entry.replicate(),
                    status: projection.status,
                    value: projection.value,
                    entry_hash: entry.content_hash().into(),
                });
            }
            values.push(SelectionEvidence {
                selection,
                observations,
            });
        }
        let mut out = Self {
            version: EVIDENCE_VERSION,
            coordinate: coordinate.clone(),
            original_hash: batch.content_hash().into(),
            first_replicate: batch.first_replicate(),
            next_replicate: batch.next_replicate(),
            selections: values,
            content_hash: String::new(),
            retained: 0,
            visits: 0,
        };
        let n = encoded_size(&out, rules.maximum_frozen_bytes)?;
        bytes(&[held, n, n, n])?;
        tick(&mut visits, check)?;
        out.content_hash = content_hash(&(EVIDENCE_VERSION, &out))?;
        out.retained = bytes(&[native, encoded_size(&out, rules.maximum_frozen_bytes)?])?;
        bytes(&[
            reserved,
            batch.retained_bytes(),
            out.retained,
            PROJECTION_SCRATCH,
        ])?;
        out.visits = visits;
        check()?;
        Ok(out)
    }
}

impl ValidationIntervalAccumulator {
    /// `reserved` includes other live objects, including the rest of the packet owning `evidence`.
    /// This preserves the direct path's original batch prefix and does not deserialize authority.
    pub fn accept_projected_batch<E: From<DomainError>>(
        &mut self,
        evidence: &ValidationIntervalBatchEvidence,
        previous_visits: usize,
        reserved: usize,
        check: &(dyn Fn() -> std::result::Result<(), E> + Sync),
    ) -> std::result::Result<(), E> {
        check()?;
        visit_prefix(
            previous_visits,
            self.reference_visits.max(evidence.reference_visits()),
        )?;
        let rules = ValidationRules::baseline();
        let coordinate = evidence.coordinate();
        let observations = evidence
            .observations(self.selection)
            .ok_or_else(|| conflict("validation_interval_evidence_selection"))?;
        if coordinate.scope_hash != self.scope_hash
            || coordinate.groups_hash != self.groups_hash
            || coordinate.input_hash != self.input_hash
            || coordinate.kind != self.kind
            || coordinate.seed != self.seed
            || coordinate.batch_index != self.batch_hashes.len()
            || evidence.first_replicate() != self.observations.len()
            || observations.len() != rules.bootstrap_batch_size
            || evidence.next_replicate() != self.observations.len() + rules.bootstrap_batch_size
            || evidence.next_replicate() > rules.bootstrap_replicates
        {
            return Err(conflict("validation_interval_evidence_prefix").into());
        }
        bytes(&[
            reserved,
            self.retained,
            evidence.retained_bytes(),
            PROJECTION_SCRATCH,
        ])?;
        let mut visits = previous_visits;
        let mut counts = self.counts.clone();
        let mut staged = Vec::with_capacity(rules.bootstrap_batch_size);
        for (offset, observation) in observations.iter().enumerate() {
            tick(&mut visits, check)?;
            if observation.replicate != self.observations.len() + offset {
                return Err(conflict("validation_interval_evidence_replicate").into());
            }
            counts.observe(observation.status);
            staged.push(observation.clone());
        }
        if counts.total() != evidence.next_replicate() {
            return Err(conflict("validation_interval_denominator").into());
        }
        let prefix = content_hash(&(
            VERSION,
            &self.prefix_hash,
            evidence.original_hash(),
            &staged,
        ))?;
        tick(&mut visits, check)?;
        self.observations.extend(staged);
        self.batch_hashes.push(evidence.original_hash().into());
        self.counts = counts;
        self.prefix_hash = prefix;
        self.reference_visits = visits;
        Ok(())
    }
}
