//! Bounded batch reads bind actual bodies to immutable registration positions.
use crate::{
    application::{
        error::{AppError, Result},
        research_samples::{
            ResearchSample, ResearchSampleBatch, ResearchSampleBatchPlan, ResearchSamplePosition,
        },
    },
    domain::{research_rules::ResearchRules, state_inputs::conflict},
};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

pub(super) fn json(value: &impl Serialize) -> Result<serde_json::Value> {
    serde_json::to_value(value).map_err(|_| conflict("research_encoding").into())
}
pub(super) fn typed<T: DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    serde_json::from_value(value).map_err(|_| conflict("research_encoding").into())
}
pub(super) async fn limits(tx: &mut Transaction<'_, Postgres>) -> Result<()> {
    sqlx::query("SET LOCAL statement_timeout='5s'")
        .execute(&mut **tx)
        .await?;
    sqlx::query("SET LOCAL lock_timeout='3s'")
        .execute(&mut **tx)
        .await?;
    Ok(())
}

#[derive(Serialize)]
pub(super) struct BatchContract {
    pub rules: ResearchRules,
    pub preparation_hash: String,
    pub source_index_hash: String,
    pub plan: ResearchSampleBatchPlan,
    pub positions: Vec<ResearchSamplePosition>,
}
impl BatchContract {
    pub fn validate(&self, batch: &ResearchSampleBatch) -> Result<()> {
        let p = &self.plan;
        if batch.ordinal != p.ordinal
            || batch.preparation_hash != self.preparation_hash
            || batch.source_index_hash != self.source_index_hash
            || batch.content_hash != p.content_hash
            || batch.samples.len() != p.samples
            || self.positions.len() != p.samples
            || p.samples == 0
            || p.samples > self.rules.batch_size
            || p.first_sample != p.ordinal * self.rules.batch_size
            || batch.content_hash != batch.fingerprint(&self.rules)?
        {
            return Err(conflict("research_batch_contract").into());
        }
        for (offset, (sample, position)) in batch.samples.iter().zip(&self.positions).enumerate() {
            if sample.ordinal != p.first_sample + offset
                || sample.candidate.sample_id != position.sample_id
                || sample.source_day_ordinal != position.day
                || sample.content_hash != position.sample_hash
                || sample.content_hash != sample.fingerprint(&self.rules)?
            {
                return Err(conflict("research_batch_sample").into());
            }
        }
        Ok(())
    }
}

pub(super) async fn contract(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    ordinal: usize,
) -> Result<BatchContract> {
    contract_metered(tx, id, ordinal, None).await
}
async fn contract_metered(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    ordinal: usize,
    meter: Option<&super::comparison_read_meter::ComparisonReadMeter>,
) -> Result<BatchContract> {
    if ordinal >= ResearchRules::baseline().maximum_batches {
        return Err(conflict("research_batch_ordinal").into());
    }
    let path = format!(
        "$.preparation.samples[{} to {}]",
        ordinal * 128,
        ordinal * 128 + 127
    );
    let row=sqlx::query("SELECT payload->'rules' AS rules,input_hash,frozen_input#>>'{source,content_hash}' AS source_hash,frozen_input#>'{preparation,batches}'->$2::int AS plan,jsonb_path_query_array(frozen_input,$3::jsonpath) AS positions FROM research_intent WHERE job_id=$1 AND $2<expected_batches")
        .bind(id).bind(ordinal as i32).bind(path).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    let rules: ResearchRules = typed(row.try_get("rules")?)?;
    rules.validate()?;
    let value = BatchContract {
        rules,
        preparation_hash: row.try_get("input_hash")?,
        source_index_hash: row.try_get("source_hash")?,
        plan: typed(row.try_get("plan")?)?,
        positions: typed(row.try_get("positions")?)?,
    };
    if value.plan.ordinal != ordinal || value.positions.len() > 128 {
        return Err(conflict("research_batch_contract").into());
    }
    if let Some(meter) = meter {
        // Canonical metadata is bounded by 128 immutable positions; large sample bodies are preflighted below.
        meter.charge(
            crate::application::comparison_samples::size(&value, meter.allowance()?)?,
            value.positions.len(),
        )?;
    }
    Ok(value)
}

pub(super) async fn read_batch(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    ordinal: usize,
) -> Result<ResearchSampleBatch> {
    read_batch_inner(tx, id, ordinal, None, None).await
}

