//! Tune-only selection of immutable training candidates. No fitting or I/O.
use super::{
    comparison_cohorts::{ComparisonCohortInput, select_comparison_sample},
    comparison_features::{ComparisonSourceReference, feature_conflict},
    comparison_linear::{
        ComparisonCandidateFit, ComparisonCandidateFitStatus, ComparisonCandidateScoreStatus,
        ComparisonLinearCandidates,
    },
    comparison_scaling::ComparisonScaleStatus,
    comparison_statistics::{
        ComparisonStatistics, ComparisonStatisticsBatch, ComparisonStatisticsContext,
        ComparisonStatisticsInput, ComparisonStatisticsInputProgress, response,
    },
    error::{DomainError, Result},
    policy::content_hash,
    research_partitions::ResearchStage,
    state_inputs::{bounded_encoding, encoded_size},
    state_numeric::{difference, divide, number, product, store, sum},
};
use rust_decimal::Decimal;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

pub const COMPARISON_TUNING_VERSION: &str = "m4-baseline-tune-selection-v1";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonTuningExclusion {
    NoFittedCandidate,
    NoTuningData,
    InsufficientSamples,
    InsufficientGroups,
    NoScoredCandidate,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonTuningStatus {
    Selected,
    NotSelected,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComparisonTuningLossStatus {
    Scored,
    NoTuningData,
    TrainingUnavailable,
    FitNumericalFailure,
    NumericalFailure,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonTuningFailure {
    pub ordinal: usize,
    pub sample_id: String,
    pub error: DomainError,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonTuningLoss {
    pub penalty: String,
    pub status: ComparisonTuningLossStatus,
    pub scored_samples: usize,
    pub failed_samples: usize,
    pub sum_squared_error: Option<String>,
    /// Q12 presentation only. Ranking compares exact totals at the same denominator.
    pub mean_squared_error: Option<String>,
    pub fit_error: Option<DomainError>,
    pub first_failure: Option<ComparisonTuningFailure>,
    pub summary_error: Option<DomainError>,
}

/// Immutable complete evidence; a serialized object alone cannot select a model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ComparisonTuningSelection {
    version: String,
    model_hash: String,
    statistics_hash: String,
    registered_samples: usize,
    eligible_samples: usize,
    used_samples: usize,
    combined_groups: usize,
    losses: Vec<ComparisonTuningLoss>,
    status: ComparisonTuningStatus,
    exclusions: Vec<ComparisonTuningExclusion>,
    selected_penalty: Option<String>,
    decision_hash: String,
    content_hash: String,
}
impl ComparisonTuningSelection {
    pub fn status(&self) -> ComparisonTuningStatus {
        self.status
    }
    pub fn exclusions(&self) -> &[ComparisonTuningExclusion] {
        &self.exclusions
    }
    pub fn losses(&self) -> &[ComparisonTuningLoss] {
        &self.losses
    }
    pub fn selected_penalty(&self) -> Option<&str> {
        self.selected_penalty.as_deref()
    }
    pub fn registered_samples(&self) -> usize {
        self.registered_samples
    }
    pub fn eligible_samples(&self) -> usize {
        self.eligible_samples
    }
    pub fn used_samples(&self) -> usize {
        self.used_samples
    }
    pub fn combined_groups(&self) -> usize {
        self.combined_groups
    }
    pub fn decision_hash(&self) -> &str {
        &self.decision_hash
    }
    pub fn content_hash(&self) -> &str {
        &self.content_hash
    }
    pub fn selected_candidate<'a>(
        &self,
        model: &'a ComparisonLinearCandidates,
    ) -> Result<Option<&'a ComparisonCandidateFit>> {
        if self.model_hash != model.content_hash() {
            return Err(conflict());
        }
        self.selected_penalty
            .as_ref()
            .map(|p| {
                model
                    .candidates()
                    .iter()
                    .find(|c| c.penalty == *p && c.status == ComparisonCandidateFitStatus::Fitted)
                    .ok_or_else(conflict)
            })
            .transpose()
    }
}

fn conflict() -> DomainError {
    feature_conflict("comparison_tuning_context")
}
fn numeric<T>(result: Result<T>) -> Result<T> {
    result.map_err(|e| {
        DomainError::new(
            "numerical_failure",
            "comparison_tuning_arithmetic",
            &e.reason,
        )
    })
}
fn squared_error(score: &str, y: Decimal) -> Result<Decimal> {
    let e = numeric(difference(number(score)?, y))?;
    number(&store(numeric(product(e, e))?))
}

#[derive(Clone)]
struct LossAccumulator {
    scored: usize,
    failed: usize,
    sum: Decimal,
    first_failure: Option<ComparisonTuningFailure>,
}

fn retained_state(
    metadata: &impl Serialize,
    losses: &[LossAccumulator],
    maximum: usize,
) -> Result<usize> {
    let mut bytes = encoded_size(metadata, maximum)?;
    for loss in losses {
        let encoded = encoded_size(
            &(
                loss.scored,
                loss.failed,
                loss.sum.to_string(),
                &loss.first_failure,
            ),
            maximum,
        )?;
        bytes = bytes
            .checked_add(encoded + 16)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| {
                DomainError::new(
                    "capacity_exceeded",
                    "comparison_tuning_workspace",
                    "retained tuning state exceeds shared allowance",
                )
            })?;
    }
    Ok(bytes)
}
impl LossAccumulator {
    fn observe(&mut self, loss: Result<Decimal>, ordinal: usize, id: &str) -> Result<()> {
        let error = match loss {
            Ok(value) => {
                self.scored += 1;
                if self.first_failure.is_none() {
                    match numeric(sum([self.sum, value])) {
                        Ok(total) => {
                            self.sum = total;
                            None
                        }
                        Err(e) => Some(e),
                    }
                } else {
                    None
                }
            }
            Err(e) if e.code == "numerical_failure" => {
                self.failed += 1;
                Some(e)
            }
            Err(e) => return Err(e),
        };
        if self.first_failure.is_none() {
            self.first_failure = error.map(|error| ComparisonTuningFailure {
                ordinal,
                sample_id: id.into(),
                error,
            });
        }
        Ok(())
    }
}

