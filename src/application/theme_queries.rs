//! Bounded read contracts tied to one immutable run and filter set.
use super::{error::Result, theme_runs::ThemeRepository};
use crate::domain::{
    daily_report::ReportReadContext, error::DomainError, theme_result::*, time::Mode,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThemeResultView {
    pub run_id: Uuid,
    pub report_id: Uuid,
    pub dataset_id: Option<Uuid>,
    pub context: ReportReadContext,
    pub rule_version: String,
    pub rule_hash: String,
    pub content_hash: String,
    pub summary: ThemeSummary,
}
pub async fn read_theme(
    store: &impl ThemeRepository,
    id: Uuid,
    context: &ReportReadContext,
) -> Result<ThemeResultView> {
    let run = store.theme_run(id).await?;
    run.validate_read(context)?;
    Ok(ThemeResultView {
        run_id: id,
        report_id: run.report_id,
        dataset_id: run.dataset_id,
        context: run.context,
        rule_version: run.rule_version,
        rule_hash: run.rule_hash,
        content_hash: run.content_hash.expect("validated sealed hash"),
        summary: run.summary.expect("validated summary"),
    })
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeCollection {
    Observations,
    Links,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemePageQuery {
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub input_manifest_id: Uuid,
    pub theme_id: Option<String>,
    pub security_id: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: u16,
    pub cursor: Option<String>,
}
fn default_limit() -> u16 {
    20
}
fn is_hash(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeCursor {
    run: Uuid,
    hash: String,
    collection: ThemeCollection,
    theme_id: Option<String>,
    security_id: Option<String>,
    after: String,
}
impl ThemePageQuery {
    pub fn context(&self) -> ReportReadContext {
        ReportReadContext {
            as_of: self.as_of,
            mode: self.mode,
            input_manifest_id: self.input_manifest_id,
        }
    }
    pub fn after(
        &self,
        run: &ThemeResultView,
        collection: &ThemeCollection,
    ) -> Result<Option<String>> {
        if !(1..=20).contains(&self.limit) || self.theme_id.as_ref().is_some_and(|v| !is_hash(v)) {
            return Err(DomainError::invalid(
                "query",
                "limit must be 1..20 and theme_id must be a 64 digit lowercase hash",
            )
            .into());
        }
        if let Some(security) = &self.security_id {
            if *collection == ThemeCollection::Observations {
                return Err(DomainError::invalid(
                    "security_id",
                    "security filter applies to links only",
                )
                .into());
            }
            crate::domain::source_read::exchange_for_code(
                security.strip_prefix("TEST.").unwrap_or(security),
            )?;
        }
        self.cursor
            .as_ref()
            .map(|value| {
                if value.len() > 2048 {
                    return Err(DomainError::invalid("cursor", "cursor too long").into());
                }
                let cursor: ThemeCursor = hex::decode(value)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .ok_or_else(|| DomainError::invalid("cursor", "invalid cursor"))?;
                if cursor.run != run.run_id
                    || cursor.hash != run.content_hash
                    || cursor.collection != *collection
                    || cursor.theme_id != self.theme_id
                    || cursor.security_id != self.security_id
                {
                    return Err(DomainError::new(
                        "context_conflict",
                        "cursor",
                        "cursor belongs to another run, collection or filter",
                    )
                    .into());
                }
                if !is_hash(&cursor.after) {
                    return Err(DomainError::invalid("cursor", "invalid position").into());
                }
                Ok(cursor.after)
            })
            .transpose()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThemeObservationItem {
    pub observation: ThemeObservationRow,
    pub recorded_at: DateTime<Utc>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ThemeLinkItem {
    pub link: ThemeLinkRow,
    pub recorded_at: DateTime<Utc>,
    pub source: ThemeObservationItem,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ThemeItem {
    Observation(Box<ThemeObservationItem>),
    Link(Box<ThemeLinkItem>),
}
#[derive(Serialize, Deserialize)]
pub struct ThemePage {
    pub run_id: Uuid,
    pub report_id: Uuid,
    pub content_hash: String,
    pub context: ReportReadContext,
    pub items: Vec<ThemeItem>,
    pub next_cursor: Option<String>,
}
impl ThemePage {
    pub fn new(
        run: ThemeResultView,
        collection: ThemeCollection,
        query: ThemePageQuery,
        mut rows: Vec<(String, ThemeItem)>,
    ) -> Result<Self> {
        let more = rows.len() > usize::from(query.limit);
        rows.truncate(usize::from(query.limit));
        let next_cursor = if more {
            rows.last()
                .map(|(id, _)| {
                    serde_json::to_vec(&ThemeCursor {
                        run: run.run_id,
                        hash: run.content_hash.clone(),
                        collection,
                        theme_id: query.theme_id,
                        security_id: query.security_id,
                        after: id.clone(),
                    })
                    .map(hex::encode)
                })
                .transpose()
                .map_err(|_| DomainError::invalid("cursor", "cannot encode cursor"))?
        } else {
            None
        };
        Ok(Self {
            run_id: run.run_id,
            report_id: run.report_id,
            content_hash: run.content_hash,
            context: run.context,
            items: rows.into_iter().map(|(_, item)| item).collect(),
            next_cursor,
        })
    }
}
pub trait ThemeQueryRepository: Send + Sync {
    fn theme_page(
        &self,
        id: Uuid,
        collection: ThemeCollection,
        query: ThemePageQuery,
    ) -> impl Future<Output = Result<ThemePage>> + Send;
}