pub(super) async fn read_batch_bounded(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    ordinal: usize,
    maximum: usize,
) -> Result<ResearchSampleBatch> {
    read_batch_inner(tx, id, ordinal, Some(maximum), None).await
}

pub(super) async fn read_batch_metered(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    ordinal: usize,
    maximum: usize,
    meter: Option<&super::comparison_read_meter::ComparisonReadMeter>,
) -> Result<ResearchSampleBatch> {
    read_batch_inner(tx, id, ordinal, Some(maximum), meter).await
}

async fn read_batch_inner(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    ordinal: usize,
    maximum: Option<usize>,
    meter: Option<&super::comparison_read_meter::ComparisonReadMeter>,
) -> Result<ResearchSampleBatch> {
    let expected = contract_metered(tx, id, ordinal, meter).await?;
    let header=sqlx::query("SELECT preparation_hash,source_index_hash,content_hash,first_sample,sample_count FROM research_batch WHERE job_id=$1 AND ordinal=$2")
        .bind(id).bind(ordinal as i32).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    if header.try_get::<i32, _>("first_sample")? as usize != expected.plan.first_sample
        || header.try_get::<i32, _>("sample_count")? as usize != expected.plan.samples
    {
        return Err(conflict("research_batch_contract").into());
    }
    let sizes=sqlx::query("SELECT ordinal,octet_length(content::text)::bigint AS bytes FROM research_sample WHERE job_id=$1 AND ordinal>=$2 AND ordinal<$3 ORDER BY ordinal LIMIT 129")
        .bind(id).bind(expected.plan.first_sample as i32).bind((expected.plan.first_sample+128) as i32).fetch_all(&mut **tx).await?;
    let mut remaining = expected.rules.maximum_batch_bytes * 2;
    let mut body_bytes = 0usize;
    for row in &sizes {
        let bytes = usize::try_from(row.try_get::<i64, _>("bytes")?)
            .map_err(|_| conflict("research_sample_bytes"))?;
        if bytes > expected.rules.maximum_sample_bytes * 2 {
            return Err(conflict("research_sample_bytes").into());
        }
        remaining = remaining
            .checked_sub(bytes)
            .ok_or_else(|| conflict("research_batch_bytes"))?;
        body_bytes += bytes; // The original batch bound above makes this addition safe.
    }
    if sizes.len() != expected.plan.samples {
        return Err(conflict("research_batch_count").into());
    }
    if let Some(meter) = meter {
        meter.charge(body_bytes, expected.plan.samples)?;
    }
    if let Some(maximum) = maximum {
        // Preflight before fetching JSON bodies. During decoding raw rows and typed
        // samples coexist; charge both, plus the actual contract and header.
        let metadata = crate::application::comparison_samples::size(
            &(
                &expected,
                header.try_get::<String, _>("preparation_hash")?,
                header.try_get::<String, _>("source_index_hash")?,
                header.try_get::<String, _>("content_hash")?,
                header.try_get::<i32, _>("first_sample")?,
                header.try_get::<i32, _>("sample_count")?,
            ),
            maximum,
        )?;
        if body_bytes
            .checked_mul(2)
            .and_then(|n| n.checked_add(metadata))
            .is_none_or(|n| n > maximum)
        {
            return Err(crate::application::history_inputs::capacity(
                "comparison_original_page_workspace",
            )
            .into());
        }
    }
    let rows=sqlx::query("SELECT ordinal,sample_id,source_day,stage,population_member,partition_eligible,content,content_hash FROM research_sample WHERE job_id=$1 AND ordinal>=$2 AND ordinal<$3 ORDER BY ordinal LIMIT 129")
        .bind(id).bind(expected.plan.first_sample as i32).bind((expected.plan.first_sample+128) as i32).fetch_all(&mut **tx).await?;
    let mut samples = Vec::with_capacity(rows.len());
    for row in rows {
        let sample: ResearchSample = typed(row.try_get("content")?)?;
        let stage = sample
            .isolation
            .stage
            .map(|s| json(&s))
            .transpose()?
            .and_then(|v| v.as_str().map(str::to_owned));
        if row.try_get::<i32, _>("ordinal")? as usize != sample.ordinal
            || row.try_get::<String, _>("sample_id")? != sample.candidate.sample_id
            || row.try_get::<i32, _>("source_day")? as usize != sample.source_day_ordinal
            || row.try_get::<Option<String>, _>("stage")? != stage
            || row.try_get::<bool, _>("population_member")? != sample.candidate.population_member
            || row.try_get::<bool, _>("partition_eligible")? != sample.isolation.partition_eligible
            || row.try_get::<String, _>("content_hash")? != sample.content_hash
        {
            return Err(conflict("research_sample_columns").into());
        }
        samples.push(sample);
    }
    let batch = ResearchSampleBatch {
        preparation_hash: header.try_get("preparation_hash")?,
        source_index_hash: header.try_get("source_index_hash")?,
        ordinal,
        samples,
        content_hash: header.try_get("content_hash")?,
    };
    expected.validate(&batch)?;
    Ok(batch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::PgPool;

    // This isolates the physical body preflight. It deliberately does not claim
    // M0-M4 provenance; complete valid publications are covered by integration tests.
    #[sqlx::test(migrations = false)]
    async fn comparison_original_page_workspace_rejects_before_decoding_json_bodies(pool: PgPool) {
        sqlx::raw_sql("CREATE TABLE research_intent(job_id uuid,payload jsonb,input_hash text,frozen_input jsonb,expected_batches int); CREATE TABLE research_batch(job_id uuid,ordinal int,preparation_hash text,source_index_hash text,content_hash text,first_sample int,sample_count int); CREATE TABLE research_sample(job_id uuid,ordinal int,sample_id text,source_day int,stage text,population_member bool,partition_eligible bool,content jsonb,content_hash text);")
            .execute(&pool).await.unwrap();
        let id = Uuid::from_u128(1);
        let root = "a".repeat(64);
        let plan = ResearchSampleBatchPlan {
            ordinal: 0,
            first_sample: 0,
            samples: 1,
            content_hash: root.clone(),
        };
        let position = ResearchSamplePosition {
            sample_id: root.clone(),
            day: 0,
            candidate: 0,
            outcome: 0,
            partition: 0,
            isolation: 0,
            sample_hash: root.clone(),
        };
        let frozen = serde_json::json!({"source":{"content_hash":root},"preparation":{"batches":[plan],"samples":[position]}});
        sqlx::query("INSERT INTO research_intent VALUES($1,$2,$3,$4,1)")
            .bind(id)
            .bind(serde_json::json!({"rules":ResearchRules::baseline()}))
            .bind(&root)
            .bind(frozen)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO research_batch VALUES($1,0,$2,$2,$2,0,1)")
            .bind(id)
            .bind(&root)
            .execute(&pool)
            .await
            .unwrap();
        sqlx::query("INSERT INTO research_sample VALUES($1,0,$2,0,NULL,true,false,$3,$2)")
            .bind(id)
            .bind(&root)
            .bind(serde_json::json!({"deliberately_invalid_typed_sample":"x".repeat(16_000)}))
            .execute(&pool)
            .await
            .unwrap();
        let mut tx = pool.begin().await.unwrap();
        assert_eq!(
            read_batch_bounded(&mut tx, id, 0, 20_000)
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        // With enough workspace the malformed body reaches the original decoder,
        // proving that the lower allowance fails before that body is interpreted.
        assert_eq!(
            read_batch_bounded(&mut tx, id, 0, 100_000)
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        assert_eq!(
            read_batch(&mut tx, id, 0).await.unwrap_err().code(),
            "context_conflict"
        );
        // Independent PG lengths distinguish cumulative source exhaustion from
        // the existing malformed-body error, even when ample workspace remains.
        let metadata = crate::application::comparison_samples::size(
            &contract(&mut tx, id, 0).await.unwrap(),
            100_000,
        )
        .unwrap();
        let raw: i64 = sqlx::query_scalar(
            "SELECT octet_length(content::text)::bigint FROM research_sample WHERE job_id=$1",
        )
        .bind(id)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        let rules = crate::domain::validation_rules::ValidationRules::baseline();
        let charged = metadata + raw as usize;
        for short in [false, true] {
            let meter = super::super::comparison_read_meter::ComparisonReadMeter::new(
                rules.maximum_source_bytes - charged + usize::from(short),
                0,
                0,
                std::time::Instant::now() + std::time::Duration::from_secs(30),
            )
            .unwrap();
            let error = read_batch_metered(&mut tx, id, 0, 100_000, Some(&meter))
                .await
                .unwrap_err();
            assert_eq!(
                error.code(),
                if short {
                    "capacity_exceeded"
                } else {
                    "context_conflict"
                }
            );
            if !short {
                assert_eq!(meter.totals().unwrap(), (rules.maximum_source_bytes, 2));
            }
        }
        tx.rollback().await.unwrap();
    }
}
