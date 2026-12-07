use super::{facts::PgStore, member_runs::StoredFrozenSecurity};
use crate::{
    application::{error::Result, member_queries::*},
    domain::{
        error::DomainError,
        member_state::{MemberRole, MemberState},
        policy::content_hash,
    },
};
use sqlx::Row;
use uuid::Uuid;

impl MemberQueryRepository for PgStore {
    async fn member_page(
        &self,
        id: Uuid,
        collection: MemberCollection,
        query: MemberPageQuery,
    ) -> Result<MemberPage> {
        let run = read_member(self, id, &query.context()).await?;
        let after = query.after(&run, collection)?.unwrap_or_default();
        let membership = query.membership.map(|role| match role {
            MemberRole::Core => "core",
            MemberRole::Responsive => "responsive",
            MemberRole::Candidate => "candidate",
        });
        let mut items = Vec::new();
        match collection {
            MemberCollection::Securities => {
                let rows = sqlx::query(
                    "SELECT security_id,content,content_hash,recorded_at
                     FROM theme_member_result
                     WHERE run_id=$1 AND security_id COLLATE \"C\">$2 COLLATE \"C\"
                       AND ($3::text IS NULL OR security_id=$3)
                       AND ($4::text IS NULL OR membership=$4)
                     ORDER BY security_id COLLATE \"C\" LIMIT $5",
                )
                .bind(id)
                .bind(&after)
                .bind(&query.security_id)
                .bind(membership)
                .bind(i64::from(query.limit) + 1)
                .fetch_all(&self.pool)
                .await?;
                for row in rows {
                    let code: String = row.try_get("security_id")?;
                    let value: serde_json::Value = row.try_get("content")?;
                    if content_hash(&value)? != row.try_get::<String, _>("content_hash")? {
                        return Err(DomainError::new(
                            "invariant_violation",
                            "members",
                            "stored row hash differs",
                        )
                        .into());
                    }
                    let member: MemberState = decode(value)?;
                    if member.security_id != code {
                        return Err(DomainError::new(
                            "invariant_violation",
                            "member",
                            "stored identity differs",
                        )
                        .into());
                    }
                    items.push((
                        code,
                        MemberItem::Member(Box::new(MemberResultItem {
                            member,
                            recorded_at: row.try_get("recorded_at")?,
                        })),
                    ));
                }
            }
            MemberCollection::Pool => {
                if membership.is_some() {
                    return MemberPage::new(run, collection, query, items);
                }
                let val: serde_json::Value = sqlx::query_scalar(
                    "SELECT frozen_securities FROM theme_member_run WHERE id=$1",
                )
                .bind(id)
                .fetch_one(&self.pool)
                .await?;
                let mut pool: Vec<StoredFrozenSecurity> = decode(val)?;
                pool.sort_by(|a, b| a.security_id.cmp(&b.security_id));
                for entry in pool {
                    if entry.security_id <= after {
                        continue;
                    }
                    if let Some(ref filter) = query.security_id
                        && &entry.security_id != filter
                    {
                        continue;
                    }
                    if content_hash(&entry.content)? != entry.content_hash {
                        return Err(DomainError::new(
                            "invariant_violation",
                            "members",
                            "stored row hash differs",
                        )
                        .into());
                    }
                    entry.content.validate()?;
                    if entry.content.security_id != entry.security_id {
                        return Err(DomainError::new(
                            "invariant_violation",
                            "pool",
                            "stored identity differs",
                        )
                        .into());
                    }
                    items.push((
                        entry.security_id,
                        MemberItem::Pool(Box::new(MemberPoolItem {
                            security: entry.content,
                            recorded_at: entry.recorded_at,
                        })),
                    ));
                    if items.len() > usize::from(query.limit) {
                        break;
                    }
                }
            }
        }
        MemberPage::new(run, collection, query, items)
    }
}

fn decode<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    Ok(serde_json::from_value(value)
        .map_err(|_| DomainError::new("invariant_violation", "member", "invalid stored content"))?)
}
