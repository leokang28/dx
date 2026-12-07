//! Intrinsic public-body consistency; this never reconstructs execution authority.
use super::wire::ComparisonPublicationResponse;
use crate::{
    application::{
        comparison_queries::{ComparisonReadContext, ComparisonUnitIndex, ComparisonView},
        comparison_samples::size,
    },
    domain::{episode_contract::digest, policy::content_hash, time::validate_timestamp},
};
use anyhow::{Result, ensure};
use serde::Serialize;

pub(super) const WORKSPACE: usize = 128 * 1024 * 1024;

pub(super) fn bytes(value: &impl Serialize) -> Result<usize> {
    Ok(size(value, WORKSPACE)?)
}
pub(super) fn workspace(retained: usize, current: usize) -> Result<usize> {
    let total = current.checked_mul(4).and_then(|n| n.checked_add(retained));
    ensure!(
        total.is_some_and(|n| n <= WORKSPACE),
        "comparison_report_workspace"
    );
    Ok(total.unwrap())
}

/// The existing numerical/preparation formats hash an empty content_hash field.
/// Numerical formats additionally domain-separate by their fixed version string.
pub(super) fn root(value: &impl Serialize, version: &str, tagged: bool) -> Result<()> {
    let mut value = serde_json::to_value(value)?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| anyhow::anyhow!("comparison_report_body"))?;
    if let Some(actual) = object.get("version") {
        ensure!(
            actual.as_str() == Some(version),
            "comparison_report_body_version"
        );
    }
    let actual = object
        .insert("content_hash".into(), "".into())
        .and_then(|v| v.as_str().map(str::to_owned))
        .ok_or_else(|| anyhow::anyhow!("comparison_report_body_root"))?;
    ensure!(digest(&actual), "comparison_report_body_root");
    let expected = if tagged {
        content_hash(&(version, &value))?
    } else {
        content_hash(&value)?
    };
    ensure!(actual == expected, "comparison_report_body_root");
    Ok(())
}

pub(super) fn context(
    view: &ComparisonView,
    actual: &ComparisonReadContext,
    index: &ComparisonUnitIndex,
) -> Result<()> {
    ensure!(
        actual == &view.context && view.units.get(index.unit.ordinal) == Some(index),
        "comparison_report_context"
    );
    Ok(())
}

pub(super) fn publication(
    view: &ComparisonView,
    actual: &ComparisonPublicationResponse,
) -> Result<()> {
    validate_timestamp(actual.committed_at, "report_publication_at")?;
    validate_timestamp(actual.receipt_committed_at, "report_receipt_at")?;
    ensure!(
        actual.job_id == view.context.job_id
            && actual.header_hash == view.context.header_hash
            && actual.build_fingerprint == view.context.build_fingerprint
            && actual.ordinal < view.context.through_units
            && actual.committed_at >= view.context.registered_at
            && actual.receipt_committed_at >= view.context.registered_at
            && actual.committed_at.max(actual.receipt_committed_at) <= view.context.read_as_of
            && digest(&actual.content_hash)
            && digest(&actual.publication_id),
        "comparison_report_publication"
    );
    Ok(())
}

pub(super) fn indexed_publication(
    view: &ComparisonView,
    actual: &ComparisonPublicationResponse,
    index: &ComparisonUnitIndex,
) -> Result<()> {
    publication(view, actual)?;
    ensure!(
        actual.ordinal == index.unit.ordinal
            && actual.content_hash == index.content_hash
            && actual.committed_at.max(actual.receipt_committed_at) == index.available_at,
        "comparison_report_publication_index"
    );
    Ok(())
}
