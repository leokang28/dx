//! Original complete plan, physical sources and receipts share one read-only RR and budget.
use super::{
    comparison_read_meter::ComparisonReadMeter, facts::PgStore,
    validation_history_snapshot::HistorySnapshot, validation_input_reads::checked,
};
use crate::{
    application::{
        comparison_samples::size,
        comparison_summary_preparation::budget,
        error::{AppError, Result},
        validation_comparison_original::ValidationComparisonOriginal,
        validation_evaluation_source::ValidationEvaluationSource,
        validation_input_reads::VerifiedValidationInputs,
        validation_planning_failure::{
            ValidationFailedChildKind, ValidationFailureQuery, ValidationPlanningFailure,
        },
        validation_planning_source::ValidationPlanningSource,
        validation_registered_sources::RegistrationSourceCheck,
        validation_statistics_encoding::{
            VALIDATION_STATISTICS_STORAGE_VERSION, ValidationStoredStatisticsBody,
        },
        validation_statistics_registration::{
            ValidationStatisticsQuery, ValidationStatisticsReceipt,
            ValidationStatisticsRegistration, ValidationStatisticsRepository,
            ValidationStatisticsUsage, ValidationStatisticsWriteRequest, publication_usage,
            verify_prefix,
        },
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use chrono::{DateTime, Utc};
use sqlx::Row;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[path = "validation_statistics_relations.rs"]
pub(super) mod relations;
const SCRATCH: usize = 65536;

impl ValidationStatisticsRepository for PgStore {
    async fn save_validation_statistics_plan(
        &self,
        query: ValidationStatisticsWriteRequest<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationStatisticsRegistration> {
        super::validation_statistics_writes::save(self, query, check).await
    }

    async fn validation_statistics_registration(
        &self,
        query: ValidationStatisticsQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationStatisticsRegistration> {
        check()?;
        if !(1..=300).contains(&query.timeout_seconds)
            || self.comparison_read_meter.is_some()
            || query.previous_visits < query.expected.reference_visits()
        {
            return Err(conflict("validation_statistics_read_scope").into());
        }
        let base = budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[
                query.reserved_bytes,
                query.expected.retained_bytes(),
                SCRATCH,
            ],
        )?;
        let deadline = Instant::now() + Duration::from_secs(query.timeout_seconds.into());
        let meter = Arc::new(ComparisonReadMeter::new(
            query.previous_source_bytes,
            query.previous_visits,
            base,
            deadline,
        )?);
        checked(
            async {
                let snapshot =
                    HistorySnapshot::begin(&self.pool, meter.clone(), deadline, check).await?;
                let (result, _) = read_in(&snapshot, &query, None, check).await?;
                snapshot.commit().await?;
                Ok(result)
            },
            &meter,
            check,
        )
        .await
    }
}

fn count(n: i64) -> Result<usize> {
    usize::try_from(n).map_err(|_| conflict("validation_statistics_negative_count").into())
}

#[derive(Clone, Copy)]
pub(super) enum Selection {
    Published(usize),
    Failed(usize),
    Dependencies,
}
impl Selection {
    fn index(self) -> Option<usize> {
        match self {
            Self::Published(index) | Self::Failed(index) => Some(index),
            Self::Dependencies => None,
        }
    }
}
pub(super) enum SelectedSource {
    Published(Box<VerifiedValidationInputs>),
    Failed(Box<ValidationPlanningFailure>),
    Dependencies(Box<crate::application::validation_dependency_inputs::DependencyInputBuilder>),
}
enum OriginalSource {
    Published(Box<ValidationComparisonOriginal>, String),
    Failed(Box<ValidationPlanningFailure>),
}

// Both consumers call this future directly; a forwarding async layer duplicates the large
// recovery state in nested writer/read paths on the default thread stack.
pub(super) async fn read_in(
    snapshot: &HistorySnapshot<'_>,
    query: &ValidationStatisticsQuery<'_>,
    selected: Option<Selection>,
    check: RegistrationSourceCheck<'_>,
) -> Result<(ValidationStatisticsRegistration, Option<SelectedSource>)> {
    let meter = &snapshot.meter;
    let verify = || {
        check()?;
        meter.check()
    };
    verify()?;
    let row = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query(relations::SIZES)
            .bind(query.protocol_id)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(AppError::NotFound)?
    };
    meter.charge(1024, 1)?;
    let read_at: DateTime<Utc> = row.try_get("read_at")?;
    let body_bytes = count(row.try_get("body_bytes")?)?;
    let source_bytes = count(row.try_get("source_bytes")?)?;
    let unit_bytes = count(row.try_get("unit_bytes")?)?;
    let receipt_bytes = count(row.try_get("receipt_bytes")?)?;
    let receipt_count = count(row.try_get("receipts")?)?;
    let sources = count(i64::from(row.try_get::<i32, _>("source_count")?))?;
    let units = count(i64::from(row.try_get::<i32, _>("unit_count")?))?;
    let coordination = count(i64::from(row.try_get::<i32, _>("coordination_units")?))?;
    let canonical = count(i64::from(row.try_get::<i32, _>("canonical_bytes")?))?;
    let generation: i64 = row.try_get("generation")?;
    let recorded_at: DateTime<Utc> = row.try_get("recorded_at")?;
    let initial_usage = ValidationStatisticsUsage {
        source_bytes: count(row.try_get("initial_bytes")?)?,
        reference_visits: count(row.try_get("reference_visits")?)?,
        workspace_peak_bytes: count(i64::from(row.try_get::<i32, _>("workspace_peak_bytes")?))?,
    };
    if row.try_get::<String, _>("storage_version")? != VALIDATION_STATISTICS_STORAGE_VERSION
        || row.try_get::<String, _>("content_hash")? != query.expected.content_hash()
        || row.try_get::<String, _>("plan_hash")? != query.expected.plan_hash()
        || canonical != query.expected.canonical_bytes()
        || sources == 0
        || sources > 16
        || !(2..=65).contains(&coordination)
        || units == 0
        || units > 1024 - coordination
        || receipt_count > units
        || generation < 1
        || recorded_at > read_at
        || initial_usage.workspace_peak_bytes < canonical
        || selected
            .and_then(Selection::index)
            .is_some_and(|index| index >= sources)
    {
        return Err(conflict("validation_statistics_stored_identity").into());
    }
    initial_usage.validate()?;
    drop(row);
    meter.preflight(body_bytes, 3)?;
    meter.charge(
        budget(
            ValidationRules::baseline().maximum_source_bytes,
            &[body_bytes, source_bytes, unit_bytes, receipt_bytes],
        )?,
        sources + units + receipt_count + 1,
    )?;
    let content: String = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query_scalar("SELECT content::text FROM validation_statistics_plan WHERE job_id=$1")
            .bind(query.protocol_id)
            .fetch_one(&mut **tx)
            .await?
    };
    if content.len() != body_bytes {
        return Err(conflict("validation_statistics_stored_length").into());
    }
    // Keep allowance for both driver buffers until the snapshot closes. The original encoding
    // is already held by the meter and is charged exactly once by its verification function.
    let driver = budget(
        ValidationRules::baseline().maximum_frozen_bytes,
        &[body_bytes, body_bytes],
    )?;
    let (before_bytes, before_visits) = meter.totals()?;
    let visits = query.expected.verify_saved(
        &ValidationStoredStatisticsBody {
            content: &content,
            content_hash: query.expected.content_hash(),
            canonical_bytes: canonical,
        },
        before_visits,
        budget(
            ValidationRules::baseline().maximum_frozen_bytes,
            &[meter.reserved() - query.expected.retained_bytes(), driver],
        )?,
        &verify,
    )?;
    meter.charge(0, visits - before_visits)?;
    let _body = meter.retain(budget(
        ValidationRules::baseline().maximum_frozen_bytes,
        &[content.capacity(), driver],
    )?)?;
    let parent = snapshot.validation_registration(query.protocol_id).await?;
    if parent.document().parent().protocol_hash() != query.expected.protocol_hash()
        || parent.document().parent().content_hash() != query.expected.parent_hash()
        || parent.job().kind != "research_validation"
        || parent.job().total_units != sources + 1
        || parent.job().checkpoint < sources
        || parent.job().generation < generation
        || parent.prepared_at() > recorded_at
        || parent.registered_at() > recorded_at
    {
        return Err(conflict("validation_statistics_original_parent").into());
    }
    let _parent = meter.retain(parent.retained_bytes())?;
    let complete: Option<bool> = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query_scalar(relations::COMPLETE)
            .bind(query.protocol_id)
            .fetch_one(&mut **tx)
            .await?
    };
    if complete != Some(true) {
        return Err(conflict("validation_statistics_relational_body").into());
    }
    verify()?;
    let mut dependencies = if matches!(selected, Some(Selection::Dependencies)) {
        Some(
            crate::application::validation_dependency_inputs::DependencyInputBuilder::new(
                &parent.document().request().manifest,
                meter.reserved(),
                &verify,
            )?,
        )
    } else {
        None
    };
    // Sequentially restore every physical source; never retain all large originals together.
    for ordinal in 0..sources {
        if selected.and_then(Selection::index) == Some(ordinal) {
            continue;
        }
        let _dependency_hold = dependencies
            .as_ref()
            .map(|d| meter.retain(d.retained_bytes()?))
            .transpose()?;
        source(
            snapshot,
            query.protocol_id,
            ordinal,
            parent.document().request(),
            false,
            dependencies.as_mut(),
            &verify,
        )
        .await?;
    }
    let _dependency_hold = dependencies
        .as_ref()
        .map(|d| meter.retain(d.retained_bytes()?))
        .transpose()?;
    meter.preflight(receipt_bytes, 6)?;
    let _receipts = meter.retain(
        receipt_bytes
            .checked_mul(6)
            .ok_or_else(|| conflict("validation_statistics_receipt_space"))?,
    )?;
    let rows = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query("SELECT ordinal,unit_hash,result_hash,generation,committed_at,source_bytes,reference_visits,workspace_peak_bytes FROM validation_statistics_receipt WHERE job_id=$1 ORDER BY ordinal LIMIT 1025")
            .bind(query.protocol_id).fetch_all(&mut **tx).await?
    };
    if rows.len() != receipt_count {
        return Err(conflict("validation_statistics_receipt_inventory").into());
    }
    let mut receipts = Vec::with_capacity(receipt_count);
    for row in rows {
        verify()?;
        receipts.push(ValidationStatisticsReceipt {
            ordinal: count(i64::from(row.try_get::<i32, _>("ordinal")?))?,
            unit_hash: row.try_get("unit_hash")?,
            result_hash: row.try_get("result_hash")?,
            generation: row.try_get("generation")?,
            committed_at: row.try_get("committed_at")?,
            usage: ValidationStatisticsUsage {
                source_bytes: count(row.try_get("source_bytes")?)?,
                reference_visits: count(row.try_get("reference_visits")?)?,
                workspace_peak_bytes: count(i64::from(
                    row.try_get::<i32, _>("workspace_peak_bytes")?,
                ))?,
            },
        });
    }
    verify_prefix(
        &receipts,
        initial_usage,
        units,
        generation,
        parent.job().generation,
        recorded_at,
        read_at,
        &verify,
    )?;
    let costs = super::validation_statistics_publications::costs(
        snapshot,
        query.protocol_id,
        sources,
        units,
        read_at,
        &verify,
    )
    .await?;
    if !costs.is_empty() {
        meter.charge(0, receipts.len() + costs.len())?;
    }
    let durable_usage = publication_usage(
        &receipts,
        &costs,
        initial_usage,
        generation,
        parent.job().generation,
        recorded_at,
        read_at,
        meter.reserved(),
        &verify,
    )?;
    let registered_at = parent.registered_at();
    // Restore the selected original last in this same snapshot. The page reader consumes it
    // directly, so neither a second full restoration nor two large live originals are needed.
    let inputs = if let Some(dependencies) = dependencies {
        Some(SelectedSource::Dependencies(Box::new(dependencies)))
    } else if let Some(selection) = selected {
        let ordinal = selection
            .index()
            .ok_or_else(|| conflict("validation_statistics_input_source"))?;
        let actual = source(
            snapshot,
            query.protocol_id,
            ordinal,
            parent.document().request(),
            true,
            None,
            &verify,
        )
        .await?
        .ok_or_else(|| conflict("validation_statistics_input_source"))?;
        match (selection, actual) {
            (Selection::Published(_), OriginalSource::Published(original, scenario)) => {
                let reserved = meter
                    .reserved()
                    .checked_sub(parent.retained_bytes())
                    .ok_or_else(|| conflict("validation_statistics_input_workspace"))?;
                let bind_check = || {
                    verify()?;
                    meter.charge(0, 1)
                };
                let inputs = VerifiedValidationInputs::from_actual(
                    parent,
                    *original,
                    &scenario,
                    reserved,
                    &bind_check,
                )?;
                if inputs.source_index() != ordinal {
                    return Err(conflict("validation_statistics_input_source").into());
                }
                Some(SelectedSource::Published(Box::new(inputs)))
            }
            (Selection::Failed(_), OriginalSource::Failed(failure)) => {
                Some(SelectedSource::Failed(failure))
            }
            _ => return Err(conflict("validation_statistics_source_outcome").into()),
        }
    } else {
        None
    };
    // No SQL follows the handoff. Reservation guards unwind here; the caller reserves the
    // returned owners before its next read, preserving the meter's nested reservation order.
    let (source_bytes, visits) = meter.totals()?;
    debug_assert!(source_bytes >= before_bytes);
    verify()?;
    Ok((
        ValidationStatisticsRegistration {
            protocol_id: query.protocol_id,
            content,
            content_hash: query.expected.content_hash().into(),
            plan_hash: query.expected.plan_hash().into(),
            registered_at,
            recorded_at,
            generation,
            sources,
            units,
            initial_usage,
            durable_usage,
            read_at,
            receipts,
            source_bytes,
            visits,
        },
        inputs,
    ))
}

