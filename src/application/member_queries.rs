use super::{error::Result, member_runs::MemberRepository};
use crate::domain::{
    daily_report::ReportReadContext,
    error::DomainError,
    member_result::{FrozenSecurity, MemberFrozenContext, MemberSummary},
    member_state::{MemberRole, MemberState},
    time::Mode,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberResultView {
    pub run_id: Uuid,
    pub evidence_run_id: Uuid,
    pub theme_id: String,
    pub freeze_report_id: Uuid,
    pub evaluation_report_id: Uuid,
    pub previous_member_run_id: Option<Uuid>,
    pub context: ReportReadContext,
    pub rule_version: String,
    pub rule_hash: String,
    pub content_hash: String,
    pub frozen_context: MemberFrozenContext,
    pub summary: MemberSummary,
}
pub async fn read_member(
    store: &impl MemberRepository,
    id: Uuid,
    context: &ReportReadContext,
) -> Result<MemberResultView> {
    let run = store.member_run(id).await?;
    run.validate_read(context)?;
    Ok(MemberResultView {
        run_id: id,
        evidence_run_id: run.evidence_run_id,
        theme_id: run.theme_id,
        freeze_report_id: run.freeze_report_id,
        evaluation_report_id: run.evaluation_report_id,
        previous_member_run_id: run.previous_member_run_id,
        context: run.context,
        rule_version: run.rule_version,
        rule_hash: run.rule_hash,
        content_hash: run.content_hash.expect("validated sealed hash"),
        frozen_context: run.frozen_context,
        summary: run.summary.expect("validated summary"),
    })
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberCollection {
    Securities,
    Pool,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberPageQuery {
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub input_manifest_id: Uuid,
    pub membership: Option<MemberRole>,
    pub security_id: Option<String>,
    #[serde(default = "default_limit")]
    pub limit: u16,
    pub cursor: Option<String>,
}
fn default_limit() -> u16 {
    20
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MemberCursor {
    run: Uuid,
    hash: String,
    collection: MemberCollection,
    membership: Option<MemberRole>,
    security_id: Option<String>,
    after: String,
}
fn security(value: &str) -> Result<()> {
    crate::domain::source_read::exchange_for_code(value.strip_prefix("TEST.").unwrap_or(value))?;
    Ok(())
}
impl MemberPageQuery {
    pub fn context(&self) -> ReportReadContext {
        ReportReadContext {
            as_of: self.as_of,
            mode: self.mode,
            input_manifest_id: self.input_manifest_id,
        }
    }
    pub fn after(
        &self,
        run: &MemberResultView,
        collection: MemberCollection,
    ) -> Result<Option<String>> {
        if !(1..=20).contains(&self.limit)
            || (collection == MemberCollection::Pool && self.membership.is_some())
        {
            return Err(DomainError::invalid(
                "query",
                "limit 1..20; membership filter applies to securities only",
            )
            .into());
        }
        if let Some(id) = &self.security_id {
            security(id)?;
        }
        self.cursor
            .as_ref()
            .map(|value| {
                if value.len() > 2048 {
                    return Err(DomainError::invalid("cursor", "cursor too long").into());
                }
                let c: MemberCursor = hex::decode(value)
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .ok_or_else(|| DomainError::invalid("cursor", "invalid cursor"))?;
                if c.run != run.run_id
                    || c.hash != run.content_hash
                    || c.collection != collection
                    || c.membership != self.membership
                    || c.security_id != self.security_id
                {
                    return Err(DomainError::new(
                        "context_conflict",
                        "cursor",
                        "cursor belongs to another run, collection or filter",
                    )
                    .into());
                }
                security(&c.after)?;
                Ok(c.after)
            })
            .transpose()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberResultItem {
    pub member: MemberState,
    pub recorded_at: DateTime<Utc>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberPoolItem {
    pub security: FrozenSecurity,
    pub recorded_at: DateTime<Utc>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum MemberItem {
    Member(Box<MemberResultItem>),
    Pool(Box<MemberPoolItem>),
}
#[derive(Serialize, Deserialize)]
pub struct MemberPage {
    pub run_id: Uuid,
    pub content_hash: String,
    pub context: ReportReadContext,
    pub items: Vec<MemberItem>,
    pub next_cursor: Option<String>,
}
impl MemberPage {
    pub fn new(
        run: MemberResultView,
        collection: MemberCollection,
        query: MemberPageQuery,
        mut rows: Vec<(String, MemberItem)>,
    ) -> Result<Self> {
        let more = rows.len() > usize::from(query.limit);
        rows.truncate(usize::from(query.limit));
        let next_cursor = if more {
            rows.last()
                .map(|(id, _)| {
                    serde_json::to_vec(&MemberCursor {
                        run: run.run_id,
                        hash: run.content_hash.clone(),
                        collection,
                        membership: query.membership,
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
            content_hash: run.content_hash,
            context: run.context,
            items: rows.into_iter().map(|(_, item)| item).collect(),
            next_cursor,
        })
    }
}
pub trait MemberQueryRepository: Send + Sync {
    fn member_page(
        &self,
        id: Uuid,
        collection: MemberCollection,
        query: MemberPageQuery,
    ) -> impl Future<Output = Result<MemberPage>> + Send;
}
