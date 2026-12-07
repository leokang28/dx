use super::facts::PgStore;
use crate::{
    application::{
        direct_inputs::*,
        error::{AppError, Result},
    },
    domain::{direct_inputs::*, error::DomainError, policy::content_hash},
};
use sqlx::{Postgres, Row, Transaction};
use uuid::Uuid;

fn conflict(field: &str) -> AppError {
    DomainError::new("context_conflict", field, "immutable input context differs").into()
}
fn encode<T: serde::Serialize + ?Sized>(v: &T) -> Result<serde_json::Value> {
    serde_json::to_value(v)
        .map_err(|_| DomainError::invalid("input", "cannot serialize input").into())
}
fn decode<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> Result<T> {
    serde_json::from_value(v).map_err(|_| {
        DomainError::new("invariant_violation", "input", "invalid stored input").into()
    })
}
fn manifest_row(row: sqlx::postgres::PgRow) -> Result<Manifest> {
    Ok(Manifest {
        id: row.try_get("id")?,
        plan: decode(row.try_get("plan")?)?,
        sealed: row.try_get("sealed")?,
        content_hash: row.try_get("content_hash")?,
        sealed_at: row.try_get("sealed_at")?,
    })
}
async fn lock_manifest(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<Manifest> {
    manifest_row(
        sqlx::query("SELECT * FROM direct_input_manifest WHERE id=$1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(AppError::NotFound)?,
    )
}

async fn unit_members(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<Vec<InputMember>> {
    let rows=sqlx::query("SELECT m.ordinal,m.source_key,m.source_content_hash,m.accepted,r.error_code,r.field,r.reason FROM direct_input_member m LEFT JOIN direct_input_rejection r USING(unit_id,ordinal) WHERE m.unit_id=$1 ORDER BY m.ordinal LIMIT 100001").bind(id).fetch_all(&mut **tx).await?;
    let mut members = Vec::with_capacity(rows.len());
    for (index, row) in rows.into_iter().enumerate() {
        if row.try_get::<i32, _>("ordinal")? != index as i32 {
            return Err(DomainError::new(
                "incomplete_input",
                "members",
                "non-contiguous input members",
            )
            .into());
        }
        let rejection = if row.try_get::<bool, _>("accepted")? {
            None
        } else {
            Some(DomainError {
                code: row
                    .try_get::<Option<String>, _>("error_code")?
                    .ok_or_else(|| {
                        DomainError::new("incomplete_input", "rejection", "missing rejection")
                    })?,
                field: row.try_get("field")?,
                reason: row.try_get("reason")?,
            })
        };
        members.push(InputMember {
            key: decode(row.try_get("source_key")?)?,
            source_content_hash: row.try_get("source_content_hash")?,
            rejection,
        });
    }
    Ok(members)
}
fn unit_hash(capture: &CapturedUnit) -> Result<String> {
    let pages = capture
        .members
        .chunks(1024)
        .map(|page| content_hash(&page))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(content_hash(&(&capture.metadata, pages))?)
}

impl DirectInputRepository for PgStore {
    async fn create_manifest(&self, intent: &str, plan: &InputPlan) -> Result<Manifest> {
        plan.validate()?;
        if intent.is_empty() || intent.len() > 128 || !intent.bytes().all(|c| c.is_ascii_graphic())
        {
            return Err(
                DomainError::invalid("intent", "bounded explicit intent key required").into(),
            );
        }
        let hash = content_hash(plan)?;
        let id = Uuid::new_v4();
        let mut tx = self.pool.begin().await?;
        let inserted=sqlx::query("INSERT INTO direct_input_manifest(id,intent_key,request_hash,plan,expected_units) VALUES($1,$2,$3,$4,$5) ON CONFLICT(intent_key) DO NOTHING").bind(id).bind(intent).bind(&hash).bind(encode(plan)?).bind(plan.units.len() as i32).execute(&mut *tx).await?.rows_affected()==1;
        let row = sqlx::query("SELECT * FROM direct_input_manifest WHERE intent_key=$1 FOR UPDATE")
            .bind(intent)
            .fetch_one(&mut *tx)
            .await?;
        if row.try_get::<String, _>("request_hash")? != hash {
            return Err(conflict("intent"));
        }
        let manifest = manifest_row(row)?;
        if inserted {
            let mut query = sqlx::QueryBuilder::<Postgres>::new(
                "INSERT INTO direct_input_slot(manifest_id,ordinal,scope) ",
            );
            let scopes = plan.units.iter().map(encode).collect::<Result<Vec<_>>>()?;
            query.push_values(scopes.into_iter().enumerate(), |mut b, (i, scope)| {
                b.push_bind(id).push_bind(i as i32).push_bind(scope);
            });
            query.build().execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(manifest)
    }
    async fn manifest(&self, id: Uuid) -> Result<Manifest> {
        manifest_row(
            sqlx::query("SELECT * FROM direct_input_manifest WHERE id=$1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?
                .ok_or(AppError::NotFound)?,
        )
    }
    async fn start_unit(&self, id: Uuid, ordinal: usize, capture: &CapturedUnit) -> Result<Uuid> {
        capture.validate()?;
        let mut tx = self.pool.begin().await?;
        let manifest = lock_manifest(&mut tx, id).await?;
        if manifest.sealed || manifest.plan.units.get(ordinal) != Some(&capture.metadata.scope) {
            return Err(conflict("unit_scope"));
        }
        if manifest.plan.mode == crate::domain::time::Mode::StrictLive
            && capture.metadata.first_read_at > manifest.plan.as_of
        {
            return Err(DomainError::new(
                "capability_missing",
                "as_of",
                "source was first read after strict cutoff",
            )
            .into());
        }
        let unit = Uuid::new_v4();
        let m = &capture.metadata;
        sqlx::query("INSERT INTO direct_input_unit(id,manifest_id,ordinal,metadata,scanned,accepted,rejected) VALUES($1,$2,$3,$4,$5,$6,$7)").bind(unit).bind(id).bind(ordinal as i32).bind(encode(m)?).bind(m.scanned as i32).bind(m.accepted as i32).bind(m.rejected as i32).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(unit)
    }
    async fn stage_page(&self, id: Uuid, index: usize, members: &[InputMember]) -> Result<()> {
        if index >= 98 || members.is_empty() || members.len() > 1024 {
            return Err(DomainError::invalid("page", "invalid reference page").into());
        }
        let hash = content_hash(&members)?;
        let mut tx = self.pool.begin().await?;
        let parent: Uuid =
            sqlx::query_scalar("SELECT manifest_id FROM direct_input_unit WHERE id=$1")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(AppError::NotFound)?;
        let manifest = lock_manifest(&mut tx, parent).await?;
        let row =
            sqlx::query("SELECT metadata,state FROM direct_input_unit WHERE id=$1 FOR UPDATE")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        let metadata: UnitMetadata = decode(row.try_get("metadata")?)?;
        for member in members {
            member.validate(&metadata.scope)?;
        }
        if let Some(stored) = sqlx::query_scalar::<_, String>(
            "SELECT content_hash FROM direct_input_page WHERE unit_id=$1 AND page_index=$2",
        )
        .bind(id)
        .bind(index as i32)
        .fetch_optional(&mut *tx)
        .await?
        {
            if stored != hash {
                return Err(conflict("page"));
            }
            tx.commit().await?;
            return Ok(());
        }
        if manifest.sealed
            || row.try_get::<String, _>("state")? != "staged"
            || members.len() != metadata.scanned.saturating_sub(index * 1024).min(1024)
        {
            return Err(conflict("page"));
        }
        sqlx::query("INSERT INTO direct_input_page(unit_id,page_index,member_count,content_hash) VALUES($1,$2,$3,$4)").bind(id).bind(index as i32).bind(members.len() as i32).bind(hash).execute(&mut *tx).await?;
        let values = members
            .iter()
            .enumerate()
            .map(|(i, m)| Ok((i, encode(&m.key)?, content_hash(&m.key)?, m)))
            .collect::<Result<Vec<_>>>()?;
        let mut query = sqlx::QueryBuilder::<Postgres>::new(
            "INSERT INTO direct_input_member(unit_id,ordinal,page_index,source_key,key_hash,source_content_hash,accepted) ",
        );
        query.push_values(values, |mut b, (i, key, key_hash, m)| {
            b.push_bind(id)
                .push_bind((index * 1024 + i) as i32)
                .push_bind(index as i32)
                .push_bind(key)
                .push_bind(key_hash)
                .push_bind(&m.source_content_hash)
                .push_bind(m.rejection.is_none());
        });
        query.build().execute(&mut *tx).await?;
        let rejected = members
            .iter()
            .enumerate()
            .filter_map(|(i, m)| m.rejection.as_ref().map(|e| (i, e)))
            .collect::<Vec<_>>();
        if !rejected.is_empty() {
            let mut query = sqlx::QueryBuilder::<Postgres>::new(
                "INSERT INTO direct_input_rejection(unit_id,ordinal,error_code,field,reason) ",
            );
            query.push_values(rejected, |mut b, (i, e)| {
                b.push_bind(id)
                    .push_bind((index * 1024 + i) as i32)
                    .push_bind(&e.code)
                    .push_bind(&e.field)
                    .push_bind(&e.reason);
            });
            query.build().execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }
    async fn seal_unit(&self, id: Uuid) -> Result<String> {
        let mut tx = self.pool.begin().await?;
        let result = seal_unit_tx(&mut tx, id).await?;
        tx.commit().await?;
        Ok(result)
    }
    async fn fail_unit(&self, id: Uuid) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let parent: Uuid =
            sqlx::query_scalar("SELECT manifest_id FROM direct_input_unit WHERE id=$1")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(AppError::NotFound)?;
        let manifest = lock_manifest(&mut tx, parent).await?;
        if !manifest.sealed {
            sqlx::query(
                "UPDATE direct_input_unit SET state='failed' WHERE id=$1 AND state='staged'",
            )
            .bind(id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }
    async fn sealed_unit(&self, manifest: Uuid, ordinal: usize) -> Result<Option<StoredUnit>> {
        let mut tx = self.pool.begin().await?;
        let row=sqlx::query("SELECT * FROM direct_input_unit WHERE manifest_id=$1 AND ordinal=$2 AND state='sealed'").bind(manifest).bind(ordinal as i32).fetch_optional(&mut *tx).await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let id = row.try_get("id")?;
        let capture = CapturedUnit {
            metadata: decode(row.try_get("metadata")?)?,
            members: unit_members(&mut tx, id).await?,
        };
        capture.validate()?;
        let hash: String = row.try_get("content_hash")?;
        if unit_hash(&capture)? != hash {
            return Err(conflict("unit_hash"));
        }
        tx.commit().await?;
        Ok(Some(StoredUnit {
            id,
            manifest_id: manifest,
            ordinal,
            content_hash: hash,
            capture,
        }))
    }
    async fn seal_manifest(&self, id: Uuid) -> Result<Manifest> {
        let mut tx = self.pool.begin().await?;
        let result = seal_manifest_tx(&mut tx, id).await?;
        tx.commit().await?;
        Ok(result)
    }
}

pub(crate) async fn seal_unit_tx(tx: &mut Transaction<'_, Postgres>, id: Uuid) -> Result<String> {
    let parent: Uuid = sqlx::query_scalar("SELECT manifest_id FROM direct_input_unit WHERE id=$1")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(AppError::NotFound)?;
    lock_manifest(tx, parent).await?;
    let row = sqlx::query("SELECT * FROM direct_input_unit WHERE id=$1 FOR UPDATE")
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
    if row.try_get::<String, _>("state")? == "sealed" {
        let hash = row.try_get("content_hash")?;

        return Ok(hash);
    }
    if row.try_get::<String, _>("state")? != "staged" {
        return Err(conflict("unit"));
    }
    let capture = CapturedUnit {
        metadata: decode(row.try_get("metadata")?)?,
        members: unit_members(tx, id).await?,
    };
    capture.validate()?;
    let pages: Vec<String> = sqlx::query_scalar(
        "SELECT content_hash FROM direct_input_page WHERE unit_id=$1 ORDER BY page_index",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    let expected = capture
        .members
        .chunks(1024)
        .map(|p| content_hash(&p))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if pages != expected {
        return Err(conflict("page_hashes"));
    }
    let hash = unit_hash(&capture)?;
    sqlx::query("UPDATE direct_input_unit SET state='sealed',content_hash=$2 WHERE id=$1")
        .bind(id)
        .bind(&hash)
        .execute(&mut **tx)
        .await?;

    Ok(hash)
}

pub(crate) async fn seal_manifest_tx(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
) -> Result<Manifest> {
    let manifest = lock_manifest(tx, id).await?;
    if manifest.sealed {
        return Ok(manifest);
    }
    let rows=sqlx::query("SELECT ordinal,content_hash FROM direct_input_unit WHERE manifest_id=$1 AND state='sealed' ORDER BY ordinal").bind(id).fetch_all(&mut **tx).await?;
    if rows.len() != manifest.plan.units.len() {
        return Err(DomainError::new(
            "incomplete_input",
            "units",
            "not every planned unit is sealed",
        )
        .into());
    }
    let hashes = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            if row.try_get::<i32, _>("ordinal")? != index as i32 {
                return Err(conflict("unit_order"));
            }
            Ok(row.try_get::<String, _>("content_hash")?)
        })
        .collect::<Result<Vec<_>>>()?;
    let hash = content_hash(&(&manifest.plan, hashes))?;
    let row=sqlx::query("UPDATE direct_input_manifest SET sealed=true,content_hash=$2,sealed_at=clock_timestamp() WHERE id=$1 RETURNING *").bind(id).bind(hash).fetch_one(&mut **tx).await?;
    let sealed = manifest_row(row)?;

    Ok(sealed)
}
