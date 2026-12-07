use super::{
    error::{DomainError, Result},
    policy::{Policies, ReadContext, content_hash},
    record::{NormalizedRecord, Operation, Payload},
    time::availability,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Revision {
    pub id: Uuid,
    pub record: NormalizedRecord,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exclusion {
    pub fact_kind: super::record::FactKind,
    pub revision_id: Uuid,
    pub reason: String,
}
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Selection {
    pub selected: Vec<Revision>,
    pub retracted: Vec<Revision>,
    pub conflicts: Vec<Vec<Uuid>>,
    pub excluded: Vec<Exclusion>,
}

/// Source-local identity is authoritative for revision ordering. Cross-source
/// reconciliation only uses explicit normalized entity identities, never titles.
pub fn semantic_key(r: &NormalizedRecord) -> Result<String> {
    match &r.fact {
        Payload::News(_) => content_hash(&("news", &r.source, &r.logical_fact_id)),
        Payload::Security(v) => content_hash(&("security", &v.security_id)),
        Payload::Calendar(v) => content_hash(&("calendar", &v.exchange, v.session_date)),
        Payload::MarketBar(v) => content_hash(&(
            "market_bar",
            &v.security_id,
            v.interval_kind,
            v.interval_start,
            v.interval_end,
            &v.price_basis,
        )),
        Payload::SecurityRelation(v) => {
            content_hash(&("relation", &v.security_id, &v.target, v.relation_type))
        }
    }
}

pub fn select(
    revisions: Vec<Revision>,
    ctx: &ReadContext,
    policies: &Policies,
) -> Result<Selection> {
    policies.validate_context(ctx)?;
    let mut result = Selection::default();
    let mut groups: BTreeMap<(String, String, String), Vec<Revision>> = BTreeMap::new();
    for revision in revisions {
        let record = &revision.record;
        let Some(parser) = policies
            .selection
            .content
            .parser_versions
            .get(&record.source)
        else {
            return Err(DomainError::new(
                "context_conflict",
                "source",
                "source is outside frozen policy",
            ));
        };
        let reason = if &record.parser_version != parser {
            Some("parser_not_selected")
        } else {
            let delay = policies.availability.content.source_delays_seconds[&record.source];
            match availability(ctx.mode, &record.times, delay)?.at {
                None => Some("mode_ineligible"),
                Some(at) if at > ctx.as_of => Some("not_yet_available"),
                _ => None,
            }
        };
        if let Some(reason) = reason {
            result.excluded.push(Exclusion {
                fact_kind: revision.record.fact.kind(),
                revision_id: revision.id,
                reason: reason.into(),
            });
            continue;
        }
        groups
            .entry((
                record.source.clone(),
                record.fact.kind().as_str().into(),
                record.logical_fact_id.clone(),
            ))
            .or_default()
            .push(revision);
    }
    let mut candidates: BTreeMap<String, Vec<Revision>> = BTreeMap::new();
    let mut blocked = BTreeSet::new();
    for (_, mut group) in groups {
        group.sort_by_key(|r| (r.record.source_order, r.id));
        let ambiguous = group.len() > 1
            && (group.iter().any(|r| r.record.source_order.is_none())
                || group
                    .windows(2)
                    .any(|v| v[0].record.source_order == v[1].record.source_order));
        if ambiguous {
            for revision in &group {
                blocked.insert(semantic_key(&revision.record)?);
            }
            result.conflicts.push(group.iter().map(|r| r.id).collect());
        } else {
            let winner = group.pop().expect("nonempty group");
            for r in group {
                result.excluded.push(Exclusion {
                    fact_kind: r.record.fact.kind(),
                    revision_id: r.id,
                    reason: "superseded".into(),
                });
            }
            // Independent effective periods may share an entity. Choose the
            // source-local revision first, then filter its validity before
            // reconciling entities; never fall back to its superseded revision.
            let effective = match &winner.record.fact {
                Payload::Security(v) => v.validity.contains(ctx.as_of),
                Payload::SecurityRelation(v) => v.validity.contains(ctx.as_of),
                _ => true,
            };
            if !effective {
                result.excluded.push(Exclusion {
                    fact_kind: winner.record.fact.kind(),
                    revision_id: winner.id,
                    reason: "outside_validity".into(),
                });
                continue;
            }
            candidates
                .entry(semantic_key(&winner.record)?)
                .or_default()
                .push(winner);
        }
    }
    for (key, mut group) in candidates {
        group.sort_by_key(|r| {
            (
                policies.selection.content.source_priority[&r.record.source],
                r.id,
            )
        });
        let best = policies.selection.content.source_priority[&group[0].record.source];
        let ties = group
            .iter()
            .take_while(|r| policies.selection.content.source_priority[&r.record.source] == best)
            .count();
        if blocked.contains(&key) || ties > 1 {
            result.conflicts.push(group.iter().map(|r| r.id).collect());
            continue;
        }
        let winner = group.remove(0);
        for r in group {
            result.excluded.push(Exclusion {
                fact_kind: r.record.fact.kind(),
                revision_id: r.id,
                reason: "lower_source_priority".into(),
            });
        }
        if winner.record.operation == Operation::Retract {
            result.retracted.push(winner);
        } else {
            result.selected.push(winner);
        }
    }
    result.selected.sort_by_key(|r| r.id);
    result.retracted.sort_by_key(|r| r.id);
    result.excluded.sort_by_key(|r| r.revision_id);
    for ids in &mut result.conflicts {
        ids.sort();
    }
    result.conflicts.sort();
    Ok(result)
}
