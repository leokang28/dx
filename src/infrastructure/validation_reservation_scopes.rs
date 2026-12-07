//! Actual prior reservation directory and complete original/physical scope verification.
//! Includes original recorded ledgers; current-use assessment still requires the full scan.
use super::validation_history_snapshot::{HistoryAnchor, HistorySnapshot};
use crate::{
    application::{
        comparison_samples::size,
        error::{AppError, Result},
        history_inputs::capacity,
        validation_observation_scope::compare_validation_test_observations,
        validation_registered_sources::RegistrationSourceCheck,
        validation_registration_scope::{
            ScopeBuilder, ValidationRegistrationScopeQuery, ValidationRegistrationScopes,
        },
        validation_research_input_history::space,
        validation_reservation_scopes::{
            ValidationPriorReservationScope, ValidationReservationClocks,
            ValidationReservationScopes,
        },
    },
    domain::{policy::content_hash, state_inputs::conflict, validation_rules::ValidationRules},
};
use sqlx::Row;
use uuid::Uuid;

#[path = "validation_observation_inventory_reads.rs"]
mod inventory;
pub(super) const COMPLETE_INVENTORY: &str = inventory::COMPLETE;
fn count(n: i64) -> Result<usize> {
    usize::try_from(n).map_err(|_| capacity("validation_prior_scope_bytes").into())
}

