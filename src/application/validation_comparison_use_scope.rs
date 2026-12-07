use super::*;
#[derive(Clone, Copy)]
pub(super) struct UseRow<'a> {
    pub ordinal: usize,
    pub stage: Option<ResearchStage>,
    pub label: usize,
    pub mask: u8,
    pub key: &'a ValidationObservationKey,
    pub scope_source: Option<usize>,
}
pub(super) fn collect<'a, 'r>(
    evidence: Evidence<'a>,
    plan: Plan<'a>,
    rows: impl IntoIterator<Item = UseRow<'r>>,
    held: usize,
    visits: &mut usize,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationComparisonUse<'a>> {
    tick(visits, 1, check)?;
    let fixed = space(&[
        held,
        65536,
        size(
            &plan.outcome,
            ValidationRules::baseline().maximum_frozen_bytes,
        )?,
    ])?;
    let bit = evidence.baseline.map(|b| {
        ResearchBaseline::ALL
            .iter()
            .position(|v| *v == b)
            .expect("fixed baseline")
    });
    if matches!(
        plan.selection,
        Selection::Eligible | Selection::PossibleEligible
    ) && bit.is_none()
    {
        return Err(conflict("validation_comparison_use_selection").into());
    }
    let scope = match plan.selection {
        Selection::None => ValidationComparisonUseScope::NotExecuted,
        Selection::PossibleEligible => ValidationComparisonUseScope::Possible,
        _ => ValidationComparisonUseScope::Confirmed,
    };
    let mut value = ValidationComparisonUse {
        source_index: evidence.source_index,
        job_id: evidence.job_id,
        phase: evidence.phase,
        baseline: evidence.baseline,
        penalty: evidence.penalty,
        original_stage: evidence.stage,
        receipt: evidence.receipt,
        used_at: evidence.at,
        body_hash: evidence.body_hash,
        evidence_hash: "0".repeat(64),
        first_sample: evidence.range.start,
        scope_samples: evidence
            .range
            .end
            .checked_sub(evidence.range.start)
            .ok_or_else(|| conflict("validation_comparison_use_range"))?,
        original_rows: 0,
        label_counts: [0; 3],
        eligible_rows: 0,
        scope,
        scope_rows: 0,
        used_rows: None,
        overlap_physical_rows: 0,
        observations: vec![],
        outcome: plan.outcome,
    };
    let mut keys = BTreeMap::new();
    let mut ordinal = evidence.range.start;
    for row in rows {
        tick(visits, 1, check)?;
        if row.ordinal != ordinal
            || ordinal >= evidence.range.end
            || row.label >= 3
            || row.mask & 0x80 != 0
        {
            return Err(conflict("validation_comparison_use_row").into());
        }
        ordinal = ordinal
            .checked_add(1)
            .ok_or_else(|| conflict("validation_comparison_use_range"))?;
        if row.stage != evidence.stage {
            continue;
        }
        value.original_rows += 1;
        value.label_counts[row.label] += 1;
        let eligible = match bit {
            Some(bit) => {
                let selected = row.mask & (1 << bit) != 0;
                if selected && row.label != 0 {
                    return Err(conflict("validation_comparison_use_eligible_label").into());
                }
                selected
            }
            None => plan.selection != Selection::KnownLabels || row.label == 0,
        };
        value.eligible_rows += usize::from(eligible);
        let selected = match plan.selection {
            Selection::All => true,
            Selection::KnownLabels => row.label == 0,
            Selection::Eligible | Selection::PossibleEligible => eligible,
            Selection::None => false,
        };
        if !selected {
            continue;
        }
        value.scope_rows += 1;
        if let Some(source) = row.scope_source {
            value.overlap_physical_rows += 1;
            if let Some(old) = keys.get(row.key) {
                if *old != source {
                    return Err(conflict("validation_comparison_use_alias").into());
                }
            } else {
                let bytes = (keys.len() + 1)
                    .checked_mul(512)
                    .ok_or_else(|| capacity("validation_comparison_use_workspace"))?;
                space(&[fixed, bytes])?;
                keys.insert(row.key.clone(), source);
            }
        }
    }
    if ordinal != evidence.range.end {
        return Err(conflict("validation_comparison_use_range").into());
    }
    value.used_rows = if scope == ValidationComparisonUseScope::Possible {
        None
    } else {
        Some(value.scope_rows)
    };
    if plan
        .expected_eligible
        .is_some_and(|n| n != value.eligible_rows)
        || plan
            .expected_used
            .is_some_and(|n| Some(n) != value.used_rows)
    {
        return Err(conflict("validation_comparison_use_count").into());
    }
    value.observations = keys
        .into_iter()
        .map(|(key, source)| ValidationUsedObservation::new(source, key))
        .collect();
    value.evidence_hash = content_hash(&(
        VERSION,
        evidence.job_id,
        evidence.phase,
        evidence.baseline,
        evidence.penalty,
        evidence.stage,
        evidence.receipt,
        evidence.at,
        evidence.body_hash,
        evidence.range.start,
        evidence.range.end,
    ))?;
    let bytes = size(&value, ValidationRules::baseline().maximum_frozen_bytes)?;
    space(&[held, bytes, bytes, bytes])?;
    check()?;
    Ok(value)
}
