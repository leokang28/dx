//! Complete rolling observation arithmetic. Actual source authority belongs to the application.
use super::{
    episode_contract::digest,
    error::{DomainError, Result},
    research_lineage::capacity,
    research_partitions::ResearchStage,
    research_request::ResearchPartitions,
    state_inputs::{conflict, encoded_size},
    time::validate_timestamp,
    validation_dependency_projection::ValidationDependencyObservation,
    validation_dependency_scopes::ValidationDependencyRowReference as Row,
    validation_rules::ValidationRules,
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;
use std::collections::BTreeMap;

pub(crate) struct RollingSource<'a> {
    pub fold: usize,
    pub main: bool,
    pub partitions: &'a ResearchPartitions,
    pub rows: &'a [ValidationDependencyObservation],
}

/// A borrowed-source projection for the pure rule, not a physical label or a training permission.
pub(crate) struct RollingClock {
    pub read_as_of: DateTime<Utc>,
    pub version_visible: Option<DateTime<Utc>>,
    pub knowledge_floor: Option<DateTime<Utc>>,
    pub label_end: Option<DateTime<Utc>>,
    pub evidence_available: Option<DateTime<Utc>>,
    pub outcome_available: Option<DateTime<Utc>>,
    pub value_known: bool,
    pub observed: bool,
    pub temporal_eligible: bool,
    pub research_eligible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationRollingFitReason {
    MissingLabel,
    UnknownValue,
    NotObserved,
    MissingSelectedVersion,
    VersionNotVisible,
    CorrectionNotKnown,
    UnknownLabelEnd,
    LabelNotEnded,
    UnknownEvidenceAvailability,
    EvidenceNotAvailable,
    UnknownOutcomeAvailability,
    OutcomeNotAvailable,
    OriginalLabelNotTemporal,
    OriginalIntervalNotTemporal,
    OriginalIsolationExcluded,
    OriginalDependencyExcluded,
    FinalHoldoutObservation,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationRollingFitAudit {
    pub row: Row,
    pub stage: ResearchStage,
    /// Full earlier physical Test count, including unknown, excluded and sensitivity rows.
    pub earlier_test_rows: usize,
    pub earlier_main_test_rows: usize,
    /// Actual source positions in the group's Test inventory; never new logical threshold sources.
    pub earlier_test_source_mask: u16,
    pub label_known: bool,
    pub original_research_eligible: bool,
    /// Only time, original isolation/dependency and final holdout constraints, not model availability.
    pub time_and_isolation_eligible: bool,
    pub final_holdout_overlap: bool,
    pub reasons: Vec<ValidationRollingFitReason>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationRollingTestMembership {
    pub source_index: usize,
    pub physical_rows: usize,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationRollingObservationAudit {
    pub session_date: NaiveDate,
    pub observation_id: String,
    /// Every physical input once. Fit-to-Test relationships use the group, not a Cartesian product.
    pub members: Vec<Row>,
    pub test_sources: Vec<ValidationRollingTestMembership>,
    pub final_test_rows: usize,
    pub fitting: Vec<ValidationRollingFitAudit>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ValidationRollingSourceCounts {
    pub registered_rows: usize,
    pub fitting_rows: usize,
    pub reused_train_rows: usize,
    pub eligible_reused_train_rows: usize,
    pub unknown_reused_train_rows: usize,
    pub excluded_reused_train_rows: usize,
    /// Includes excluded/unknown fitting declarations; never shrinks the final holdout scope.
    pub final_holdout_fitting_rows: usize,
}

#[derive(Debug, Serialize)]
pub struct ValidationRollingAuditFacts {
    pub sources: Vec<ValidationRollingSourceCounts>,
    pub observations: Vec<ValidationRollingObservationAudit>,
    #[serde(skip)]
    pub reference_visits: usize,
    #[serde(skip)]
    pub retained_bytes: usize,
}

fn space(parts: &[usize]) -> Result<usize> {
    parts.iter().try_fold(0usize, |n, v| {
        n.checked_add(*v)
            .filter(|n| *n <= ValidationRules::baseline().maximum_frozen_bytes)
            .ok_or_else(|| capacity("validation_rolling_bytes"))
    })
}

fn fitting(stage: Option<ResearchStage>) -> bool {
    matches!(
        stage,
        Some(ResearchStage::Train | ResearchStage::Tune | ResearchStage::Calibration)
    )
}

fn assess_clock(
    original: &ValidationDependencyObservation,
    clock: Option<RollingClock>,
    expected_cutoff: DateTime<Utc>,
    final_overlap: bool,
) -> Result<(bool, bool, Vec<ValidationRollingFitReason>)> {
    use ValidationRollingFitReason as R;
    let mut reasons = Vec::new();
    let (known, research) = if let Some(c) = clock {
        if c.read_as_of != expected_cutoff {
            return Err(conflict("validation_rolling_original_cutoff"));
        }
        validate_timestamp(c.read_as_of, "validation_rolling_read_as_of")?;
        for at in [
            c.version_visible,
            c.knowledge_floor,
            c.label_end,
            c.evidence_available,
            c.outcome_available,
        ]
        .into_iter()
        .flatten()
        {
            validate_timestamp(at, "validation_rolling_original_clock")?;
        }
        if !c.value_known {
            reasons.push(R::UnknownValue);
        }
        if !c.observed {
            reasons.push(R::NotObserved);
        }
        for (at, missing, late) in [
            (
                c.version_visible,
                R::MissingSelectedVersion,
                R::VersionNotVisible,
            ),
            (c.label_end, R::UnknownLabelEnd, R::LabelNotEnded),
            (
                c.evidence_available,
                R::UnknownEvidenceAvailability,
                R::EvidenceNotAvailable,
            ),
            (
                c.outcome_available,
                R::UnknownOutcomeAvailability,
                R::OutcomeNotAvailable,
            ),
        ] {
            match at {
                None => reasons.push(missing),
                Some(at) if at > c.read_as_of => reasons.push(late),
                _ => {}
            }
        }
        if c.knowledge_floor.is_some_and(|at| at > c.read_as_of) {
            reasons.push(R::CorrectionNotKnown);
        }
        if !c.temporal_eligible {
            reasons.push(R::OriginalLabelNotTemporal);
        }
        (c.value_known, c.research_eligible)
    } else {
        reasons.push(R::MissingLabel);
        (false, false)
    };
    if !original.isolation.interval.temporal_eligible {
        reasons.push(R::OriginalIntervalNotTemporal);
    }
    if !original.isolation.partition_eligible {
        reasons.push(R::OriginalIsolationExcluded);
    }
    if !original.dependency_eligible {
        reasons.push(R::OriginalDependencyExcluded);
    }
    if final_overlap {
        reasons.push(R::FinalHoldoutObservation);
    }
    Ok((known, research, reasons))
}

#[derive(Clone, Copy, Default)]
struct EarlierTests {
    rows: usize,
    main_rows: usize,
    sources: u16,
}

/// All input bodies must already be included in `reserved`; no source is filtered for success.
pub(crate) fn audit_rolling_sources<E: From<DomainError>>(
    sources: &[RollingSource<'_>],
    final_source: usize,
    clock: &impl Fn(Row) -> Result<Option<RollingClock>>,
    previous_visits: usize,
    reserved: usize,
    check: &(impl Fn() -> std::result::Result<(), E> + Sync),
) -> std::result::Result<ValidationRollingAuditFacts, E> {
    check()?;
    let rules = ValidationRules::baseline();
    if sources.is_empty()
        || sources.len() > rules.maximum_scenarios
        || sources.get(final_source).is_none_or(|s| !s.main)
        || sources
            .iter()
            .any(|s| s.fold >= rules.maximum_main_folds || s.rows.len() > rules.maximum_samples)
    {
        return Err(conflict("validation_rolling_sources").into());
    }
    if sources.iter().any(|s| s.fold > sources[final_source].fold) {
        return Err(conflict("validation_rolling_final_fold").into());
    }
    let total = sources.iter().try_fold(0usize, |n, s| {
        n.checked_add(s.rows.len())
            .filter(|n| *n <= rules.maximum_total_samples)
            .ok_or_else(|| capacity("validation_rolling_rows"))
    })?;
    let mut visits = previous_visits;
    let mut tick = || -> std::result::Result<(), E> {
        check()?;
        visits = visits
            .checked_add(1)
            .filter(|n| *n <= rules.maximum_visits)
            .ok_or_else(|| capacity("validation_rolling_visits"))?;
        Ok(())
    };
    tick()?;
    let mut index: BTreeMap<(NaiveDate, &str), Vec<Row>> = BTreeMap::new();
    let mut counts = vec![ValidationRollingSourceCounts::default(); sources.len()];
    for (source_index, source) in sources.iter().enumerate() {
        for (ordinal, row) in source.rows.iter().enumerate() {
            tick()?;
            if row.ordinal != ordinal || !digest(&row.observation_id) {
                return Err(conflict("validation_rolling_original_ordinal").into());
            }
            let key = (row.session_date, row.observation_id.as_str());
            let groups = index.len() + usize::from(!index.contains_key(&key));
            space(&[reserved, total * 64, groups * 256, 64 * 1024])?;
            index.entry(key).or_default().push(Row {
                source_index,
                ordinal,
            });
            counts[source_index].registered_rows += 1;
        }
    }
    let grouped_bytes = space(&[total * 64, index.len() * 256, 64 * 1024])?;
    let mut fit_rows = 0usize;
    let mut observations = Vec::with_capacity(index.len());
    for ((session_date, observation_id), members) in index {
        tick()?;
        let mut test_counts = [0usize; 16];
        for r in &members {
            tick()?;
            if sources[r.source_index].rows[r.ordinal].isolation.stage == Some(ResearchStage::Test)
            {
                test_counts[r.source_index] += 1;
            }
        }
        let mut earlier = [EarlierTests::default(); 8];
        let mut test_sources = Vec::new();
        for (source_index, &physical_rows) in test_counts[..sources.len()].iter().enumerate() {
            tick()?;
            if physical_rows == 0 {
                continue;
            }
            test_sources.push(ValidationRollingTestMembership {
                source_index,
                physical_rows,
            });
            for scope in earlier.iter_mut().skip(sources[source_index].fold + 1) {
                tick()?;
                scope.rows += physical_rows;
                scope.main_rows += usize::from(sources[source_index].main) * physical_rows;
                scope.sources |= 1 << source_index;
            }
        }
        let final_test_rows = test_counts[final_source];
        let mut fits = Vec::new();
        for &r in &members {
            tick()?;
            let source = &sources[r.source_index];
            let original = &source.rows[r.ordinal];
            if !fitting(original.isolation.stage) {
                continue;
            }
            fit_rows += 1;
            space(&[reserved, grouped_bytes, fit_rows * 256, 64 * 1024])?;
            let stage = original.isolation.stage.expect("fitting stage checked");
            let previous = earlier[source.fold];
            let final_holdout_overlap = final_test_rows > 0;
            let (label_known, original_research_eligible, reasons) = assess_clock(
                original,
                clock(r)?,
                source.partitions.partition(stage).label_read_as_of,
                final_holdout_overlap,
            )?;
            let eligible = reasons.is_empty();
            let count = &mut counts[r.source_index];
            count.fitting_rows += 1;
            count.final_holdout_fitting_rows += usize::from(final_holdout_overlap);
            if stage == ResearchStage::Train && previous.rows > 0 {
                count.reused_train_rows += 1;
                if eligible {
                    count.eligible_reused_train_rows += 1;
                } else if !label_known {
                    count.unknown_reused_train_rows += 1;
                } else {
                    count.excluded_reused_train_rows += 1;
                }
            }
            fits.push(ValidationRollingFitAudit {
                row: r,
                stage,
                earlier_test_rows: previous.rows,
                earlier_main_test_rows: previous.main_rows,
                earlier_test_source_mask: previous.sources,
                label_known,
                original_research_eligible,
                time_and_isolation_eligible: eligible,
                final_holdout_overlap,
                reasons,
            });
        }
        observations.push(ValidationRollingObservationAudit {
            session_date,
            observation_id: observation_id.into(),
            members,
            test_sources,
            final_test_rows,
            fitting: fits,
        });
    }
    tick()?;
    let mut out = ValidationRollingAuditFacts {
        sources: counts,
        observations,
        reference_visits: visits,
        retained_bytes: 0,
    };
    let encoded = encoded_size(&out, rules.maximum_frozen_bytes)?;
    space(&[
        reserved,
        grouped_bytes,
        fit_rows * 256,
        encoded,
        encoded,
        64 * 1024,
    ])?;
    out.retained_bytes = space(&[encoded, encoded, 64 * 1024])?;
    check()?;
    Ok(out)
}

#[cfg(test)]
#[path = "validation_rolling_tests.rs"]
mod tests;