pub(super) async fn read(
    snapshot: &HistorySnapshot<'_>,
    current: &ValidationRegistrationScopes,
    anchor: &HistoryAnchor,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationReservationScopes> {
    check()?;
    let meter = &snapshot.meter;
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let mut output = ValidationReservationScopes {
        version: "m4-validation-reservation-scopes-v3",
        protocol_id: current.protocol_id(),
        protocol_hash: current.protocol_hash().into(),
        inventory_hash: current.content_hash().into(),
        snapshot_revision: anchor.revision,
        snapshot_read_at: anchor.at,
        reservations: Vec::new(),
        content_hash: "0".repeat(64),
        source_bytes: 0,
        visits: 0,
        retained_extra: 0,
    };
    let mut output_bytes = size(&output, maximum)?;
    let mut after = None::<Uuid>;
    loop {
        check()?;
        let _page = meter.retain(16384)?;
        let page: Vec<Uuid> = {
            let mut tx = snapshot.tx.lock().await;
            sqlx::query_scalar("SELECT job_id FROM validation_holdout_start WHERE ($1::uuid IS NULL OR job_id>$1) ORDER BY job_id LIMIT 64")
                .bind(after).fetch_all(&mut **tx).await?
        };
        meter.charge(page.len() * 16, page.len() + 1)?;
        for id in &page {
            check()?;
            if output.reservations.len() >= ValidationRules::baseline().maximum_total_samples {
                return Err(capacity("validation_prior_scope_sources").into());
            }
            let _output = meter.retain(space(&[
                output_bytes,
                output_bytes,
                output_bytes,
                output.retained_extra,
            ])?)?;
            let source = Box::pin(source(snapshot, current, *id, anchor, check)).await?;
            let bytes = size(&source, maximum)?;
            space(&[
                meter.reserved(),
                bytes,
                bytes,
                bytes,
                source.recorded_ledger().retained_bytes(),
            ])?;
            output.retained_extra = space(&[
                output.retained_extra,
                source.recorded_ledger().retained_bytes(),
            ])?;
            output_bytes = output_bytes
                .checked_add(bytes + 2)
                .ok_or_else(|| capacity("validation_prior_scope_workspace"))?;
            output.reservations.push(source);
            after = Some(*id);
        }
        if page.len() < 64 {
            break;
        }
    }
    check()?;
    let bytes = size(&output, maximum)?;
    // The original ledger trees stay live while content_hash constructs a canonical
    // copy. This second copy is temporary; nested readers retain only the originals.
    space(&[
        meter.reserved(),
        bytes,
        bytes,
        bytes,
        output.retained_extra,
        output.retained_extra,
    ])?;
    output.content_hash = content_hash(&output)?;
    (output.source_bytes, output.visits) = meter.totals()?;
    check()?;
    Ok(output)
}
async fn source(
    snapshot: &HistorySnapshot<'_>,
    current: &ValidationRegistrationScopes,
    id: Uuid,
    anchor: &HistoryAnchor,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationPriorReservationScope> {
    let restored = read_original(snapshot, id, anchor.at, check).await?;
    let OriginalReservation {
        original,
        scopes,
        clocks,
    } = restored;
    let meter = &snapshot.meter;
    let _original = meter.retain(space(&[
        original.retained_bytes(),
        scopes.retained_bytes(),
    ])?)?;
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let before = meter.totals()?.1;
    let overlap = compare_validation_test_observations(
        current.all_test(),
        scopes.all_test(),
        before,
        meter.reserved(),
        check,
    )?;
    meter.charge(
        0,
        overlap
            .reference_visits
            .checked_sub(before)
            .ok_or_else(|| conflict("validation_prior_scope_prefix"))?,
    )?;
    let recorded_ledger =
        super::validation_recorded_ledger::read(snapshot, &original, &scopes, &clocks, check)
            .await?;
    let _ledger = meter.retain(recorded_ledger.retained_bytes())?;
    let before = meter.totals()?.1;
    let children =
        crate::application::validation_history_children::prepare_validation_history_children(
            &original,
            &scopes,
            meter.reserved(),
            before,
            check,
        )?;
    meter.charge(0, children.reference_visits() - before)?;
    let projected = ValidationPriorReservationScope {
        job_id: id,
        state_at_snapshot: original.job().state.clone(),
        clocks,
        scopes,
        overlap,
        recorded_ledger,
        children,
    };
    let bytes = size(&projected, maximum)?;
    space(&[meter.reserved(), bytes, bytes, bytes])?;
    check()?;
    Ok(projected)
}

/// The one original registration/scope/physical-inventory path shared with first-record reads.
pub(super) struct OriginalReservation {
    pub(super) original: crate::application::validation_registration::ValidationRegistration,
    pub(super) scopes: ValidationRegistrationScopes,
    pub(super) clocks: ValidationReservationClocks,
}
pub(super) async fn read_original(
    snapshot: &HistorySnapshot<'_>,
    id: Uuid,
    at: chrono::DateTime<chrono::Utc>,
    check: RegistrationSourceCheck<'_>,
) -> Result<OriginalReservation> {
    check()?;
    let meter = &snapshot.meter;
    let original = snapshot.validation_registration(id).await.map_err(|e| {
        if matches!(e, AppError::NotFound) {
            conflict("validation_prior_scope_registration").into()
        } else {
            e
        }
    })?;
    // Small original reservation metadata and physical sizes, before transferring any large body.
    let row = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query("SELECT h.storage_version,h.protocol_hash,h.scope_hash,h.inventory_hash,h.reserved_at,h.checked_through,h.started_at,i.recorded_at,octet_length((to_jsonb(h)-'content')::text)::bigint AS header_bytes,octet_length(i.content::text)::bigint AS body_bytes,(SELECT count(*) FROM validation_observation_source WHERE job_id=h.job_id) AS sources,(SELECT count(*) FROM validation_observation WHERE job_id=h.job_id) AS observations,(SELECT coalesce(sum(octet_length(to_jsonb(s)::text)),0)::bigint FROM validation_observation_source s WHERE job_id=h.job_id) AS source_bytes,(SELECT coalesce(sum(octet_length(to_jsonb(o)::text)),0)::bigint FROM validation_observation o WHERE job_id=h.job_id) AS observation_bytes FROM validation_holdout_start h LEFT JOIN validation_observation_inventory i USING(job_id) WHERE h.job_id=$1")
            .bind(id).fetch_optional(&mut **tx).await?.ok_or_else(||conflict("validation_prior_scope_header"))?
    };
    let clocks = ValidationReservationClocks {
        registered_at: original.registered_at(),
        prepared_at: original.prepared_at(),
        scope_recorded_at: row
            .try_get::<Option<_>, _>("recorded_at")?
            .ok_or_else(|| conflict("validation_prior_scope_missing_inventory"))?,
        reserved_at: row.try_get("reserved_at")?,
        checked_through: row.try_get("checked_through")?,
        started_at: row.try_get("started_at")?,
    };
    clocks.validate(original.children(), at, check)?;
    if row.try_get::<String, _>("storage_version")? != "m4-validation-holdout-storage-v1"
        || row.try_get::<String, _>("protocol_hash")?
            != original.document().parent().protocol_hash()
    {
        return Err(conflict("validation_prior_scope_header").into());
    }
    meter.charge(
        count(row.try_get("header_bytes")?)?,
        original.children().len() + 1,
    )?;
    let (bytes, visits) = meter.totals()?;
    let q = ValidationRegistrationScopeQuery {
        registration: &original,
        reserved_bytes: meter.reserved(),
        previous_source_bytes: bytes,
        previous_visits: visits,
        timeout_seconds: 300,
    };
    let scopes = super::validation_registration_scope::read_in(
        snapshot,
        ScopeBuilder::new(&q, check)?,
        check,
    )
    .await?;
    let _original = meter.retain(space(&[
        original.retained_bytes(),
        scopes.retained_bytes(),
    ])?)?;
    let count_observations = scopes
        .sources()
        .iter()
        .map(|s| s.test().observations().len())
        .sum::<usize>();
    if row.try_get::<String, _>("scope_hash")? != scopes.all_test().observation_scope_hash()
        || row.try_get::<String, _>("inventory_hash")? != scopes.content_hash()
        || count(row.try_get("sources")?)? != scopes.sources().len()
        || count(row.try_get("observations")?)? != count_observations
    {
        return Err(conflict("validation_prior_scope_inventory").into());
    }
    let maximum = ValidationRules::baseline().maximum_frozen_bytes;
    let canonical = size(&scopes, maximum)?;
    meter.preflight(canonical, 3)?;
    meter.charge(count(row.try_get("body_bytes")?)?, 1)?;
    meter.charge(count(row.try_get("source_bytes")?)?, scopes.sources().len())?;
    meter.charge(
        count(row.try_get("observation_bytes")?)?,
        count_observations,
    )?;
    drop(row);
    let complete = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query_scalar::<_, bool>(inventory::COMPLETE)
            .bind(id)
            .bind(scopes.content_hash())
            .bind(canonical as i32)
            .bind(sqlx::types::Json(&scopes))
            .fetch_optional(&mut **tx)
            .await?
            .unwrap_or(false)
    };
    if !complete {
        return Err(conflict("validation_prior_scope_physical_rows").into());
    }
    check()?;
    Ok(OriginalReservation {
        original,
        scopes,
        clocks,
    })
}