fn observe_rows(
    model: &ComparisonLinearCandidates,
    context: ComparisonStatisticsContext<'_>,
    rows: &[ComparisonStatisticsInput<'_>],
    sources: &BTreeMap<String, ComparisonSourceReference>,
    losses: &mut [LossAccumulator],
) -> Result<(usize, usize, BTreeSet<String>)> {
    let mut groups = BTreeSet::new();
    let (mut eligible, mut used) = (0, 0);
    for input in rows {
        let row = &input.sample.row;
        if row.isolation.stage != Some(ResearchStage::Tune) {
            continue;
        }
        let copy = || ComparisonCohortInput {
            context: row.context,
            cells: row.cells,
            isolation: row.isolation,
            label: row.label,
        };
        let cohort = select_comparison_sample(
            context.schema,
            context.scaler.track(),
            copy(),
            sources,
            context.rules,
        )?;
        if !cohort.models[&context.scaler.baseline()].label_use_eligible {
            continue;
        }
        eligible += 1;
        if context.scaler.status() != ComparisonScaleStatus::Ready {
            continue;
        }
        used += 1;
        groups.insert(input.dependency.combined_group_id.clone());
        let (y, _) = response(
            row.label
                .and_then(|l| l.value.as_ref())
                .ok_or_else(conflict)?,
            context.target,
        )?;
        let prediction = model.predict(context.schema, copy(), sources, context.rules)?;
        for (score, loss) in prediction.scores.iter().zip(losses.iter_mut()) {
            let value = match score.status {
                ComparisonCandidateScoreStatus::Available => {
                    squared_error(score.value.as_deref().ok_or_else(conflict)?, y)
                }
                ComparisonCandidateScoreStatus::NumericalFailure => {
                    Err(score.error.clone().ok_or_else(conflict)?)
                }
                ComparisonCandidateScoreStatus::TrainingUnavailable
                | ComparisonCandidateScoreStatus::FitNumericalFailure => continue,
                ComparisonCandidateScoreStatus::InputExcluded => return Err(conflict()),
            };
            loss.observe(value, input.sample.ordinal, &prediction.sample_id)?;
        }
    }
    Ok((eligible, used, groups))
}

pub struct ComparisonTuningBuilder<'a> {
    model: &'a ComparisonLinearCandidates,
    context: ComparisonStatisticsContext<'a>,
    statistics: &'a ComparisonStatistics,
    next_batch: usize,
    eligible: usize,
    used: usize,
    groups: BTreeSet<String>,
    losses: Vec<LossAccumulator>,
}
impl<'a> ComparisonTuningBuilder<'a> {
    pub fn new(
        model: &'a ComparisonLinearCandidates,
        context: ComparisonStatisticsContext<'a>,
        statistics: &'a ComparisonStatistics,
    ) -> Result<Self> {
        model.validate_statistics(context, statistics)?;
        Ok(Self {
            model,
            context,
            statistics,
            next_batch: 0,
            eligible: 0,
            used: 0,
            groups: BTreeSet::new(),
            losses: vec![
                LossAccumulator {
                    scored: 0,
                    failed: 0,
                    sum: Decimal::ZERO,
                    first_failure: None,
                };
                model.candidates().len()
            ],
        })
    }

