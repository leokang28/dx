//! Reproducible TEST.* fixture generator; contains no production source assumptions.
#[path = "../tests/common/mod.rs"]
mod common;
use dx::{
    application::{datasets::SealRequest, ingestion::ImportPage},
    domain::{
        policy::*,
        record::*,
        replay::{JobRequest, RetryPolicy},
    },
};
use std::{collections::BTreeSet, path::Path};
fn write(dir: &Path, name: &str, value: &impl serde::Serialize) -> anyhow::Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(name), serde_json::to_vec_pretty(value)?)?;
    Ok(())
}
fn page(source: &str, records: Vec<NormalizedRecord>) -> ImportPage {
    ImportPage {
        coverage_limitation: None,
        source: source.into(),
        cursor: None,
        next_cursor: None,
        exhausted: true,
        collection_error: None,
        observed_at: Some("2026-01-05T07:00:00Z".parse().unwrap()),
        coverage_start: "2026-01-04T07:00:00Z".parse().unwrap(),
        coverage_end: "2026-01-05T07:00:00Z".parse().unwrap(),
        records: records
            .into_iter()
            .map(|v| serde_json::to_value(v).unwrap())
            .collect(),
    }
}
fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let [_, action, dir, rest @ ..] = args.as_slice() else {
        anyhow::bail!("usage: m0_fixture pages|seal|jobs DIR [VERSION_ID]");
    };
    let dir = Path::new(dir);
    match action.as_str() {
        "pages" => {
            let calendar = common::calendar("2026-01-05");
            let mut security = common::news("1");
            security.source = "TEST.reference".into();
            security.logical_fact_id = "TEST.security.state".into();
            security.raw_payload.text = "synthetic security state".into();
            security.fact = Payload::Security(Security {
                security_id: "TEST.security".into(),
                code: "TEST.code".into(),
                exchange: "TEST.exchange".into(),
                security_type: "stock".into(),
                board: None,
                listed: Some(true),
                st: Some(false),
                suspended: Some(false),
                regime_reference: None,
                validity: Validity {
                    valid_from: "2026-01-01T00:00:00Z".parse()?,
                    valid_to: None,
                },
            });
            let mut relation = common::news("1");
            relation.source = "TEST.reference".into();
            relation.logical_fact_id = "TEST.relation".into();
            relation.raw_payload.text = "synthetic directly sourced relation".into();
            relation.fact = Payload::SecurityRelation(Relation {
                security_id: "TEST.security".into(),
                target: "TEST.target".into(),
                relation_type: RelationKind::Business,
                validity: Validity {
                    valid_from: "2026-01-01T00:00:00Z".parse()?,
                    valid_to: None,
                },
                evidence_revision_id: None,
                source_evidence: "synthetic only".into(),
            });
            let mut bar = common::bar("2026-01-05");
            bar.times.ingested_at = "2026-01-05T07:00:00Z".parse()?;
            write(
                dir,
                "reference.json",
                &page("TEST.reference", vec![calendar, security, relation]),
            )?;
            write(dir, "market.json", &page("TEST.market", vec![bar]))?;
            write(
                dir,
                "news.json",
                &page("TEST.news", vec![common::news("1")]),
            )?;
        }
        "seal" => {
            let calendar = rest
                .first()
                .ok_or_else(|| anyhow::anyhow!("calendar revision ID required"))?
                .parse()?;
            let mut policies = common::policies();
            policies.calendar = Frozen::new(
                "c1".into(),
                CalendarPolicy {
                    revision_ids: BTreeSet::from([calendar]),
                },
            )?;
            policies.universe = Frozen::new(
                "u1".into(),
                UniversePolicy {
                    observed_daily: None,
                    securities: Some(BTreeSet::from(["TEST.security".into()])),
                    evidence: "synthetic explicit single security".into(),
                },
            )?;
            policies.quality = Some(Frozen::new(
                "q1".into(),
                QualityPolicy {
                    news_window_seconds: 86400,
                    minimum_coverage_bps: 9500,
                    news_sources: BTreeSet::from(["TEST.news".into()]),
                    allow_title_only: false,
                },
            )?);
            write(
                dir,
                "seal.json",
                &SealRequest {
                    policies,
                    provenance: Provenance::Synthetic,
                    expected_members: None,
                },
            )?;
        }
        "jobs" => {
            let dataset = rest
                .first()
                .ok_or_else(|| anyhow::anyhow!("dataset ID required"))?
                .parse()?;
            for suffix in ["a", "b"] {
                write(
                    dir,
                    &format!("job-{suffix}.json"),
                    &JobRequest {
                        idempotency_key: format!("demo-{dataset}-{suffix}"),
                        context: common::context(dataset, "2026-01-05T01:00:00Z"),
                        range_start: "2026-01-05T01:00:00Z".parse()?,
                        range_end: "2026-01-05T08:00:00Z".parse()?,
                        retry: RetryPolicy::default(),
                        expected_build: None,
                    },
                )?;
            }
        }
        _ => anyhow::bail!("unknown fixture action"),
    }
    Ok(())
}
