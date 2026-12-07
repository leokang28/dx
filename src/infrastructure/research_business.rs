//! Bounded M0 membership/root verification in the research reader's snapshot.
use super::{history_runs::typed, research_candidates::charge};
use crate::{
    application::{
        error::Result,
        history_inputs::conflict,
        reading::{CapturedInput, InputRepository},
        theme_evidence::{BusinessEvidenceProjection, read_business_evidence},
    },
    domain::{
        daily_report::ReportReadContext,
        policy::{Policies, ReadContext, content_hash},
        record::{NormalizedRecord, Payload, Provenance},
        selection::{Revision, select},
    },
};
use sqlx::{Postgres, Row, Transaction};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

// The existing application selector consumes already verified frozen input. It
// performs no database acquisition and cannot read a newer dataset or policies.
struct FrozenBusinessInput(Option<CapturedInput>);
impl InputRepository for FrozenBusinessInput {
    async fn load(&self, context: ReadContext) -> Result<CapturedInput> {
        self.0
            .as_ref()
            .filter(|input| input.context == context)
            .cloned()
            .ok_or_else(|| conflict("research_business_context").into())
    }
}

pub(super) async fn business_evidence(
    tx: &mut Transaction<'_, Postgres>,
    context: Option<ReadContext>,
    report: &ReportReadContext,
    provenance: Provenance,
    remaining: &mut usize,
) -> Result<BusinessEvidenceProjection> {
    business_material(tx, context, report, provenance, remaining, None).await
}

pub(super) struct SelectedRelations<'a> {
    pub ids: &'a BTreeSet<Uuid>,
    pub rows: BTreeMap<Uuid, Revision>,
    pub remaining: &'a mut usize,
}

pub(super) async fn business_material(
    tx: &mut Transaction<'_, Postgres>,
    context: Option<ReadContext>,
    report: &ReportReadContext,
    provenance: Provenance,
    remaining: &mut usize,
    selected: Option<&mut SelectedRelations<'_>>,
) -> Result<BusinessEvidenceProjection> {
    let mut captured = None;
    if let Some(context) = &context {
        context.validate()?;
        let meta = sqlx::query("SELECT member_count,octet_length(policies::text)::bigint+octet_length(capture_scope::text)::bigint AS bytes FROM dataset_manifest WHERE id=$1 AND sealed")
            .bind(context.data_version).fetch_optional(&mut **tx).await?.ok_or_else(||conflict("research_business_dataset"))?;
        let expected = usize::try_from(meta.try_get::<i32, _>("member_count")?)
            .map_err(|_| conflict("research_business_dataset"))?;
        if expected > 10000 {
            return Err(
                crate::application::history_inputs::capacity("research_business_dataset").into(),
            );
        }
        charge(remaining, meta.try_get("bytes")?, 32 * 1024 * 1024)?;
        let row=sqlx::query("SELECT policies,capture_scope,content_hash FROM dataset_manifest WHERE id=$1 AND sealed")
            .bind(context.data_version).fetch_one(&mut **tx).await?;
        let policies: Policies = typed(row.try_get("policies")?)?;
        policies.validate_context(context)?;
        let scope: serde_json::Value = row.try_get("capture_scope")?;
        if typed::<Provenance>(scope["provenance"].clone())? != provenance {
            return Err(conflict("research_business_provenance").into());
        }
        let dataset_hash: String = row.try_get("content_hash")?;
        let mut revisions = Vec::new();
        let mut hashes = Vec::new();
        let mut after = Uuid::nil();
        let mut dataset_remaining = 32 * 1024 * 1024;
        loop {
            let page=sqlx::query("SELECT m.revision_id,octet_length(r.normalized_evidence::text)::bigint AS bytes FROM dataset_member m LEFT JOIN fact_revision r ON r.id=m.revision_id WHERE m.dataset_id=$1 AND m.revision_id>$2 ORDER BY m.revision_id LIMIT 128")
                .bind(context.data_version).bind(after).fetch_all(&mut **tx).await?;
            if page.is_empty() {
                break;
            }
            if revisions.len() + page.len() > expected {
                return Err(conflict("research_business_members").into());
            }
            let mut ids = Vec::new();
            for row in page {
                let bytes = row
                    .try_get::<Option<i64>, _>("bytes")?
                    .ok_or_else(|| conflict("research_business_revision"))?;
                charge(remaining, bytes, 32 * 1024 * 1024)?;
                charge(&mut dataset_remaining, bytes, 32 * 1024 * 1024)?;
                ids.push(row.try_get::<Uuid, _>("revision_id")?);
            }
            let rows=sqlx::query("SELECT id,content_hash,normalized_evidence FROM fact_revision WHERE id=ANY($1) ORDER BY id")
                .bind(&ids).fetch_all(&mut **tx).await?;
            if rows.len() != ids.len() {
                return Err(conflict("research_business_revision").into());
            }
            for (row, id) in rows.into_iter().zip(ids) {
                let record: NormalizedRecord = typed(row.try_get("normalized_evidence")?)?;
                record.validate()?;
                let hash: String = row.try_get("content_hash")?;
                if row.try_get::<Uuid, _>("id")? != id
                    || content_hash(&record)? != hash
                    || record.provenance_kind != provenance
                {
                    return Err(conflict("research_business_revision").into());
                }
                hashes.push((id, hash));
                revisions.push(Revision { id, record });
                after = id;
            }
        }
        if revisions.len() != expected {
            return Err(conflict("research_business_members").into());
        }
        let ids: BTreeSet<_> = revisions.iter().map(|r| r.id).collect();
        for revision in &revisions {
            if let Payload::SecurityRelation(relation) = &revision.record.fact
                && relation
                    .evidence_revision_id
                    .is_some_and(|id| !ids.contains(&id))
            {
                return Err(conflict("research_business_supporting_revision").into());
            }
        }
        // Original M0 root binds audit batch IDs, not their mutable status bodies.
        let batches:Vec<Uuid>=sqlx::query_scalar("SELECT d.batch_id FROM dataset_batch d JOIN ingestion_batch b ON b.id=d.batch_id WHERE d.dataset_id=$1 ORDER BY d.batch_id LIMIT 10001")
            .bind(context.data_version).fetch_all(&mut **tx).await?;
        if batches.len() > 10000 {
            return Err(
                crate::application::history_inputs::capacity("research_business_batches").into(),
            );
        }
        charge(remaining, (batches.len() * 16) as i64, 10000 * 16)?;
        if content_hash(&(&policies, &scope, &hashes, &batches))? != dataset_hash {
            return Err(conflict("research_business_manifest").into());
        }
        let selection = select(revisions, context, &policies)?;
        captured = Some(CapturedInput {
            provenance,
            dataset_hash,
            context: context.clone(),
            policies,
            selection,
            batches: vec![],
        });
    }
    let input = FrozenBusinessInput(captured);
    let projection = read_business_evidence(&input, context, report).await?;
    if let Some(selected) = selected {
        if !selected.rows.is_empty() {
            return Err(conflict("research_business_selected_relations").into());
        }
        if let Some(captured) = &input.0 {
            for relation in captured.relations() {
                if selected.ids.contains(&relation.id) {
                    super::research_market::retain(relation, selected.remaining)?;
                    selected.rows.insert(relation.id, relation.clone());
                }
            }
        }
        if selected.rows.keys().ne(selected.ids.iter()) {
            return Err(conflict("research_business_selected_relations").into());
        }
    }
    Ok(projection)
}
