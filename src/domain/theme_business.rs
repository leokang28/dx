//! Business links retain the M0 revision, provenance and frozen availability policy.
use super::{
    error::Result,
    record::{Operation, Payload, RelationKind},
    selection::Revision,
    theme_evidence::{
        EvidenceQuality, EvidenceSupport, LinkKind, ThemeEvidenceRef, ThemeLinkEvidence,
        ThemeOrigin,
    },
    time::{Mode, availability},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BusinessProjectionStatus {
    Complete,
    Partial,
    Unavailable,
}

pub fn project_business_relation(
    dataset_id: Uuid,
    revision: &Revision,
    as_of: DateTime<Utc>,
    mode: Mode,
    source_delay_seconds: i64,
) -> Result<Option<ThemeLinkEvidence>> {
    let record = &revision.record;
    record.validate()?;
    let Payload::SecurityRelation(relation) = &record.fact else {
        return Ok(None);
    };
    if relation.relation_type != RelationKind::Business
        || record.operation != Operation::Upsert
        || !relation.validity.contains(as_of)
        || availability(mode, &record.times, source_delay_seconds)?
            .at
            .is_none_or(|at| at > as_of)
    {
        return Ok(None);
    }
    let mut limitations = vec!["business_relation_does_not_explain_daily_price_change".into()];
    if record.times.version_first_seen_at.trusted().is_none() {
        limitations.push("first_seen_unverified_using_actual_ingestion".into());
    }
    let link = ThemeLinkEvidence {
        origin: ThemeOrigin::BusinessTarget {
            namespace: record.source.clone(),
            target: relation.target.clone(),
        },
        security_id: relation.security_id.clone(),
        provenance: record.provenance_kind,
        link_kind: LinkKind::FundamentalLink,
        evidence: ThemeEvidenceRef::BusinessFact {
            dataset_id,
            revision_id: revision.id,
        },
        support: EvidenceSupport::Supports,
        quality: EvidenceQuality::BusinessSourceFact,
        validity: relation.validity.clone(),
        known_at: record.times.version_published_at.clone(),
        observed_at: record.times.ingested_at.max(
            record
                .times
                .version_first_seen_at
                .trusted()
                .unwrap_or(record.times.ingested_at),
        ),
        source_delay_seconds,
        limitations,
    };
    link.validate()?;
    Ok(Some(link))
}
