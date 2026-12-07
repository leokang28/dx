use super::facts::PgStore;
use crate::{
    application::{error::Result, theme_queries::*},
    domain::{error::DomainError, theme_result::*},
};
use sqlx::Row;
use uuid::Uuid;
fn decode<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    Ok(serde_json::from_value(value).map_err(|_| {
        DomainError::new(
            "invariant_violation",
            "theme_page",
            "invalid stored evidence",
        )
    })?)
}
impl ThemeQueryRepository for PgStore {
    async fn theme_page(
        &self,
        id: Uuid,
        collection: ThemeCollection,
        query: ThemePageQuery,
    ) -> Result<ThemePage> {
        let run = read_theme(self, id, &query.context()).await?;
        let after = query.after(&run, &collection)?.unwrap_or_default();
        let limit = i64::from(query.limit) + 1;
        let mut items = Vec::new();
        match collection {
            ThemeCollection::Observations => {
                let rows=sqlx::query("SELECT id,theme_id,content,recorded_at FROM theme_observation WHERE run_id=$1 AND id>$2 AND ($3::text IS NULL OR theme_id=$3) ORDER BY id LIMIT $4")
                    .bind(id).bind(after).bind(&query.theme_id).bind(limit).fetch_all(&self.pool).await?;
                for row in rows {
                    let observation = ThemeObservationRow {
                        id: row.try_get("id")?,
                        theme_id: row.try_get("theme_id")?,
                        content: decode(row.try_get("content")?)?,
                    };
                    observation.validate()?;
                    items.push((
                        observation.id.clone(),
                        ThemeItem::Observation(Box::new(ThemeObservationItem {
                            observation,
                            recorded_at: row.try_get("recorded_at")?,
                        })),
                    ));
                }
            }
            ThemeCollection::Links => {
                let rows=sqlx::query("SELECT l.id,l.observation_id,l.theme_id,l.content,l.recorded_at,o.content AS source_content,o.recorded_at AS source_recorded_at FROM theme_link l JOIN theme_observation o ON o.run_id=l.run_id AND o.id=l.observation_id WHERE l.run_id=$1 AND l.id>$2 AND ($3::text IS NULL OR l.theme_id=$3) AND ($4::text IS NULL OR l.security_id=$4) ORDER BY l.id LIMIT $5")
                    .bind(id).bind(after).bind(&query.theme_id).bind(&query.security_id).bind(limit).fetch_all(&self.pool).await?;
                for row in rows {
                    let link = ThemeLinkRow {
                        id: row.try_get("id")?,
                        observation_id: row.try_get("observation_id")?,
                        theme_id: row.try_get("theme_id")?,
                        evidence: decode(row.try_get("content")?)?,
                    };
                    let observation = ThemeObservationRow {
                        id: link.observation_id.clone(),
                        theme_id: link.theme_id.clone(),
                        content: decode(row.try_get("source_content")?)?,
                    };
                    link.validate_observation(&observation)?;
                    link.evidence
                        .validate_context(run.report_id, run.dataset_id)?;
                    if !link
                        .evidence
                        .visible_at(run.context.as_of, run.context.mode)?
                    {
                        return Err(DomainError::new(
                            "invariant_violation",
                            "evidence",
                            "stored link is outside frozen context",
                        )
                        .into());
                    }
                    items.push((
                        link.id.clone(),
                        ThemeItem::Link(Box::new(ThemeLinkItem {
                            link,
                            recorded_at: row.try_get("recorded_at")?,
                            source: ThemeObservationItem {
                                observation,
                                recorded_at: row.try_get("source_recorded_at")?,
                            },
                        })),
                    ));
                }
            }
        }
        ThemePage::new(run, collection, query, items)
    }
}
