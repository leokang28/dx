//! Source-reference lifecycle; completed source reads are staged in short pages.
use super::error::Result;
use crate::domain::direct_inputs::*;
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize)]
pub struct Manifest {
    pub id: Uuid,
    pub plan: InputPlan,
    pub sealed: bool,
    pub content_hash: Option<String>,
    pub sealed_at: Option<DateTime<Utc>>,
}
#[derive(Clone, Debug)]
pub struct StoredUnit {
    pub id: Uuid,
    pub manifest_id: Uuid,
    pub ordinal: usize,
    pub content_hash: String,
    pub capture: CapturedUnit,
}

#[derive(Debug)]
pub enum SourceValues {
    Market(Vec<crate::domain::source_read::AcceptedDaily>),
    News(Vec<crate::domain::news_input::NewsInput>),
}
pub trait DirectSource: Sync {
    fn capture(&self, scope: &InputScope) -> impl Future<Output = Result<CapturedUnit>> + Send;
    fn reread(&self, unit: &StoredUnit) -> impl Future<Output = Result<SourceValues>> + Send;
}

pub trait DirectInputRepository: Sync {
    fn create_manifest(
        &self,
        intent: &str,
        plan: &InputPlan,
    ) -> impl Future<Output = Result<Manifest>> + Send;
    fn manifest(&self, id: Uuid) -> impl Future<Output = Result<Manifest>> + Send;
    fn start_unit(
        &self,
        id: Uuid,
        ordinal: usize,
        capture: &CapturedUnit,
    ) -> impl Future<Output = Result<Uuid>> + Send;
    fn stage_page(
        &self,
        unit: Uuid,
        index: usize,
        members: &[InputMember],
    ) -> impl Future<Output = Result<()>> + Send;
    fn seal_unit(&self, unit: Uuid) -> impl Future<Output = Result<String>> + Send;
    fn fail_unit(&self, unit: Uuid) -> impl Future<Output = Result<()>> + Send;
    fn sealed_unit(
        &self,
        manifest: Uuid,
        ordinal: usize,
    ) -> impl Future<Output = Result<Option<StoredUnit>>> + Send;
    fn seal_manifest(&self, id: Uuid) -> impl Future<Output = Result<Manifest>> + Send;
}
pub async fn persist_unit(
    store: &impl DirectInputRepository,
    manifest: Uuid,
    ordinal: usize,
    capture: &CapturedUnit,
) -> Result<Uuid> {
    capture.validate()?;
    let id = store.start_unit(manifest, ordinal, capture).await?;
    let result = async {
        for (index, page) in capture.members.chunks(1024).enumerate() {
            store.stage_page(id, index, page).await?;
        }
        store.seal_unit(id).await?;
        Ok(())
    }
    .await;
    if let Err(error) = result {
        let _ = store.fail_unit(id).await;
        return Err(error);
    }
    Ok(id)
}
