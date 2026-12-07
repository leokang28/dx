use super::*;

const FIELDS: [&str; 18] = [
    "registered",
    "population",
    "population_known_labels",
    "population_unknown_labels",
    "known_labels",
    "unknown_labels",
    "prediction_inputs",
    "eligible_labels",
    "predictions",
    "missing_predictions",
    "eligible_labels_without_prediction",
    "eligible_responses",
    "eligible_events",
    "triggered",
    "not_triggered",
    "unknown_trigger",
    "eligible_triggered_responses",
    "eligible_nontriggered_responses",
];
const PURPOSES: [&str; 5] = [
    "train_diagnostic",
    "tune_diagnostic",
    "calibration_fit",
    "test_evaluation",
    "outside_registered_intervals",
];

pub(super) fn verify(
    cal: &Value,
    fit: &ValidationPavFit,
    check: RegistrationSourceCheck<'_>,
) -> Result<usize> {
    let purposes = &cal["purposes"];
    keys(purposes, &PURPOSES)?;
    let maximum = ValidationRules::baseline().maximum_samples;
    let mut total = 0usize;
    for purpose in PURPOSES {
        check()?;
        let value = &purposes[purpose];
        keys(value, &FIELDS)?;
        let mut c = [0usize; 18];
        for (i, f) in FIELDS.into_iter().enumerate() {
            c[i] = number(&value[f])?;
            if c[i] > maximum || (i != 0 && c[i] > c[0]) {
                return Err(conflict("validation_calibration_document_count_bound").into());
            }
        }
        if c[4] + c[5] != c[0]
            || c[2] + c[3] != c[1]
            || c[2] > c[4]
            || c[3] > c[5]
            || c[8] + c[9] != c[0]
            || c[13] + c[14] + c[15] != c[0]
            || c[11] + c[10] != c[7]
            || c[12] > c[11]
            || c[11] > c[8]
            || c[7] > c[4]
            || c[16] > c[13]
            || c[17] > c[14]
            || c[16] + c[17] > c[11]
        {
            return Err(conflict("validation_calibration_document_denominators").into());
        }
        total = total
            .checked_add(c[0])
            .filter(|n| *n <= maximum)
            .ok_or_else(|| conflict("validation_calibration_document_total"))?;
    }
    if total != number(&cal["scan"]["original_counts"]["registered"])?
        || number(&purposes["calibration_fit"]["eligible_events"])? != fit.eligible_samples()
    {
        return Err(conflict("validation_calibration_document_fit_subset").into());
    }
    let groups = cal["fitting"]["combined_groups"]
        .as_object()
        .ok_or_else(|| conflict("validation_calibration_document_groups"))?;
    if groups.len() > fit.eligible_samples() {
        return Err(conflict("validation_calibration_document_groups").into());
    }
    let (mut samples, mut positive) = (0usize, 0usize);
    for (key, g) in groups {
        check()?;
        keys(g, &["samples", "positive"])?;
        let n = number(&g["samples"])?;
        let p = number(&g["positive"])?;
        if !digest(key) || n == 0 || n > maximum || p > n {
            return Err(conflict("validation_calibration_document_group_counts").into());
        }
        samples = samples
            .checked_add(n)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| conflict("validation_calibration_document_group_total"))?;
        positive = positive
            .checked_add(p)
            .filter(|n| *n <= maximum)
            .ok_or_else(|| conflict("validation_calibration_document_group_total"))?;
    }
    if (samples, positive) != (fit.eligible_samples(), fit.positive_samples()) {
        return Err(conflict("validation_calibration_document_group_total").into());
    }
    Ok(groups.len())
}
