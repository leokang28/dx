//! Bounded immutable publication directories, separate from complete body restoration.
use super::{
    comparison_read_meter::ComparisonReadMeter, comparison_statistics_reads::context_bodies,
    facts::PgStore, research_batch_reads::limits,
};
use crate::{
    application::{
        comparison_queries::*,
        comparison_runs::{ComparisonRegistration, ComparisonRepository},
        comparison_samples::size,
        error::{AppError, Result},
        history_inputs::capacity,
    },
    domain::{comparison_rules::ComparisonRules, episode_contract::digest, state_inputs::conflict},
};
use chrono::{DateTime, Utc};
use sqlx::{Postgres, Row, Transaction};
use std::{sync::Arc, time::Duration};

// Keep payloads in PostgreSQL. The directory only transfers bounded publication metadata.
const INVENTORY: &str = r#"
WITH publications AS (
 SELECT job_id,ordinal,generation,owner_token,committed_at,header_hash,content_hash,content
 FROM comparison_statistics_batch WHERE job_id=$1
 UNION ALL
 SELECT job_id,ordinal,generation,owner_token,committed_at,header_hash,content_hash,content
 FROM comparison_model WHERE job_id=$1
 UNION ALL
 SELECT job_id,ordinal,generation,owner_token,committed_at,header_hash,content_hash,content
 FROM comparison_prediction_batch WHERE job_id=$1
 UNION ALL
 SELECT job_id,ordinal,generation,owner_token,committed_at,header_hash,content_hash,content
 FROM comparison_result WHERE job_id=$1
)
SELECT p.ordinal,p.generation,p.owner_token,p.committed_at,p.header_hash,p.content_hash,
 u.generation AS receipt_generation,u.committed_at AS receipt_at,
 a.owner_token AS attempt_owner,a.started_at,a.ended_at,
 (p.content->'unit'=i.header#>ARRAY['plan','units',p.ordinal::text]
  AND p.content->>'content_hash'=p.content_hash
  AND p.content->>'header_hash'=p.header_hash
  AND p.content->>'job_id'=p.job_id::text) AS coordinates_match
FROM publications p JOIN comparison_intent i ON i.job_id=p.job_id
LEFT JOIN m1_committed_unit u ON u.job_id=p.job_id AND u.ordinal=p.ordinal
LEFT JOIN m1_attempt a ON a.job_id=p.job_id AND a.generation=p.generation
ORDER BY p.ordinal LIMIT 777
"#;

impl ComparisonQueryRepository for PgStore {
    async fn comparison_view(&self, request: &ComparisonViewRequest) -> Result<ComparisonView> {
        request.validate()?;
        tokio::time::timeout(Duration::from_secs(300), read(self, request))
            .await
            .map_err(|_| AppError::WorkTimeout)?
    }
    async fn comparison_fixed_view(
        &self,
        context: &ComparisonReadContext,
    ) -> Result<ComparisonView> {
        let view = self.comparison_view(&context.request()?).await?;
        if view.context != *context {
            return Err(conflict("comparison_fixed_context").into());
        }
        Ok(view)
    }
    async fn comparison_fixed_origin(
        &self,
        context: &ComparisonReadContext,
    ) -> Result<ComparisonReadOrigin> {
        let request = context.request()?;
        tokio::time::timeout(
            Duration::from_secs(300),
            Box::pin(async {
                let (reg, units) = read_parts(self, &request).await?;
                let origin = if let Some(meter) = &self.comparison_read_meter {
                    ComparisonReadOrigin::new_reserved(
                        reg,
                        request.read_as_of,
                        units,
                        meter.reserved(),
                    )?
                } else {
                    ComparisonReadOrigin::new(reg, request.read_as_of, units)?
                };
                if origin.view().context != *context {
                    return Err(conflict("comparison_fixed_context").into());
                }
                Ok(origin)
            }),
        )
        .await
        .map_err(|_| AppError::WorkTimeout)?
    }
}

async fn read(store: &PgStore, request: &ComparisonViewRequest) -> Result<ComparisonView> {
    let (reg, units) = read_parts(store, request).await?;
    ComparisonView::from_registration(reg, request.read_as_of, units)
}

async fn read_parts(
    store: &PgStore,
    request: &ComparisonViewRequest,
) -> Result<(ComparisonRegistration, Vec<ComparisonUnitIndex>)> {
    // Releases its connection before the inventory snapshot; single-connection readers work.
    let reg = store.comparison_registration(request.job_id).await?;
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    limits(&mut tx).await?;
    let units = indices_in(&mut tx, &reg, request, store.comparison_read_meter.as_ref()).await?;
    tx.commit().await?;
    Ok((reg, units))
}

