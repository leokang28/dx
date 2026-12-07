//! Load evidence using the existing sealed M0 selection path.
use super::{error::Result, reading::InputRepository};
use crate::domain::{
    daily_report::ReportReadContext,
    error::DomainError,
    policy::ReadContext,
    record::{FactKind, Payload, Provenance, RelationKind},
    theme_business::project_business_relation,
    theme_evidence::{MAX_THEME_LINKS, ThemeLinkEvidence},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use crate::domain::theme_business::BusinessProjectionStatus;
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BusinessEvidenceProjection {
    pub status: BusinessProjectionStatus,
    pub dataset_id: Option<Uuid>,
    pub dataset_hash: Option<String>,
    pub provenance: Option<Provenance>,
    pub links: Vec<ThemeLinkEvidence>,
    pub non_business_relations: usize,
    pub excluded_relations: usize,
    pub retracted_relations: usize,
    pub unavailable_evidence_relations: usize,
    pub source_selection_conflicts: usize,
    pub limitations: Vec<String>,
}

pub async fn read_business_evidence(
    store: &impl InputRepository,
    context: Option<ReadContext>,
    report_context: &ReportReadContext,
) -> Result<BusinessEvidenceProjection> {
    let mut output = BusinessEvidenceProjection {
        status: BusinessProjectionStatus::Unavailable,
        dataset_id: None,
        dataset_hash: None,
        provenance: None,
        links: vec![],
        non_business_relations: 0,
        excluded_relations: 0,
        retracted_relations: 0,
        unavailable_evidence_relations: 0,
        source_selection_conflicts: 0,
        limitations: vec![],
    };
    let Some(context) = context else {
        output.limitations.push("no_business_source_dataset".into());
        return Ok(output);
    };
    if context.as_of != report_context.as_of || context.mode != report_context.mode {
        return Err(DomainError::new(
            "context_conflict",
            "business_context",
            "business cutoff and mode must match the report",
        )
        .into());
    }
    let input = store.load(context.clone()).await?;
    if input.context != context {
        return Err(DomainError::new(
            "context_conflict",
            "business_context",
            "loaded business context differs from request",
        )
        .into());
    }
    input.policies.validate_context(&context)?;
    output.dataset_id = Some(context.data_version);
    output.dataset_hash = Some(input.dataset_hash.clone());
    output.provenance = Some(input.provenance);
    output.source_selection_conflicts = input.selection.conflicts.len();
    output.status = if output.source_selection_conflicts == 0 {
        BusinessProjectionStatus::Complete
    } else {
        BusinessProjectionStatus::Partial
    };
    output.excluded_relations = input
        .selection
        .excluded
        .iter()
        .filter(|e| e.fact_kind == FactKind::SecurityRelation)
        .count();
    output.retracted_relations = input
        .selection
        .retracted
        .iter()
        .filter(|r| matches!(r.record.fact, Payload::SecurityRelation(_)))
        .count();
    let relations = input.relations();
    output.unavailable_evidence_relations = input
        .selection
        .selected
        .iter()
        .filter(|r| matches!(r.record.fact, Payload::SecurityRelation(_)))
        .count()
        - relations.len();
    for revision in relations {
        let Payload::SecurityRelation(relation) = &revision.record.fact else {
            unreachable!("relations projection")
        };
        if relation.relation_type != RelationKind::Business {
            output.non_business_relations += 1;
            continue;
        }
        let delay =
            input.policies.availability.content.source_delays_seconds[&revision.record.source];
        if let Some(link) = project_business_relation(
            context.data_version,
            revision,
            context.as_of,
            context.mode,
            delay,
        )? {
            if output.links.len() == MAX_THEME_LINKS {
                return Err(DomainError::new(
                    "capacity_exceeded",
                    "business_links",
                    "link budget exceeded",
                )
                .into());
            }
            output.links.push(link);
        }
    }
    output.links.sort_by(|a, b| {
        a.security_id.cmp(&b.security_id).then_with(|| {
            let id = |link: &ThemeLinkEvidence| match link.evidence {
                crate::domain::theme_evidence::ThemeEvidenceRef::BusinessFact {
                    revision_id,
                    ..
                } => revision_id,
                _ => unreachable!("business projection"),
            };
            id(a).cmp(&id(b))
        })
    });
    if output.links.is_empty() {
        output
            .limitations
            .push("no_eligible_business_relations".into());
    }
    Ok(output)
}
