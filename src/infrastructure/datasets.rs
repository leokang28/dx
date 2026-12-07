use crate::{
    application::{
        datasets::*,
        error::{AppError, Result},
    },
    domain::{
        error::DomainError,
        policy::{Frozen, content_hash},
        record::Provenance,
    },
    infrastructure::facts::PgStore,
};
use serde::Serialize;
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeSet;
use uuid::Uuid;

pub(crate) async fn freeze<T: Serialize>(
    tx: &mut Transaction<'_, Postgres>,
    kind: &str,
    policy: &Frozen<T>,
) -> Result<()> {
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT policies->$1->>'hash' FROM dataset_manifest
         WHERE policies->$1->>'version' = $2 LIMIT 1",
    )
    .bind(kind)
    .bind(&policy.version)
    .fetch_optional(&mut **tx)
    .await?
    .flatten();
    if let Some(hash) = existing
        && hash != policy.hash
    {
        return Err(DomainError::new(
            "context_conflict",
            "policy.version",
            "existing policy version has different content",
        )
        .into());
    }
    Ok(())
}

impl DatasetRepository for PgStore {
    async fn seal(&self, request: SealRequest) -> Result<Dataset> {
        request.policies.validate()?;
        if (request.provenance == Provenance::Synthetic) != self.allow_synthetic {
            return Err(DomainError::invalid(
                "provenance",
                "dataset provenance does not match store mode",
            )
            .into());
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;
        let sources: Vec<String> = request
            .policies
            .selection
            .content
            .parser_versions
            .keys()
            .cloned()
            .collect();
        let parsers =
            serde_json::to_value(&request.policies.selection.content.parser_versions).unwrap();
        let provenance = if self.allow_synthetic {
            "synthetic"
        } else {
            "source"
        };
        let missing: bool = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM fact_version s
                WHERE s.source = ANY($1) AND s.provenance_kind = $2
                  AND NOT EXISTS (
                      SELECT 1 FROM fact_version r
                      WHERE r.source_version_id = s.source_version_id
                        AND r.parser_version = ($3::jsonb->>s.source)
                  )
            )",
        )
        .bind(&sources)
        .bind(provenance)
        .bind(&parsers)
        .fetch_one(&mut *tx)
        .await?;
        if missing {
            return Err(DomainError::new(
                "incomplete_version_chain",
                "parser_version",
                "captured source versions are missing selected parser interpretations",
            )
            .into());
        }
        let rows = sqlx::query(
            "SELECT id, content_hash, octet_length(normalized_evidence::text) AS bytes,
                    fact_kind, normalized_evidence
             FROM fact_version
             WHERE source = ANY($1) AND provenance_kind = $2
               AND parser_version = ($3::jsonb->>source)
             ORDER BY id LIMIT 10001",
        )
        .bind(&sources)
        .bind(provenance)
        .bind(&parsers)
        .fetch_all(&mut *tx)
        .await?;
        let mut members = Vec::new();
        let mut bytes = 0_i64;
        let mut calendar_ids = BTreeSet::new();
        let mut relation_evidence_refs = Vec::new();
        for row in rows {
            let id: Uuid = row.try_get("id")?;
            let hash: String = row.try_get("content_hash")?;
            let kind: String = row.try_get("fact_kind")?;
            if kind == "calendar" {
                calendar_ids.insert(id);
            } else if kind == "security_relation" {
                let ev: serde_json::Value = row.try_get("normalized_evidence")?;
                if let Some(ev_id) = ev
                    .pointer("/fact/evidence_revision_id")
                    .and_then(|v| v.as_str())
                    .and_then(|s| Uuid::parse_str(s).ok())
                {
                    relation_evidence_refs.push(ev_id);
                }
            }
            members.push((id, hash));
            bytes += i64::from(row.try_get::<i32, _>("bytes")?);
        }
        if members.len() > 10000 || bytes > 32 * 1024 * 1024 {
            return Err(DomainError::new(
                "capacity_exceeded",
                "dataset",
                "M0 supports <=10000 revisions and <=32 MiB normalized evidence per manifest",
            )
            .into());
        }
        let ids: BTreeSet<Uuid> = members.iter().map(|(id, _)| *id).collect();
        if relation_evidence_refs
            .iter()
            .any(|ev_id| !ids.contains(ev_id))
        {
            return Err(DomainError::new(
                "incomplete_version_chain",
                "evidence_revision_id",
                "relation evidence is outside frozen membership",
            )
            .into());
        }
        if request
            .expected_members
            .as_ref()
            .is_some_and(|expected| expected != &ids)
        {
            return Err(DomainError::new(
                "incomplete_version_chain",
                "expected_members",
                "membership must include all captured versions within scope",
            )
            .into());
        }
        if request.policies.calendar.content.revision_ids != calendar_ids {
            return Err(DomainError::new(
                "incomplete_version_chain",
                "calendar",
                "calendar policy must include all captured calendar revisions in scope",
            )
            .into());
        }
        if !request
            .policies
            .calendar
            .content
            .revision_ids
            .is_subset(&ids)
        {
            return Err(DomainError::new(
                "context_conflict",
                "calendar",
                "calendar references outside captured membership",
            )
            .into());
        }
        let batch_ids: Vec<Uuid> = sqlx::query_scalar(
            "SELECT id FROM ingestion_batch WHERE source = ANY($1) ORDER BY id LIMIT 10001",
        )
        .bind(&sources)
        .fetch_all(&mut *tx)
        .await?;
        if batch_ids.len() > 10000 {
            return Err(DomainError::new(
                "capacity_exceeded",
                "batches",
                "M0 supports <=10000 batch audit references",
            )
            .into());
        }
        let scope = serde_json::json!({
            "sources": sources,
            "provenance": provenance,
            "membership_rule": "all_committed_versions_for_selected_parsers",
            "capture_complete": true,
            "source_completeness": "not_implied"
        });
        let hash = content_hash(&(&request.policies, &scope, &members, &batch_ids))?;
        freeze(&mut tx, "availability", &request.policies.availability).await?;
        freeze(&mut tx, "selection", &request.policies.selection).await?;
        freeze(&mut tx, "calendar", &request.policies.calendar).await?;
        freeze(&mut tx, "universe", &request.policies.universe).await?;
        if let Some(q) = &request.policies.quality {
            freeze(&mut tx, "quality", q).await?;
        }
        let id = Uuid::new_v4();
        let member_vec: Vec<Uuid> = ids.iter().copied().collect();
        sqlx::query(
            "INSERT INTO dataset_manifest(
                id,provenance_kind,policies,capture_scope,member_ids,batch_ids,content_hash,sealed
             ) VALUES($1,$2,$3,$4,$5,$6,$7,true)",
        )
        .bind(id)
        .bind(provenance)
        .bind(serde_json::to_value(&request.policies).unwrap())
        .bind(&scope)
        .bind(&member_vec)
        .bind(&batch_ids)
        .bind(&hash)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(Dataset {
            id,
            content_hash: hash,
            member_count: ids.len() as u32,
            policies: request.policies,
            capture_scope: scope,
        })
    }
    async fn dataset(&self, id: Uuid) -> Result<Dataset> {
        let row = sqlx::query(
            "SELECT content_hash,policies,capture_scope,cardinality(member_ids)::int AS member_count
             FROM dataset_manifest WHERE id=$1 AND sealed",
        )
        .bind(id)
        .fetch_optional(&self.pool)
        .await?
        .ok_or(AppError::NotFound)?;
        Ok(Dataset {
            id,
            content_hash: row.try_get("content_hash")?,
            member_count: row.try_get::<i32, _>("member_count")? as u32,
            policies: serde_json::from_value(row.try_get("policies")?).map_err(|_| {
                DomainError::new(
                    "invariant_violation",
                    "policies",
                    "invalid persisted policy",
                )
            })?,
            capture_scope: row.try_get("capture_scope")?,
        })
    }
}