pub(super) async fn indices_in(
    tx: &mut Transaction<'_, Postgres>,
    reg: &ComparisonRegistration,
    request: &ComparisonViewRequest,
    meter: Option<&Arc<ComparisonReadMeter>>,
) -> Result<Vec<ComparisonUnitIndex>> {
    request.validate()?;
    if request.job_id != reg.job_id() {
        return Err(conflict("comparison_read_context").into());
    }
    if reg.registered_at() > request.read_as_of {
        return Err(conflict("comparison_read_clock").into());
    }
    let maximum = ComparisonRules::baseline().maximum_frozen_bytes;
    let maximum = if let Some(meter) = meter {
        maximum.min(meter.allowance()?)
    } else {
        maximum
    };
    let bodies = size(&(reg.request(), reg.header()), maximum)?;
    let held = size(reg, maximum)?;
    if bodies
        .checked_mul(2)
        .and_then(|n| n.checked_add(held))
        .and_then(|n| n.checked_add(2 * 1024 * 1024))
        .is_none_or(|n| n > maximum)
    {
        return Err(capacity("comparison_view_workspace").into());
    }
    let encode = |v| serde_json::to_string(v).map_err(|_| conflict("comparison_view_encoding"));
    let payload = encode(reg.request())?;
    let header =
        serde_json::to_string(reg.header()).map_err(|_| conflict("comparison_view_encoding"))?;
    context_bodies(tx, reg, &payload, &header).await?;
    drop(payload);
    drop(header);
    let (checkpoint, generation, now): (i32, i64, DateTime<Utc>) =
        sqlx::query_as("SELECT checkpoint,generation,clock_timestamp() FROM m1_job WHERE id=$1")
            .bind(reg.job_id())
            .fetch_one(&mut **tx)
            .await?;
    if reg.registered_at() > now {
        return Err(conflict("comparison_view_registration_clock").into());
    }
    let rows = sqlx::query(INVENTORY)
        .bind(reg.job_id())
        .fetch_all(&mut **tx)
        .await?;
    if checkpoint < 0
        || rows.len() != checkpoint as usize
        || rows.len() > reg.header().plan().units().len()
    {
        return Err(conflict("comparison_view_inventory").into());
    }
    if let Some(meter) = meter {
        meter.charge(0, rows.len())?;
    }
    let mut previous = reg.registered_at();
    let mut visible = Vec::new();
    for (ordinal, row) in rows.iter().enumerate() {
        let committed: DateTime<Utc> = row.try_get("committed_at")?;
        let receipt: DateTime<Utc> = row
            .try_get::<Option<DateTime<Utc>>, _>("receipt_at")?
            .ok_or_else(|| conflict("comparison_view_receipt"))?;
        let started: Option<DateTime<Utc>> = row.try_get("started_at")?;
        let ended: Option<DateTime<Utc>> = row.try_get("ended_at")?;
        let actual_generation: i64 = row.try_get("generation")?;
        let root: String = row.try_get("content_hash")?;
        if row.try_get::<i32, _>("ordinal")? as usize != ordinal
            || actual_generation <= 0
            || actual_generation > generation
            || row.try_get::<Option<i64>, _>("receipt_generation")? != Some(actual_generation)
            || row.try_get::<Option<uuid::Uuid>, _>("attempt_owner")?
                != Some(row.try_get("owner_token")?)
            || row.try_get::<String, _>("header_hash")? != reg.header().content_hash()
            || row.try_get::<Option<bool>, _>("coordinates_match")? != Some(true)
            || !digest(&root)
            || started.is_none_or(|at| at < reg.registered_at() || at > committed)
            || ended.is_some_and(|at| at < receipt || at > now)
            || committed < previous
            || committed > receipt
            || receipt > now
        {
            return Err(conflict("comparison_view_publication").into());
        }
        previous = receipt;
        if receipt <= request.read_as_of {
            visible.push(ComparisonUnitIndex {
                unit: reg.header().plan().units()[ordinal].clone(),
                available_at: committed.max(receipt),
                content_hash: root,
            });
        }
    }
    // Train is shared by the first actual publication, including empty B0.
    if let Some(first) = rows.first() {
        let train = sqlx::query("SELECT ordinal,header_hash,content_hash,generation,owner_token,committed_at FROM comparison_training WHERE job_id=$1")
            .bind(reg.job_id()).fetch_optional(&mut **tx).await?
            .ok_or_else(|| conflict("comparison_view_training"))?;
        if train.try_get::<i32, _>("ordinal")? != 0
            || train.try_get::<String, _>("header_hash")? != reg.header().content_hash()
            || !digest(&train.try_get::<String, _>("content_hash")?)
            || train.try_get::<i64, _>("generation")? != first.try_get::<i64, _>("generation")?
            || train.try_get::<uuid::Uuid, _>("owner_token")?
                != first.try_get::<uuid::Uuid, _>("owner_token")?
            || train.try_get::<DateTime<Utc>, _>("committed_at")?
                < first.try_get::<DateTime<Utc>, _>("started_at")?
            || train.try_get::<DateTime<Utc>, _>("committed_at")?
                > first.try_get::<DateTime<Utc>, _>("committed_at")?
        {
            return Err(conflict("comparison_view_training").into());
        }
    }
    let selected = request.through_units.unwrap_or(visible.len());
    if selected > visible.len() {
        return Err(conflict("comparison_view_prefix").into());
    }
    visible.truncate(selected);
    drop(rows);
    Ok(visible)
}
