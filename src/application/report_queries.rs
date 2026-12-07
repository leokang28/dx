//! Bounded report projections; each cursor is tied to one sealed report and collection.
use super::error::Result;
use crate::domain::{
    daily_report::*,
    error::DomainError,
    market_features::SecurityFeature,
    market_graph::{CandidateEdge, CandidateGroup},
    news_result::{ArticleEvidence, StoredCandidate},
    time::Mode,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportPageQuery {
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub input_manifest_id: Uuid,
    #[serde(default = "default_limit")]
    pub limit: u16,
    pub cursor: Option<String>,
}
fn default_limit() -> u16 {
    20
}
impl ReportPageQuery {
    pub fn context(&self) -> ReportReadContext {
        ReportReadContext {
            as_of: self.as_of,
            mode: self.mode,
            input_manifest_id: self.input_manifest_id,
        }
    }
    pub fn after(
        &self,
        report: &CandidateReport,
        collection: &ReportCollection,
    ) -> Result<Option<String>> {
        self.context().validate_report(report)?;
        if !(1..=20).contains(&self.limit) {
            return Err(DomainError::invalid("limit", "page limit must be 1..20").into());
        }
        self.cursor
            .as_ref()
            .map(|s| {
                if s.len() > 2048 {
                    return Err(DomainError::invalid("cursor", "cursor too long").into());
                }
                let c: ReportCursor = hex::decode(s)
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .ok_or_else(|| DomainError::invalid("cursor", "invalid cursor"))?;
                if c.report != report.id
                    || c.hash != report.content_hash
                    || c.collection != *collection
                {
                    return Err(DomainError::new(
                        "context_conflict",
                        "cursor",
                        "cursor belongs to a different report or collection",
                    )
                    .into());
                }
                Ok(c.after)
            })
            .transpose()
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ReportCollection {
    News,
    Securities,
    Groups,
    Edges,
    Evidence { ordinal: u32 },
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportCursor {
    report: Uuid,
    hash: String,
    collection: ReportCollection,
    after: String,
}
#[derive(Serialize, Deserialize)]
pub struct ReportNewsItem {
    pub candidate: StoredCandidate,
    pub market: NewsMarketContext,
}
#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ReportItem {
    News(Box<ReportNewsItem>),
    Security(Box<SecurityFeature>),
    Group(CandidateGroup),
    Edge(CandidateEdge),
    Evidence(ArticleEvidence),
}
#[derive(Serialize, Deserialize)]
pub struct ReportPage {
    pub report_id: Uuid,
    pub content_hash: String,
    pub context: ReportReadContext,
    pub items: Vec<ReportItem>,
    pub next_cursor: Option<String>,
}
impl ReportPage {
    pub fn new(
        report: &CandidateReport,
        collection: ReportCollection,
        query: ReportPageQuery,
        mut values: Vec<(String, ReportItem)>,
    ) -> Result<Self> {
        let more = values.len() > usize::from(query.limit);
        values.truncate(usize::from(query.limit));
        let next_cursor = if more {
            values
                .last()
                .map(|(key, _)| {
                    serde_json::to_vec(&ReportCursor {
                        report: report.id,
                        hash: report.content_hash.clone(),
                        collection,
                        after: key.clone(),
                    })
                    .map(hex::encode)
                })
                .transpose()
                .map_err(|_| DomainError::invalid("cursor", "cannot encode cursor"))?
        } else {
            None
        };
        let page = Self {
            report_id: report.id,
            content_hash: report.content_hash.clone(),
            context: query.context(),
            items: values.into_iter().map(|(_, v)| v).collect(),
            next_cursor,
        };
        if serde_json::to_vec(&page)
            .map_err(|_| DomainError::invalid("page", "cannot encode page"))?
            .len()
            > 8 * 1024 * 1024
        {
            return Err(DomainError::new(
                "capacity_exceeded",
                "page",
                "page exceeds 8 MiB; request a smaller limit",
            )
            .into());
        }
        Ok(page)
    }
}
pub trait ReportQueryRepository: Send + Sync {
    fn report_page(
        &self,
        id: Uuid,
        collection: ReportCollection,
        query: ReportPageQuery,
    ) -> impl Future<Output = Result<ReportPage>> + Send;
}
