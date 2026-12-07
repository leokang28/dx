use super::{daily_report::StoredNewsContext, facts::PgStore};
use crate::{
    application::{
        daily_report::ReportRepository,
        error::{AppError, Result},
        report_queries::*,
    },
    domain::{
        error::DomainError,
        news_result::{ArticleEvidence, StoredCandidate},
    },
};
use sqlx::Row;
use std::collections::BTreeMap;
use uuid::Uuid;

fn decode<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> Result<T> {
    Ok(serde_json::from_value(v).map_err(|_| {
        DomainError::new(
            "invariant_violation",
            "report",
            "invalid stored report projection",
        )
    })?)
}
fn article(r: &sqlx::postgres::PgRow) -> Result<ArticleEvidence> {
    Ok(ArticleEvidence {
        id: r.try_get("id")?,
        input_unit_id: r.try_get("input_unit_id")?,
        member_ordinal: r.try_get::<i32, _>("member_ordinal")? as usize,
        source: r.try_get("source")?,
        public_id: r.try_get("public_id")?,
        source_content_hash: r.try_get("source_content_hash")?,
        published_at: r.try_get("published_at")?,
        first_read_at: r.try_get("first_read_at")?,
        title_only: r.try_get("title_only")?,
        title_excerpt: r.try_get("title_excerpt")?,
        source_url: r.try_get("source_url")?,
    })
}
fn invalid_cursor() -> AppError {
    DomainError::invalid("cursor", "invalid collection cursor").into()
}

impl ReportQueryRepository for PgStore {
    async fn report_page(
        &self,
        id: Uuid,
        collection: ReportCollection,
        query: ReportPageQuery,
    ) -> Result<ReportPage> {
        let report = self.sealed_report(id).await?;
        let after = query.after(&report, &collection)?;
        let limit = i64::from(query.limit) + 1;
        let mut values = Vec::new();
        match collection {
            ReportCollection::News => {
                let after = after
                    .map(|s| s.parse::<i32>().map_err(|_| invalid_cursor()))
                    .transpose()?
                    .unwrap_or(-1);
                let contexts_val: serde_json::Value =
                    sqlx::query_scalar("SELECT news_contexts FROM candidate_report WHERE id=$1")
                        .bind(id)
                        .fetch_one(&self.pool)
                        .await?;
                let ctx_map: BTreeMap<usize, StoredNewsContext> =
                    decode::<Vec<StoredNewsContext>>(contexts_val)?
                        .into_iter()
                        .map(|c| (c.ordinal, c))
                        .collect();
                let rows = sqlx::query(
                    "SELECT c.ordinal,c.event_id,c.expected_members,c.content AS candidate_content,a.*
                     FROM news_event c
                     JOIN article_evidence a ON a.id=c.anchor_evidence_id
                     WHERE c.run_id=$1 AND c.ordinal>$2 AND a.published_at<=$3
                     ORDER BY c.ordinal LIMIT $4",
                )
                .bind(report.news_run_id)
                .bind(after)
                .bind(report.as_of)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?;
                for r in rows {
                    let ordinal = r.try_get::<i32, _>("ordinal")? as usize;
                    let market = ctx_map
                        .get(&ordinal)
                        .ok_or_else(|| {
                            DomainError::new(
                                "invariant_violation",
                                "news_context",
                                "missing report news context",
                            )
                        })?
                        .content
                        .clone();
                    values.push((
                        ordinal.to_string(),
                        ReportItem::News(Box::new(ReportNewsItem {
                            candidate: StoredCandidate {
                                ordinal,
                                event_id: r.try_get("event_id")?,
                                member_count: r.try_get::<i32, _>("expected_members")? as usize,
                                content: decode(r.try_get("candidate_content")?)?,
                                anchor: article(&r)?,
                            },
                            market,
                        })),
                    ));
                }
            }
            ReportCollection::Securities | ReportCollection::Groups => {
                let sql = if collection == ReportCollection::Securities {
                    "SELECT security_id AS key,content FROM daily_security_feature WHERE run_id=$1 AND security_id COLLATE \"C\">$2 ORDER BY security_id COLLATE \"C\" LIMIT $3"
                } else {
                    "SELECT id AS key,content FROM candidate_group WHERE run_id=$1 AND id COLLATE \"C\">$2 ORDER BY id COLLATE \"C\" LIMIT $3"
                };
                let rows = sqlx::query(sql)
                    .bind(report.market_run_id)
                    .bind(after.unwrap_or_default())
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await?;
                for r in rows {
                    let item = if collection == ReportCollection::Securities {
                        ReportItem::Security(Box::new(decode(r.try_get("content")?)?))
                    } else {
                        ReportItem::Group(decode(r.try_get("content")?)?)
                    };
                    values.push((r.try_get("key")?, item));
                }
            }
            ReportCollection::Edges => {
                let (left, right) = after
                    .map(|s| {
                        s.split_once('|')
                            .map(|(a, b)| (a.to_owned(), b.to_owned()))
                            .ok_or_else(invalid_cursor)
                    })
                    .transpose()?
                    .unwrap_or_default();
                let rows = sqlx::query(
                    "SELECT left_security,right_security,content
                     FROM candidate_edge
                     WHERE run_id=$1 AND (left_security COLLATE \"C\",right_security COLLATE \"C\")>($2,$3)
                     ORDER BY left_security COLLATE \"C\",right_security COLLATE \"C\" LIMIT $4",
                )
                .bind(report.market_run_id)
                .bind(left)
                .bind(right)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?;
                for r in rows {
                    values.push((
                        format!(
                            "{}|{}",
                            r.try_get::<String, _>("left_security")?,
                            r.try_get::<String, _>("right_security")?
                        ),
                        ReportItem::Edge(decode(r.try_get("content")?)?),
                    ));
                }
            }
            ReportCollection::Evidence { ordinal } => {
                if ordinal >= report.summary.counts.news_candidates as u32 {
                    return Err(AppError::NotFound);
                }
                let after = after
                    .map(|s| s.parse::<Uuid>().map_err(|_| invalid_cursor()))
                    .transpose()?
                    .unwrap_or(Uuid::nil());
                let rows = sqlx::query(
                    "SELECT a.* FROM news_event e
                     JOIN article_evidence a ON a.id = ANY(e.evidence_ids)
                     WHERE e.run_id=$1 AND e.ordinal=$2 AND a.id>$3 AND a.published_at<=$4
                     ORDER BY a.id LIMIT $5",
                )
                .bind(report.news_run_id)
                .bind(ordinal as i32)
                .bind(after)
                .bind(report.as_of)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?;
                for r in rows {
                    let a = article(&r)?;
                    values.push((a.id.to_string(), ReportItem::Evidence(a)));
                }
            }
        }
        ReportPage::new(&report, collection, query, values)
    }
}
