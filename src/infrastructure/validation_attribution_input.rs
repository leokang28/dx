//! Original association/member material shares the caller's RR, deadline and cumulative budget.
use super::{
    comparison_link_sources, comparison_member_sources,
    validation_history_snapshot::HistorySnapshot, validation_input_reads::checked,
};
use crate::{
    application::{
        comparison_feature_sources::ComparisonMaterialKind,
        comparison_link_sources::{ComparisonLinkDay, selection as link_selection},
        comparison_member_sources::{ComparisonMemberDay, selection as member_selection},
        comparison_samples::size,
        comparison_summary_preparation::budget,
        error::{AppError, Result},
        validation_input_reads::VerifiedValidationInputs,
        validation_registered_sources::RegistrationSourceCheck,
    },
    domain::{state_inputs::conflict, validation_rules::ValidationRules},
};
use std::time::{Duration, Instant};

const SCRATCH: usize = 65536;

pub(super) async fn read_day(
    snapshot: &HistorySnapshot<'_>,
    inputs: &VerifiedValidationInputs,
    ordinal: usize,
    reserved: usize,
    external: RegistrationSourceCheck<'_>,
) -> Result<Box<(ComparisonLinkDay, ComparisonMemberDay)>> {
    let rules = ValidationRules::baseline();
    let meter = &snapshot.meter;
    let deadline = Instant::now() + Duration::from_secs(120);
    let check = || {
        external()?;
        meter.check()?;
        if Instant::now() >= deadline {
            return Err(AppError::WorkTimeout);
        }
        Ok(())
    };
    check()?;
    let _caller = meter.retain(reserved)?;
    let maximum = meter.allowance()?;
    let original = inputs.original();
    let research = original.research();
    let view = &original.origin().view().original;
    let expected = original
        .origin()
        .registration()
        .header()
        .days
        .get(ordinal)
        .ok_or_else(|| conflict("validation_attribution_input_day"))?;
    // Both selections index the complete original membership before copying this day.
    let source_bytes = size(&(&research.prepared.source, &view.context), maximum)?;
    budget(
        maximum,
        &[
            source_bytes,
            source_bytes,
            source_bytes,
            source_bytes,
            SCRATCH,
        ],
    )?;
    meter.charge(
        0,
        budget(
            rules.maximum_visits,
            &[
                1,
                research.prepared.source.lineage.snapshots.len(),
                research.prepared.source.lineage.snapshots.len(),
            ],
        )?,
    )?;
    let links = link_selection(view, research, ordinal)?;
    let members = member_selection(view, research, ordinal)?;
    let plan_bytes = size(&(&links, &members), maximum)?;
    meter.charge(
        0,
        budget(
            rules.maximum_visits,
            &[links.candidates.len(), members.candidates.len()],
        )?,
    )?;
    let mut retained = maximum - budget(maximum, &[plan_bytes, SCRATCH])?;
    let mut tx = checked(async { Ok(snapshot.tx.lock().await) }, meter, &check).await?;
    let initial = rules.maximum_source_bytes - meter.totals()?.0;
    let mut remaining = initial;
    let result = checked(
        comparison_link_sources::read_material(
            &mut tx,
            &links,
            &view.configuration.rules,
            &mut remaining,
            &mut retained,
        ),
        meter,
        &check,
    )
    .await;
    // Keep bytes already consumed on physical failure or cancellation; no partial pair escapes.
    meter.charge(initial - remaining, 0)?;
    let (evidence, window) = result?;
    meter.charge(
        0,
        budget(
            rules.maximum_visits,
            &[
                evidence.links.len(),
                window.links.len(),
                window.observations.len(),
            ],
        )?,
    )?;
    // The opaque constructor hashes its complete output; admit its encoding while both
    // selections and physical material remain live, before entering that constructor.
    let link_body = size(&(&links, &members, &evidence, &window), maximum)?;
    budget(maximum, &[link_body, link_body, SCRATCH])?;
    let links = ComparisonLinkDay::from_verified(links, evidence, window, retained)?;
    check()?;
    let mut retained = maximum - budget(maximum, &[size(&(&links, &members), maximum)?, SCRATCH])?;
    let initial = rules.maximum_source_bytes - meter.totals()?.0;
    let mut remaining = initial;
    let result = checked(
        comparison_member_sources::read_material(
            &mut tx,
            &members,
            &view.configuration.rules,
            &mut remaining,
            &mut retained,
        ),
        meter,
        &check,
    )
    .await;
    meter.charge(initial - remaining, 0)?;
    let material = result?;
    drop(tx);
    // Charge the complete selected and predecessor inventories, not just successful members.
    meter.charge(
        0,
        budget(
            rules.maximum_visits,
            &[
                material.inventory.selected_runs.len(),
                material.inventory.runs.len(),
                material.reports.len(),
                material.facts.len(),
                material.receipts.len(),
                material.evidence.selected_runs.len(),
                material.evidence.proofs.len(),
            ],
        )?,
    )?;
    for run in &material.inventory.runs {
        check()?;
        meter.charge(
            0,
            budget(
                rules.maximum_visits,
                &[
                    run.rows.observations.len(),
                    run.rows.links.len(),
                    run.rows.frozen.len(),
                    run.rows.members.len(),
                ],
            )?,
        )?;
    }
    for report in &material.reports {
        check()?;
        meter.charge(
            0,
            budget(
                rules.maximum_visits,
                &[
                    report.feature_hashes.len(),
                    report.features.len(),
                    report.selected_securities.len(),
                    report.missing_securities.len(),
                ],
            )?,
        )?;
    }
    for facts in &material.facts {
        check()?;
        meter.charge(
            0,
            budget(
                rules.maximum_visits,
                &[
                    facts.observations.len(),
                    facts.links.len(),
                    facts.news.len(),
                    facts.business.len(),
                ],
            )?,
        )?;
    }
    // Newly reconstructed proofs and their final encoding coexist. Split only the unused
    // conversion workspace between them, after reserving both complete original bodies.
    let body = size(&(&links, &members, &material), maximum)?;
    let conversion = (maximum - budget(maximum, &[body, body, SCRATCH])?) / 2;
    let retained = retained.min(conversion);
    let members = checked(
        ComparisonMemberDay::from_verified(members, material, retained),
        meter,
        &check,
    )
    .await?;
    if expected
        .source_material_hashes
        .get(&ComparisonMaterialKind::Links)
        .map(String::as_str)
        != Some(links.content_hash())
        || expected
            .source_material_hashes
            .get(&ComparisonMaterialKind::Members)
            .map(String::as_str)
            != Some(members.content_hash())
    {
        return Err(conflict("validation_attribution_input_material").into());
    }
    meter.charge(
        0,
        budget(
            rules.maximum_visits,
            &[
                links.sources().len(),
                members.proofs().len(),
                members.source_by_run().len(),
                members.sources().len(),
            ],
        )?,
    )?;
    budget(maximum, &[size(&(&links, &members), maximum)?, SCRATCH])?;
    check()?;
    Ok(Box::new((links, members)))
}
