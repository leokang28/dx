use crate::{
    application::{
        error::Result,
        ingestion::{FactRepository, StoredFact},
    },
    domain::{
        error::DomainError,
        policy::{content_hash, raw_hash},
        record::{NormalizedRecord, Operation, Provenance},
    },
};
use sqlx::{PgPool, Postgres, Row, Transaction};
use uuid::Uuid;

#[derive(Clone)]
pub struct PgStore {
    pub(crate) pool: PgPool,
    pub(crate) allow_synthetic: bool,
    pub(super) comparison_read_meter:
        Option<std::sync::Arc<super::comparison_read_meter::ComparisonReadMeter>>,
}
impl PgStore {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            allow_synthetic: false,
            comparison_read_meter: None,
        }
    }
    pub fn for_fixtures(pool: PgPool) -> Self {
        Self {
            pool,
            allow_synthetic: true,
            comparison_read_meter: None,
        }
    }
    pub(crate) fn validate_provenance(&self, record: &NormalizedRecord) -> Result<()> {
        if record.provenance_kind == Provenance::Synthetic && !self.allow_synthetic {
            return Err(DomainError::invalid(
                "provenance_kind",
                "synthetic input requires explicit fixture mode",
            )
            .into());
        }
        if record.provenance_kind == Provenance::Source && self.allow_synthetic {
            return Err(DomainError::invalid(
                "provenance_kind",
                "fixture mode cannot accept real source records",
            )
            .into());
        }
        Ok(())
    }
}

impl FactRepository for PgStore {
    async fn persist(&self, record: NormalizedRecord) -> Result<StoredFact> {
        self.validate_provenance(&record)?;
        let mut tx = self.pool.begin().await?;
        let result = persist_common(&mut tx, record).await?;
        tx.commit().await?;
        Ok(result)
    }
}

pub(crate) async fn persist_common(
    tx: &mut Transaction<'_, Postgres>,
    mut record: NormalizedRecord,
) -> Result<StoredFact> {
    record.validate()?;
    if record.provenance_kind == Provenance::Source {
        record.times.ingested_at = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(&mut **tx)
            .await?;
    }
    let raw_id = Uuid::new_v4();
    let raw_digest = raw_hash(record.raw_payload.text.as_bytes());
    let provenance = match record.provenance_kind {
        Provenance::Source => "source",
        Provenance::Synthetic => "synthetic",
    };
    sqlx::query("INSERT INTO source_fact_version (id,source,fact_kind,logical_fact_id,source_revision_key,raw_media_type,raw_payload,raw_hash,ingested_at,provenance_kind) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10) ON CONFLICT (source,fact_kind,logical_fact_id,source_revision_key) DO NOTHING")
        .bind(raw_id).bind(&record.source).bind(record.fact.kind().as_str()).bind(&record.logical_fact_id).bind(&record.source_revision_key)
        .bind(&record.raw_payload.media_type).bind(&record.raw_payload.text).bind(&raw_digest).bind(record.times.ingested_at).bind(provenance).execute(&mut **tx).await?;
    let source = sqlx::query("SELECT id,raw_hash,raw_media_type,ingested_at,provenance_kind FROM source_fact_version WHERE source=$1 AND fact_kind=$2 AND logical_fact_id=$3 AND source_revision_key=$4")
        .bind(&record.source).bind(record.fact.kind().as_str()).bind(&record.logical_fact_id).bind(&record.source_revision_key).fetch_one(&mut **tx).await?;
    if source.try_get::<String, _>("raw_hash")? != raw_digest
        || source.try_get::<String, _>("raw_media_type")? != record.raw_payload.media_type
        || source.try_get::<String, _>("provenance_kind")? != provenance
    {
        return Err(DomainError::new(
            "revision_conflict",
            "raw_payload",
            "same source revision has different evidence",
        )
        .into());
    }
    let source_id: Uuid = source.try_get("id")?;
    record.times.ingested_at = source.try_get("ingested_at")?;
    if record.validity_from_capture
        && let crate::domain::record::Payload::Security(v) = &mut record.fact
    {
        v.validity.valid_from = record.times.ingested_at;
    }
    let digest = content_hash(&record)?;
    let id = Uuid::new_v4();
    let serialized = serde_json::to_value(&record)
        .map_err(|_| DomainError::invalid("record", "serialization failed"))?;
    let inserted = sqlx::query("INSERT INTO fact_revision (id,source_version_id,parser_version,content_hash,source_order,source_order_evidence,operation,retraction_reason,version_published_at,publication_trusted,version_first_seen_at,first_seen_trusted,normalized_evidence) VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13) ON CONFLICT (source_version_id,parser_version) DO NOTHING")
        .bind(id).bind(source_id).bind(&record.parser_version).bind(&digest).bind(record.source_order).bind(&record.source_order_evidence)
        .bind(match record.operation { Operation::Upsert=>"upsert",Operation::Retract=>"retract" }).bind(&record.retraction_reason)
        .bind(record.times.version_published_at.at()).bind(record.times.version_published_at.trusted().is_some())
        .bind(record.times.version_first_seen_at.at()).bind(record.times.version_first_seen_at.trusted().is_some())
        .bind(serialized).execute(&mut **tx).await?.rows_affected() == 1;
    let revision = sqlx::query("SELECT id,content_hash FROM fact_revision WHERE source_version_id=$1 AND parser_version=$2")
        .bind(source_id).bind(&record.parser_version).fetch_one(&mut **tx).await?;
    if revision.try_get::<String, _>("content_hash")? != digest {
        return Err(DomainError::new(
            "revision_conflict",
            "parser_version",
            "same parser produced a different interpretation",
        )
        .into());
    }
    if inserted {
        super::payloads::persist(tx, id, &record).await?;
    }
    Ok(StoredFact {
        revision_id: revision.try_get("id")?,
        duplicate: !inserted,
    })
}
