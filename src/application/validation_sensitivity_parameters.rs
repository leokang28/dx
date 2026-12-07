//! Exact grouped parameter changes; original full values remain present on both sides.
use super::*;
use crate::domain::comparison_rules::ComparisonThreshold;
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ValidationSensitivityParameterChange {
    pub field: String,
    pub main: Option<Value>,
    pub alternative: Option<Value>,
}

fn value(value: &impl Serialize) -> Result<Value> {
    serde_json::to_value(value)
        .map_err(|_| conflict("validation_sensitivity_parameter_encoding").into())
}

pub(super) fn changed_fields(
    prefix: &str,
    a: Value,
    b: Value,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<Vec<ValidationSensitivityParameterChange>> {
    let (Value::Object(mut a), Value::Object(mut b)) = (a, b) else {
        return Err(conflict("validation_sensitivity_parameter_shape").into());
    };
    let fields: BTreeSet<_> = a.keys().chain(b.keys()).cloned().collect();
    let mut changes = Vec::new();
    for field in fields {
        tick(visits, check)?;
        let (main, alternative) = (a.remove(&field), b.remove(&field));
        if main != alternative {
            changes.push(ValidationSensitivityParameterChange {
                field: format!("{prefix}.{field}"),
                main,
                alternative,
            });
        }
    }
    Ok(changes)
}

pub(super) fn differences(
    a: &ValidationSensitivitySource,
    b: &ValidationSensitivitySource,
    reserved: usize,
    visits: &mut usize,
    check: Check<'_>,
) -> Result<Vec<ValidationSensitivityParameterChange>> {
    let n = bytes(&(
        a.parameters(),
        b.parameters(),
        &a.evidence().research,
        &b.evidence().research,
        &a.evidence().comparison,
        &b.evidence().comparison,
    ))?;
    // Bound original metadata, JSON object nodes, changed-value ownership and encoding together.
    space(&[reserved, n, n, n, n, n, n, n, n, SCRATCH])?;
    let mut out = Vec::new();
    for (prefix, main, alternative) in [
        (
            "research",
            value(&a.parameters().research)?,
            value(&b.parameters().research)?,
        ),
        (
            "comparison",
            value(&a.parameters().comparison)?,
            value(&b.parameters().comparison)?,
        ),
        (
            "schema",
            value(&a.parameters().schema)?,
            value(&b.parameters().schema)?,
        ),
        (
            "research_context",
            value(&a.evidence().research)?,
            value(&b.evidence().research)?,
        ),
        (
            "comparison_context",
            value(&a.evidence().comparison)?,
            value(&b.evidence().comparison)?,
        ),
    ] {
        out.extend(changed_fields(prefix, main, alternative, visits, check)?);
    }
    check()?;
    Ok(out)
}

pub(super) fn threshold_change(
    main: &ComparisonThreshold,
    alternative: &ComparisonThreshold,
) -> Result<ValidationSensitivityParameterChange> {
    if main.comparison != alternative.comparison || main.value()? == alternative.value()? {
        return Err(conflict("validation_sensitivity_threshold").into());
    }
    Ok(ValidationSensitivityParameterChange {
        field: "comparison.score_threshold".into(),
        main: Some(value(main)?),
        alternative: Some(value(alternative)?),
    })
}
