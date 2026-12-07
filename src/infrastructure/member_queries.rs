use super::facts::PgStore;
use crate::{
    application::{error::Result, member_queries::*},
    domain::{
        error::DomainError,
        member_result::FrozenSecurity,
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
        let sql = match collection {
            MemberCollection::Securities => {
                "SELECT security_id,content,content_hash,recorded_at FROM theme_member_result WHERE run_id=$1 AND security_id COLLATE \"C\">$2 COLLATE \"C\" AND ($3::text IS NULL OR security_id=$3) AND ($4::text IS NULL OR membership=$4) ORDER BY security_id COLLATE \"C\" LIMIT $5"
            }
            MemberCollection::Pool => {
                "SELECT security_id,content,content_hash,recorded_at FROM member_frozen_security WHERE run_id=$1 AND security_id COLLATE \"C\">$2 COLLATE \"C\" AND ($3::text IS NULL OR security_id=$3) AND $4::text IS NULL ORDER BY security_id COLLATE \"C\" LIMIT $5"
            }
        };
        let rows = sqlx::query(sql)
            .bind(id)
            .bind(after)
            .bind(&query.security_id)
            .bind(membership)
            .bind(i64::from(query.limit) + 1)
            .fetch_all(&self.pool)
            .await?;
        let mut items = Vec::new();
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
            let item = match collection {
                MemberCollection::Securities => {
                    let member: MemberState = decode(value)?;
                    if member.security_id != code {
                        return Err(DomainError::new(
                            "invariant_violation",
                            "member",
                            "stored identity differs",
                        )
                        .into());
                    }
                    MemberItem::Member(Box::new(MemberResultItem {
                        member,
                        recorded_at: row.try_get("recorded_at")?,
                    }))
                }
                MemberCollection::Pool => {
                    let security: FrozenSecurity = decode(value)?;
                    security.validate()?;
                    if security.security_id != code {
                        return Err(DomainError::new(
                            "invariant_violation",
                            "pool",
                            "stored identity differs",
                        )
                        .into());
                    }
                    MemberItem::Pool(Box::new(MemberPoolItem {
                        security,
                        recorded_at: row.try_get("recorded_at")?,
                    }))
                }
            };
            items.push((code, item));
        }
        MemberPage::new(run, collection, query, items)
    }
}
fn decode<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    Ok(serde_json::from_value(value)
        .map_err(|_| DomainError::new("invariant_violation", "member", "invalid stored content"))?)
}