    /// Owned state only; callers also account for the model, statistics and input page.
    pub fn retained_bytes(&self, maximum: usize) -> Result<usize> {
        retained_state(
            &(self.next_batch, self.eligible, self.used, &self.groups),
            &self.losses,
            maximum,
        )
    }

    /// Dropping an unfinished batch leaves this builder's committed prefix intact.
    pub fn begin_batch<'b>(
        &'b mut self,
        batch: &'b ComparisonStatisticsBatch,
    ) -> Result<ComparisonTuningBatch<'b, 'a>> {
        let input = ComparisonStatisticsInputProgress::new(
            self.statistics,
            self.context,
            self.next_batch,
            batch,
        )?;
        let losses = self.losses.clone();
        Ok(ComparisonTuningBatch {
            owner: self,
            batch,
            input,
            eligible: 0,
            used: 0,
            groups: BTreeSet::new(),
            losses,
        })
    }

    /// Original fixed batches, including excluded and future rows, are required in order.
    /// A rejected batch never changes the accepted prefix.
    pub fn accept(
        &mut self,
        batch: &ComparisonStatisticsBatch,
        rows: &[ComparisonStatisticsInput<'_>],
        sources: &BTreeMap<String, ComparisonSourceReference>,
    ) -> Result<()> {
        self.statistics
            .validate_batch_input(self.context, self.next_batch, batch, rows)?;
        let mut losses = self.losses.clone();
        let (eligible, used, groups) =
            observe_rows(self.model, self.context, rows, sources, &mut losses)?;
        if eligible != batch.tuning().eligible_samples
            || used != batch.tuning().sample_count
            || groups != batch.tuning().combined_groups
        {
            return Err(conflict());
        }
        self.eligible += eligible;
        self.used += used;
        self.groups.extend(groups);
        self.losses = losses;
        self.next_batch += 1;
        Ok(())
    }

    pub fn finish(self) -> Result<ComparisonTuningSelection> {
        if self.next_batch != self.statistics.batch_hashes().len()
            || self.eligible != self.statistics.tuning().eligible_samples
            || self.used != self.statistics.tuning().sample_count
            || self.groups != self.statistics.tuning().combined_groups
        {
            return Err(conflict());
        }
        let mut losses = vec![];
        for (candidate, acc) in self.model.candidates().iter().zip(&self.losses) {
            let mut status = match candidate.status {
                ComparisonCandidateFitStatus::TrainingUnavailable => {
                    ComparisonTuningLossStatus::TrainingUnavailable
                }
                ComparisonCandidateFitStatus::NumericalFailure => {
                    ComparisonTuningLossStatus::FitNumericalFailure
                }
                ComparisonCandidateFitStatus::Fitted => {
                    if acc.scored + acc.failed != self.used {
                        return Err(conflict());
                    }
                    if acc.first_failure.is_some() {
                        ComparisonTuningLossStatus::NumericalFailure
                    } else if self.used == 0 {
                        ComparisonTuningLossStatus::NoTuningData
                    } else {
                        ComparisonTuningLossStatus::Scored
                    }
                }
            };
            let mut summary_error = None;
            let (total, mean) = if status == ComparisonTuningLossStatus::Scored {
                let mean = match numeric(divide(acc.sum, Decimal::from(self.used))) {
                    Ok(value) => Some(store(value)),
                    Err(e) => {
                        status = ComparisonTuningLossStatus::NumericalFailure;
                        summary_error = Some(e);
                        None
                    }
                };
                (Some(acc.sum.normalize().to_string()), mean)
            } else {
                (None, None)
            };
            losses.push(ComparisonTuningLoss {
                penalty: candidate.penalty.clone(),
                status,
                scored_samples: acc.scored,
                failed_samples: acc.failed,
                sum_squared_error: total,
                mean_squared_error: mean,
                fit_error: candidate.error.clone(),
                first_failure: acc.first_failure.clone(),
                summary_error,
            });
        }
        let mut exclusions = vec![];
        use ComparisonTuningExclusion::*;
        if !self
            .model
            .candidates()
            .iter()
            .any(|c| c.status == ComparisonCandidateFitStatus::Fitted)
        {
            exclusions.push(NoFittedCandidate);
        }
        if self.used == 0 {
            exclusions.push(NoTuningData);
        }
        if self.used < self.context.rules.minimum_tuning_samples {
            exclusions.push(InsufficientSamples);
        }
        if self.groups.len() < self.context.rules.minimum_tuning_groups {
            exclusions.push(InsufficientGroups);
        }
        let mut best: Option<(Decimal, Decimal, String)> = None;
        for loss in &losses {
            if loss.status == ComparisonTuningLossStatus::Scored {
                let total = loss.sum_squared_error.as_deref().ok_or_else(conflict)?;
                let total = number(total)?;
                let penalty = number(&loss.penalty)?;
                if best
                    .as_ref()
                    .is_none_or(|(b, p, _)| total < *b || total == *b && penalty > *p)
                {
                    best = Some((total, penalty, loss.penalty.clone()));
                }
            }
        }
        if best.is_none() {
            exclusions.push(NoScoredCandidate);
        }
        let selected_penalty = if exclusions.is_empty() {
            best.map(|(_, _, p)| p)
        } else {
            None
        };
        let status = if selected_penalty.is_some() {
            ComparisonTuningStatus::Selected
        } else {
            ComparisonTuningStatus::NotSelected
        };
        let decision_hash = content_hash(&(
            COMPARISON_TUNING_VERSION,
            self.model.parameter_hash(),
            self.eligible,
            self.used,
            self.groups.len(),
            &losses,
            status,
            &exclusions,
            &selected_penalty,
        ))?;
        let mut result = ComparisonTuningSelection {
            version: COMPARISON_TUNING_VERSION.into(),
            model_hash: self.model.content_hash().into(),
            statistics_hash: self.statistics.content_hash().into(),
            registered_samples: self.statistics.registered_samples(),
            eligible_samples: self.eligible,
            used_samples: self.used,
            combined_groups: self.groups.len(),
            losses,
            status,
            exclusions,
            selected_penalty,
            decision_hash,
            content_hash: String::new(),
        };
        result.content_hash = content_hash(&(COMPARISON_TUNING_VERSION, &result))?;
        bounded_encoding(&result, self.context.rules.maximum_sample_bytes)?;
        Ok(result)
    }
}

