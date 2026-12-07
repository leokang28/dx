use super::error::Result;
use crate::domain::record::NormalizedRecord;
use crate::domain::{error::DomainError, record::required};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoredFact {
    pub revision_id: Uuid,
    pub duplicate: bool,
}

pub trait FactRepository: Send + Sync {
    fn persist(&self, record: NormalizedRecord) -> impl Future<Output = Result<StoredFact>> + Send;
}

pub async fn ingest_one(
    store: &impl FactRepository,
    record: NormalizedRecord,
) -> Result<StoredFact> {
    record.validate()?;
    store.persist(record).await
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cursor {
    pub sequence: i64,
    pub key: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImportPage {
    #[serde(default)]
    pub coverage_limitation: Option<String>,
    #[serde(default)]
    pub observed_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub collection_error: Option<String>,
    pub source: String,
    pub cursor: Option<Cursor>,
    pub next_cursor: Option<Cursor>,
    pub exhausted: bool,
    pub coverage_start: DateTime<Utc>,
    pub coverage_end: DateTime<Utc>,
    /// Raw normalized envelopes, retained for quarantine when parsing fails.
    pub records: Vec<serde_json::Value>,
}
impl ImportPage {
    pub fn validate_bounds(&self) -> Result<()> {
        required(&self.source, "source")?;
        if self
            .coverage_limitation
            .as_ref()
            .is_some_and(|v| v.trim().is_empty() || v.len() > 256)
        {
            return Err(DomainError::invalid(
                "coverage_limitation",
                "nonempty reason up to 256 bytes required",
            )
            .into());
        }
        if self.records.len() > 256
            || serde_json::to_vec(self)
                .map_err(|_| DomainError::invalid("page", "serialization failed"))?
                .len()
                > 8 * 1024 * 1024
        {
            return Err(
                DomainError::invalid("page", "maximum 256 records and 8 MiB per page").into(),
            );
        }
        if self.coverage_start >= self.coverage_end {
            return Err(
                DomainError::invalid("coverage_end", "nonempty coverage window required").into(),
            );
        }
        Ok(())
    }
    pub fn validate_cursor(&self) -> std::result::Result<(), DomainError> {
        if (!self.exhausted && self.next_cursor.is_none())
            || self
                .next_cursor
                .as_ref()
                .is_some_and(|next| self.cursor.as_ref().is_some_and(|before| next <= before))
        {
            return Err(DomainError::new(
                "non_advancing_cursor",
                "next_cursor",
                "cursor must advance unless traversal is exhausted",
            ));
        }
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IngestError {
    pub code: String,
    pub retryable: bool,
    pub source: String,
    pub batch_id: Uuid,
    pub record_key: Option<String>,
    pub field: String,
    pub reason: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IngestResult {
    pub batch_id: Uuid,
    pub exhausted: bool,
    pub coverage_limitation: Option<String>,
    /// Stable derived versions accepted or reused by this page, in input order.
    pub revision_ids: Vec<Uuid>,
    pub accepted: u32,
    pub duplicate: u32,
    pub quarantined: u32,
    pub status: String,
    pub errors: Vec<IngestError>,
    pub checkpoint: Option<Cursor>,
}
pub trait BatchRepository: Send + Sync {
    fn ingest_page(&self, page: ImportPage) -> impl Future<Output = Result<IngestResult>> + Send;
}
pub async fn ingest_page(store: &impl BatchRepository, page: ImportPage) -> Result<IngestResult> {
    page.validate_bounds()?;
    store.ingest_page(page).await
}
