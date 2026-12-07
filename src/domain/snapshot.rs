use super::{
    error::{DomainError, Result},
    policy::{ReadContext, content_hash},
    quality::QualityReport,
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotContent {
    /// News and market records; reference calendar/security rows are not observations.
    pub observation_count: u32,
    pub schema_version: String,
    pub read_context: ReadContext,
    pub dataset_hash: String,
    pub policies_hash: String,
    pub selected_revision_ids: Vec<Uuid>,
    pub quality: QualityReport,
    pub model_version: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub content_hash: String,
    pub content: SnapshotContent,
}
impl Snapshot {
    pub fn new(mut content: SnapshotContent) -> Result<Self> {
        content.selected_revision_ids.sort();
        content.selected_revision_ids.dedup();
        Ok(Self {
            content_hash: content_hash(&content)?,
            content,
        })
    }
    pub fn validate(&self) -> Result<()> {
        self.content.read_context.validate()?;
        if self.content_hash != content_hash(&self.content)?
            || self.content.model_version.is_some()
            || self.content.schema_version != "snapshot-0.1"
        {
            return Err(DomainError::new(
                "invariant_violation",
                "snapshot",
                "snapshot content or hash does not match M0 contract",
            ));
        }
        Ok(())
    }
}
