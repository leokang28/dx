//! Complete original coordinates and declared pair scopes; no caller-supplied sample filtering.
use super::*;
use crate::application::{
    validation_dependency_inventory::{
        ValidationDependencyScenario, ValidationDependencyScenarioBinding as Binding,
    },
    validation_manifest::ValidationScenarioKind,
    validation_protocol::ValidationProtocolRequest,
    validation_work_plan::ValidationSeriesSubject,
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct DayRange {
    pub day: usize,
    pub first: usize,
    pub end: usize,
}
pub(super) fn day_ranges(
    counts: &[usize],
    first: usize,
    rows: usize,
    total: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<Vec<DayRange>> {
    if rows == 0 || rows > 128 || total > ValidationRules::baseline().maximum_samples {
        return Err(conflict("validation_audit_page_range").into());
    }
    let end = first
        .checked_add(rows)
        .filter(|n| *n <= total)
        .ok_or_else(|| conflict("validation_audit_page_range"))?;
    let mut offset = 0usize;
    let mut ranges = Vec::new();
    for (day, count) in counts.iter().enumerate() {
        check()?;
        let next = offset
            .checked_add(*count)
            .filter(|n| *n <= total)
            .ok_or_else(|| conflict("validation_audit_original_days"))?;
        let start = offset.max(first);
        let stop = next.min(end);
        if start < stop {
            ranges.push(DayRange {
                day,
                first: start - first,
                end: stop - first,
            });
        }
        offset = next;
    }
    if offset != total || ranges.iter().map(|r| r.end - r.first).sum::<usize>() != rows {
        return Err(conflict("validation_audit_original_days").into());
    }
    check()?;
    Ok(ranges)
}

pub(in crate::application) fn source_scopes(
    request: &ValidationProtocolRequest,
    scenarios: &[ValidationDependencyScenario],
    source: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<BTreeSet<usize>> {
    if request.manifest.scenarios.len() != scenarios.len() {
        return Err(conflict("validation_audit_scopes").into());
    }
    let mut selected = BTreeSet::new();
    for (index, (declared, actual)) in request.manifest.scenarios.iter().zip(scenarios).enumerate()
    {
        check()?;
        if declared.scenario_id != actual.scenario_id {
            return Err(conflict("validation_audit_scopes").into());
        }
        if matches!(actual.binding, Binding::Actual { source_index } | Binding::ReusedMain { source_index } if source_index == source)
        {
            selected.insert(index + 1);
            if matches!(declared.evaluation, ValidationScenarioKind::Main { .. }) {
                selected.insert(0);
            }
        }
    }
    if selected.is_empty() {
        return Err(conflict("validation_audit_scopes").into());
    }
    Ok(selected)
}

pub(super) type Pair = (ValidationComponent, ValidationComponent);
pub(super) fn declared_pairs(
    scopes: &BTreeSet<usize>,
    subjects: impl IntoIterator<Item = (usize, Pair)>,
    check: RegistrationSourceCheck<'_>,
) -> Result<BTreeMap<Pair, Vec<usize>>> {
    let mut pairs = BTreeMap::<Pair, BTreeSet<usize>>::new();
    for (scope, pair) in subjects {
        check()?;
        if scopes.contains(&scope) {
            if pair.0 == pair.1 {
                return Err(conflict("validation_audit_contrast").into());
            }
            pairs.entry(pair).or_default().insert(scope);
        }
    }
    if pairs.is_empty() {
        return Err(conflict("validation_audit_contrasts").into());
    }
    check()?;
    Ok(pairs
        .into_iter()
        .map(|(p, s)| (p, s.into_iter().collect()))
        .collect())
}

pub(in crate::application) fn plan_pairs(
    plan: &ValidationStatisticsPlan,
    scopes: &BTreeSet<usize>,
    check: RegistrationSourceCheck<'_>,
) -> Result<BTreeMap<Pair, Vec<usize>>> {
    for series in plan.series() {
        check()?;
        if matches!(series.subject, ValidationSeriesSubject::Pair { .. }) {
            plan.ranges()
                .get(series.range_index)
                .ok_or_else(|| conflict("validation_audit_pair_range"))?;
        }
    }
    let subjects = plan.series().iter().filter_map(|series| {
        if let ValidationSeriesSubject::Pair {
            candidate,
            baseline,
        } = series.subject
        {
            Some((
                plan.ranges()[series.range_index].scope_index,
                (candidate, baseline),
            ))
        } else {
            None
        }
    });
    declared_pairs(scopes, subjects, check)
}