/// One original fixed batch, holding metadata and loss accumulators, never input rows.
/// No selection can be observed until every original batch has been accepted.
/// ```compile_fail
/// fn premature<'a>(
///     mut builder: dx::domain::comparison_tuning::ComparisonTuningBuilder<'a>,
///     batch: &dx::domain::comparison_statistics::ComparisonStatisticsBatch,
/// ) {
///     let pending = builder.begin_batch(batch).unwrap();
///     let _ = builder.finish();
///     pending.finish().unwrap();
/// }
/// ```
pub struct ComparisonTuningBatch<'builder, 'context> {
    owner: &'builder mut ComparisonTuningBuilder<'context>,
    batch: &'builder ComparisonStatisticsBatch,
    input: ComparisonStatisticsInputProgress<'context>,
    eligible: usize,
    used: usize,
    groups: BTreeSet<String>,
    losses: Vec<LossAccumulator>,
}
impl ComparisonTuningBatch<'_, '_> {
    /// Each page is atomic; invalid rows/sources cannot alter this temporary prefix.
    pub fn accept(
        &mut self,
        rows: &[ComparisonStatisticsInput<'_>],
        sources: &BTreeMap<String, ComparisonSourceReference>,
    ) -> Result<()> {
        let input = self.input.extend(self.batch, rows)?;
        let mut losses = self.losses.clone();
        let (eligible, used, groups) = observe_rows(
            self.owner.model,
            self.owner.context,
            rows,
            sources,
            &mut losses,
        )?;
        self.input = input;
        self.eligible += eligible;
        self.used += used;
        self.groups.extend(groups);
        self.losses = losses;
        Ok(())
    }
    /// Owned temporary state; the parent builder and original batch remain live.
    pub fn retained_bytes(&self, maximum: usize) -> Result<usize> {
        let input = self.input.retained_bytes(maximum)?;
        let state = retained_state(
            &(self.eligible, self.used, &self.groups),
            &self.losses,
            maximum,
        )?;
        input
            .checked_add(state)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| {
                DomainError::new(
                    "capacity_exceeded",
                    "comparison_tuning_workspace",
                    "retained tuning state exceeds shared allowance",
                )
            })
    }
    pub fn finish(self) -> Result<()> {
        self.input.finish(self.batch)?;
        if self.eligible != self.batch.tuning().eligible_samples
            || self.used != self.batch.tuning().sample_count
            || self.groups != self.batch.tuning().combined_groups
        {
            return Err(conflict());
        }
        self.owner.eligible += self.eligible;
        self.owner.used += self.used;
        self.owner.groups.extend(self.groups);
        self.owner.losses = self.losses;
        self.owner.next_batch += 1;
        Ok(())
    }
}

#[cfg(test)]
#[path = "comparison_tuning_tests.rs"]
pub(crate) mod tests;