async fn source(
    snapshot: &HistorySnapshot<'_>,
    id: uuid::Uuid,
    ordinal: usize,
    request: &crate::application::validation_protocol::ValidationProtocolRequest,
    keep_original: bool,
    dependencies: Option<
        &mut crate::application::validation_dependency_inputs::DependencyInputBuilder,
    >,
    check: RegistrationSourceCheck<'_>,
) -> Result<Option<OriginalSource>> {
    let meter = &snapshot.meter;
    // Full source-body size was measured/charged and compared against the original plan above.
    let (bytes,): (i32,) = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query_as("SELECT octet_length(content::text) FROM validation_statistics_source WHERE job_id=$1 AND ordinal=$2")
            .bind(id).bind(ordinal as i32).fetch_one(&mut **tx).await?
    };
    let bytes = count(i64::from(bytes))?;
    meter.preflight(bytes, 6)?;
    let _metadata = meter.retain(
        bytes
            .checked_mul(6)
            .ok_or_else(|| conflict("validation_statistics_source_space"))?,
    )?;
    let row = {
        let mut tx = snapshot.tx.lock().await;
        sqlx::query("SELECT outcome,source_job_id,content_hash,content#>>'{source,scenario_id}' AS scenario,content#>>'{source,kind}' AS failure_kind,(content#>'{source,comparison}')::text AS context FROM validation_statistics_source WHERE job_id=$1 AND ordinal=$2")
            .bind(id).bind(ordinal as i32).fetch_one(&mut **tx).await?
    };
    let expected: String = row.try_get("content_hash")?;
    let scenario: String = row.try_get("scenario")?;
    check()?;
    let mut retained = None;
    let actual = match row.try_get::<String, _>("outcome")?.as_str() {
        "published" => {
            let text: String = row.try_get("context")?;
            let context = serde_json::from_str(&text)
                .map_err(|_| conflict("validation_statistics_source_context"))?;
            let original =
                super::validation_comparison_original::read_in(snapshot, &context, check).await?;
            let maximum = ValidationRules::baseline().maximum_frozen_bytes;
            let other = budget(
                maximum,
                &[
                    meter.reserved(),
                    size(original.research(), maximum)?,
                    size(original.summary(), maximum)?,
                    8192,
                ],
            )?;
            let source = ValidationEvaluationSource::bind(
                &request.manifest,
                &scenario,
                original.origin(),
                original.summary().summary.models(),
                &request.rules,
                other,
                check,
            )?;
            let captured = ValidationPlanningSource::capture(
                &request.manifest,
                &source,
                meter.totals()?.1,
                size(request, ValidationRules::baseline().maximum_request_bytes)?,
                check,
            )?;
            let (_, visits) = meter.totals()?;
            meter.charge(0, captured.reference_visits() - visits)?;
            let hash = captured.content_hash().to_owned();
            if let Some(dependencies) = dependencies {
                let tick = || {
                    check()?;
                    meter.charge(0, 1)
                };
                let dependency =
                    crate::application::validation_dependencies::ValidationDependencySource::bind(
                        &source,
                        original.research(),
                        captured.retained_bytes(),
                        &tick,
                    )?;
                let projection = crate::application::validation_dependency_projection::project_validation_dependencies(
                    &dependency, captured.retained_bytes(), &tick,
                )?;
                dependencies.published(
                    ordinal,
                    &source,
                    projection,
                    budget(
                        maximum,
                        &[captured.retained_bytes(), dependency.retained_bytes()],
                    )?,
                    &tick,
                )?;
            }
            if keep_original {
                retained = Some(OriginalSource::Published(
                    Box::new(original),
                    scenario.clone(),
                ));
            }
            hash
        }
        "failed" => {
            let kind = match row.try_get::<String, _>("failure_kind")?.as_str() {
                "research" => ValidationFailedChildKind::Research,
                "comparison" => ValidationFailedChildKind::Comparison,
                _ => return Err(conflict("validation_statistics_failed_kind").into()),
            };
            let failure = super::validation_planning_failure::read_in(
                snapshot,
                ValidationFailureQuery {
                    manifest: &request.manifest,
                    scenario_id: &scenario,
                    kind,
                    job_id: row.try_get("source_job_id")?,
                    reserved_bytes: meter.reserved(),
                },
                check,
            )
            .await?;
            let hash = failure.content_hash().to_owned();
            if let Some(dependencies) = dependencies {
                dependencies.failed(ordinal, Box::new(failure), meter.reserved(), check)?;
            } else if keep_original {
                retained = Some(OriginalSource::Failed(Box::new(failure)));
            }
            hash
        }
        _ => return Err(conflict("validation_statistics_source_outcome").into()),
    };
    if actual != expected {
        return Err(conflict("validation_statistics_original_source").into());
    }
    check()?;
    Ok(retained)
}
