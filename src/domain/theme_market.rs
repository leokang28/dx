//! A market group is a discovery observation, never independent membership proof.
use super::{
    daily_report::ReportReadContext,
    error::{DomainError, Result},
    market_graph::GraphResult,
    market_result::MarketRun,
    market_rules::{MAX_GRAPH_CANDIDATES, MarketCapabilities},
    record::{Provenance, Validity},
    theme_evidence::{
        EvidenceQuality, EvidenceSupport, LinkKind, MAX_THEME_LINKS, ThemeEvidenceRef,
        ThemeLinkEvidence, ThemeOrigin,
    },
    time::{Mode, TimeEvidence, validate_timestamp},
};
use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use uuid::Uuid;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarketProjectionStatus {
    Complete,
    Partial,
    Unavailable,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MarketThemeObservation {
    pub origin: ThemeOrigin,
    pub name: Option<String>,
    pub session_date: NaiveDate,
    pub statistical_status: String,
    pub known_at: TimeEvidence,
    pub observed_at: DateTime<Utc>,
    pub limitations: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MarketEvidenceProjection {
    pub status: MarketProjectionStatus,
    pub graph_status: String,
    pub null_status: String,
    pub null_reason: Option<String>,
    pub observations: Vec<MarketThemeObservation>,
    pub links: Vec<ThemeLinkEvidence>,
}

/// `observed_at` is the latest actual read of the frozen market input units.
/// The application verifies that `run` is the report's sealed market run.
pub fn project_market_groups(
    report_id: Uuid,
    context: &ReportReadContext,
    observed_at: DateTime<Utc>,
    run: &MarketRun,
    graph: &GraphResult,
    capabilities: &MarketCapabilities,
) -> Result<MarketEvidenceProjection> {
    validate_timestamp(context.as_of, "as_of")?;
    validate_timestamp(observed_at, "observed_at")?;
    if context.mode != Mode::Exploratory {
        return Err(DomainError::new(
            "capability_missing",
            "mode",
            "M1 market evidence is exploratory",
        ));
    }
    if report_id.is_nil()
        || !run.sealed
        || run.content_hash.is_none()
        || run.input_manifest_id != context.input_manifest_id
        || run.as_of != context.as_of
        || run.session_date
            > context
                .as_of
                .with_timezone(&chrono_tz::Asia::Shanghai)
                .date_naive()
    {
        return Err(DomainError::new(
            "context_conflict",
            "market_run",
            "matching sealed market context required",
        ));
    }
    let status = match graph.status.as_str() {
        "complete" if graph.null.status == "complete" => MarketProjectionStatus::Complete,
        "complete"
            if ["null_unavailable", "not_evaluated"].contains(&graph.null.status.as_str()) =>
        {
            MarketProjectionStatus::Partial
        }
        "graph_capacity_exceeded" | "graph_time_or_cancellation_budget" => {
            MarketProjectionStatus::Unavailable
        }
        _ => {
            return Err(DomainError::invalid(
                "graph_status",
                "unknown graph result status",
            ));
        }
    };
    if graph.groups.len() > MAX_GRAPH_CANDIDATES {
        return Err(DomainError::new(
            "capacity_exceeded",
            "groups",
            "group budget exceeded",
        ));
    }
    if status == MarketProjectionStatus::Unavailable && !graph.groups.is_empty() {
        return Err(DomainError::invalid(
            "groups",
            "unavailable graph cannot supply groups",
        ));
    }
    let known_at = TimeEvidence::Unverified {
        at: context.as_of,
        reason: "derived_report_cutoff_with_unverified_daily_publication_time".into(),
    };
    let mut out = MarketEvidenceProjection {
        status,
        graph_status: graph.status.clone(),
        null_status: graph.null.status.clone(),
        null_reason: graph.null.reason.clone(),
        observations: vec![],
        links: vec![],
    };
    let mut identities = BTreeSet::new();
    let mut groups = graph.groups.iter().collect::<Vec<_>>();
    groups.sort_by(|a, b| a.id.cmp(&b.id));
    for group in groups {
        let origin = ThemeOrigin::MarketGroup {
            group_id: group.id.clone(),
        };
        origin.validate()?;
        if !identities.insert(&group.id)
            || !(3..=MAX_GRAPH_CANDIDATES).contains(&group.members.len())
            || group.members.windows(2).any(|pair| pair[0] >= pair[1])
        {
            return Err(DomainError::invalid(
                "group",
                "unique bounded sorted members and identity required",
            ));
        }
        let quality = match group.status.as_str() {
            "unvalidated_candidate" => EvidenceQuality::UnvalidatedGroup,
            "passed_registered_null"
                if status == MarketProjectionStatus::Complete
                    && graph.null.requested > 0
                    && graph.null.completed == graph.null.requested =>
            {
                EvidenceQuality::PassedRegisteredNull
            }
            _ => {
                return Err(DomainError::invalid(
                    "group_status",
                    "group has no supporting statistical result",
                ));
            }
        };
        let mut limitations = capabilities.limitations.clone();
        limitations.extend([
            "exploratory_source".into(),
            "not_independently_validated_member".into(),
            "not_causal_evidence".into(),
        ]);
        if group.name.is_some() {
            limitations.push("source_group_name_not_independently_verified".into());
        }
        if quality == EvidenceQuality::UnvalidatedGroup {
            limitations.push("group_not_passed_registered_null".into());
        }
        if status == MarketProjectionStatus::Partial {
            limitations.push("statistical_control_unavailable".into());
        }
        limitations.sort();
        limitations.dedup();
        for security_id in &group.members {
            if out.links.len() == MAX_THEME_LINKS {
                return Err(DomainError::new(
                    "capacity_exceeded",
                    "theme_links",
                    "link budget exceeded",
                ));
            }
            let link = ThemeLinkEvidence {
                origin: origin.clone(),
                security_id: security_id.clone(),
                provenance: Provenance::Source,
                link_kind: LinkKind::TradingLink,
                evidence: ThemeEvidenceRef::Group {
                    report_id,
                    group_id: group.id.clone(),
                },
                support: EvidenceSupport::Uncertain,
                quality,
                validity: Validity {
                    valid_from: context.as_of,
                    valid_to: None,
                },
                known_at: known_at.clone(),
                observed_at,
                source_delay_seconds: 0,
                limitations: limitations.clone(),
            };
            link.validate_context(report_id, None)?;
            out.links.push(link);
        }
        out.observations.push(MarketThemeObservation {
            origin,
            name: group.name.clone(),
            session_date: run.session_date,
            statistical_status: group.status.clone(),
            known_at: known_at.clone(),
            observed_at,
            limitations,
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::market_graph::{CandidateGroup, NullSummary};
    fn fixture() -> (ReportReadContext, MarketRun, GraphResult) {
        let as_of = "2026-11-17T08:00:00Z".parse().unwrap();
        (
            ReportReadContext {
                as_of,
                mode: Mode::Exploratory,
                input_manifest_id: Uuid::from_u128(1),
            },
            MarketRun {
                id: Uuid::from_u128(2),
                input_manifest_id: Uuid::from_u128(1),
                session_date: "2026-11-17".parse().unwrap(),
                as_of,
                sealed: true,
                security_count: 3,
                content_hash: Some("a".repeat(64)),
            },
            GraphResult {
                status: "complete".into(),
                candidate_count: 3,
                possible_pairs: 3,
                compared_pairs: 3,
                insufficient_overlap_pairs: 0,
                constant_pairs: 0,
                edges: vec![],
                groups: vec![CandidateGroup {
                    id: "b".repeat(64),
                    members: vec!["000001.SZ".into(), "000002.SZ".into(), "000003.SZ".into()],
                    name: None,
                    status: "unvalidated_candidate".into(),
                    edge_count: 2,
                    density: "0.666666666667".into(),
                    weakest_edge: "0.7".into(),
                    bridges: 2,
                }],
                null: NullSummary {
                    status: "complete".into(),
                    reason: None,
                    universe_size: 3,
                    requested: 999,
                    completed: 999,
                    capacity_exceeded: 0,
                    seed: 1,
                    pair_products: 1000,
                    pair_comparisons: 1000,
                    fixed_tail_points: 0,
                    immovable_blocks: 0,
                    maxima: vec![],
                    input_hash: "c".repeat(64),
                },
            },
        )
    }
    fn project(
        c: &ReportReadContext,
        run: &MarketRun,
        graph: &GraphResult,
    ) -> Result<MarketEvidenceProjection> {
        project_market_groups(
            Uuid::from_u128(3),
            c,
            c.as_of + chrono::Duration::days(1),
            run,
            graph,
            &MarketCapabilities::observed_daily(true),
        )
    }
    #[test]
    fn passed_statistical_group_is_still_unnamed_and_not_independently_validated() {
        let (c, run, mut graph) = fixture();
        let unvalidated = project(&c, &run, &graph).unwrap();
        assert_eq!(unvalidated.links.len(), 3);
        assert_eq!(
            unvalidated.links[0].quality,
            EvidenceQuality::UnvalidatedGroup
        );
        graph.groups[0].status = "passed_registered_null".into();
        let passed = project(&c, &run, &graph).unwrap();
        assert!(passed.observations[0].name.is_none());
        for link in &passed.links {
            assert_eq!(link.quality, EvidenceQuality::PassedRegisteredNull);
            assert_eq!(link.support, EvidenceSupport::Uncertain);
            assert!(
                link.limitations
                    .iter()
                    .any(|l| l == "not_independently_validated_member")
            );
            assert!(link.visible_at(c.as_of, Mode::Exploratory).unwrap());
            assert!(!link.visible_at(c.as_of, Mode::StrictLive).unwrap());
            assert!(!link.visible_at(c.as_of, Mode::HistoricalPublic).unwrap());
        }
        graph.null.completed -= 1;
        assert!(project(&c, &run, &graph).is_err());
    }
    #[test]
    fn distinguishes_empty_partial_and_unavailable_results_and_rejects_partial_groups() {
        let (c, run, mut graph) = fixture();
        graph.groups.clear();
        let empty = project(&c, &run, &graph).unwrap();
        assert_eq!(empty.status, MarketProjectionStatus::Complete);
        assert!(empty.links.is_empty());
        graph.null.status = "null_unavailable".into();
        graph.null.reason = Some("pair_product_budget".into());
        assert_eq!(
            project(&c, &run, &graph).unwrap().status,
            MarketProjectionStatus::Partial
        );
        graph.status = "graph_capacity_exceeded".into();
        assert_eq!(
            project(&c, &run, &graph).unwrap().status,
            MarketProjectionStatus::Unavailable
        );
        graph.groups = fixture().2.groups;
        assert!(project(&c, &run, &graph).is_err());
    }
    #[test]
    fn rejects_unsealed_foreign_context_and_duplicate_members() {
        let (c, mut run, mut graph) = fixture();
        run.sealed = false;
        assert!(project(&c, &run, &graph).is_err());
        run.sealed = true;
        run.input_manifest_id = Uuid::from_u128(77);
        assert!(project(&c, &run, &graph).is_err());
        run.input_manifest_id = c.input_manifest_id;
        graph.groups[0].members[1] = graph.groups[0].members[0].clone();
        assert!(project(&c, &run, &graph).is_err());
    }
}
