use super::{error::Result, quality::quality_report, reading::CapturedInput};
use crate::domain::{
    policy::content_hash,
    snapshot::{Snapshot, SnapshotContent},
};
pub fn build_snapshot(input: &CapturedInput) -> Result<Snapshot> {
    Ok(Snapshot::new(SnapshotContent {
        observation_count: (input.news().len() + input.market().0.len()) as u32,
        schema_version: "snapshot-0.1".into(),
        read_context: input.context.clone(),
        dataset_hash: input.dataset_hash.clone(),
        policies_hash: content_hash(&input.policies)?,
        selected_revision_ids: input.revision_ids(),
        quality: quality_report(input),
        model_version: None,
    })?)
}
