//! Original source order and compact dependency prefix. None of these internal values is authority.
use super::super::validation_source_preparation::ValidationPublishedInputReference;
use super::*;
use crate::domain::validation_scope::ValidationComponent;

#[derive(Debug)]
pub(super) struct Layout {
    pub start: usize,
    pub end: usize,
    pub days: usize,
    pub pages: usize,
    pub samples: usize,
}
fn source(work: &ValidationStatisticsWork) -> Option<usize> {
    match work {
        ValidationStatisticsWork::OriginalDay { source_index, .. }
        | ValidationStatisticsWork::EvaluationPage { source_index, .. }
        | ValidationStatisticsWork::SourceRawDiagnostics { source_index, .. }
        | ValidationStatisticsWork::Calibration { source_index, .. }
        | ValidationStatisticsWork::SourceComplete { source_index }
        | ValidationStatisticsWork::FailedSource { source_index } => Some(*source_index),
        _ => None,
    }
}
pub(super) fn layout(
    units: &[ValidationStatisticsWorkUnit],
    selected: usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<Layout> {
    let mut first = None;
    let mut last = None;
    for (ordinal, u) in units.iter().enumerate() {
        check()?;
        if source(&u.work) == Some(selected) {
            if u.ordinal != ordinal
                || matches!(u.work, ValidationStatisticsWork::FailedSource { .. })
                || last.is_some_and(|p| ordinal != p + 1)
            {
                return Err(conflict("validation_source_completion_layout").into());
            }
            first.get_or_insert(ordinal);
            last = Some(ordinal);
        }
    }
    let start = first.ok_or_else(|| conflict("validation_source_completion_source"))?;
    let end = last.unwrap();
    if !matches!(
        units[end].work,
        ValidationStatisticsWork::SourceComplete { .. }
    ) {
        return Err(conflict("validation_source_completion_final_unit").into());
    }
    let mut cursor = start;
    let mut days = 0;
    let mut samples = 0usize;
    while let ValidationStatisticsWork::OriginalDay {
        day_ordinal,
        candidates,
        ..
    } = units[cursor].work
    {
        check()?;
        if day_ordinal != days {
            return Err(conflict("validation_source_completion_days").into());
        }
        samples = samples
            .checked_add(candidates)
            .filter(|n| *n <= ValidationRules::baseline().maximum_samples)
            .ok_or_else(|| conflict("validation_source_completion_samples"))?;
        days += 1;
        cursor += 1;
        if cursor > end {
            return Err(conflict("validation_source_completion_days").into());
        }
    }
    if days == 0 {
        return Err(conflict("validation_source_completion_days").into());
    }
    let page_size = ValidationRules::baseline().batch_size;
    let pages = samples.div_ceil(page_size);
    for page in 0..pages {
        check()?;
        let expected = (
            page,
            page * page_size,
            (samples - page * page_size).min(page_size),
        );
        if !matches!(units.get(cursor).map(|u| &u.work), Some(ValidationStatisticsWork::EvaluationPage {
            page_ordinal, first_sample, samples, ..
        }) if (*page_ordinal, *first_sample, *samples) == expected)
        {
            return Err(conflict("validation_source_completion_pages").into());
        }
        cursor += 1;
    }
    for component in ValidationComponent::ALL {
        check()?;
        if !matches!(units.get(cursor).map(|u| &u.work), Some(ValidationStatisticsWork::SourceRawDiagnostics { component: c, .. }) if *c == component)
            || !matches!(units.get(cursor + 1).map(|u| &u.work), Some(ValidationStatisticsWork::Calibration { component: c, .. }) if *c == component)
        {
            return Err(conflict("validation_source_completion_components").into());
        }
        cursor += 2;
    }
    if cursor != end {
        return Err(conflict("validation_source_completion_prefix").into());
    }
    check()?;
    Ok(Layout {
        start,
        end,
        days,
        pages,
        samples,
    })
}

#[derive(Debug, Serialize)]
pub(super) struct Reference {
    pub ordinal: usize,
    pub unit_hash: String,
    /// Existing receipt result: for EvaluationPage this remains the original input page root.
    pub result_hash: String,
    pub page_audit_hash: Option<String>,
}
pub(super) struct State {
    pub references: Vec<Reference>,
    pub published_input_hash: Option<String>,
}
impl State {
    pub fn retained(&self) -> usize {
        self.references.capacity() * std::mem::size_of::<Reference>()
            + self
                .references
                .iter()
                .map(|r| {
                    r.unit_hash.capacity()
                        + r.result_hash.capacity()
                        + r.page_audit_hash.as_ref().map_or(0, String::capacity)
                })
                .sum::<usize>()
            + self
                .published_input_hash
                .as_ref()
                .map_or(0, String::capacity)
            + SCRATCH
    }
    pub fn check_reference(
        &self,
        layout: &Layout,
        unit: &ValidationStatisticsWorkUnit,
        candidate: &Reference,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        check()?;
        if self.references.len() >= layout.end - layout.start
            || candidate.ordinal != layout.start + self.references.len()
            || candidate.ordinal != unit.ordinal
            || candidate.unit_hash != unit.content_hash
            || candidate.page_audit_hash.is_some()
                != matches!(unit.work, ValidationStatisticsWork::EvaluationPage { .. })
        {
            return Err(conflict("validation_source_completion_order").into());
        }
        check()?;
        Ok(())
    }
    pub fn input_matches(
        &self,
        layout: &Layout,
        input: &ValidationPublishedInputReference,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        self.pages_match(layout, input.pages(), check)
    }
    pub fn pages_match(
        &self,
        layout: &Layout,
        pages: &[super::super::validation_source_preparation::ValidationPublishedPageReference],
        check: RegistrationSourceCheck<'_>,
    ) -> Result<()> {
        check()?;
        if pages.len() != layout.pages || self.references.len() < layout.days + layout.pages {
            return Err(conflict("validation_source_completion_input_pages").into());
        }
        for (ordinal, page) in pages.iter().enumerate() {
            check()?;
            let original = &self.references[layout.days + ordinal];
            if page.page_ordinal != ordinal
                || page.unit_ordinal != original.ordinal
                || page.unit_hash != original.unit_hash
                || page.content_hash != original.result_hash
                || original.page_audit_hash.is_none()
            {
                return Err(conflict("validation_source_completion_input_page").into());
            }
        }
        check()?;
        Ok(())
    }
    pub fn check_input_hash(&self, root: &str) -> Result<()> {
        if self
            .published_input_hash
            .as_ref()
            .is_some_and(|old| old != root)
        {
            return Err(conflict("validation_source_completion_input_publication").into());
        }
        Ok(())
    }
    pub fn complete(&self, layout: &Layout, check: RegistrationSourceCheck<'_>) -> Result<()> {
        check()?;
        if self.references.len() != layout.end - layout.start || self.published_input_hash.is_none()
        {
            return Err(conflict("validation_source_completion_missing_dependency").into());
        }
        check()?;
        Ok(())
    }
}
