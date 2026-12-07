#![allow(dead_code)]
use dx::domain::policy::*;
use dx::domain::{record::*, time::*};
use std::collections::BTreeSet;
use uuid::Uuid;
pub async fn create_job(
    store: &dx::infrastructure::facts::PgStore,
    key: &str,
) -> dx::domain::replay::Job {
    create_job_with_retry(store, key, dx::domain::replay::RetryPolicy::default()).await
}
pub async fn create_job_with_retry(
    store: &dx::infrastructure::facts::PgStore,
    key: &str,
    retry: dx::domain::replay::RetryPolicy,
) -> dx::domain::replay::Job {
    use dx::{
        application::{datasets::*, ingestion::ingest_one, replay::JobRepository},
        domain::replay::*,
    };
    let calendar = ingest_one(store, calendar("2026-01-05")).await.unwrap();
    let mut policies = policies();
    policies.calendar = Frozen::new(
        "c1".into(),
        CalendarPolicy {
            revision_ids: BTreeSet::from([calendar.revision_id]),
        },
    )
    .unwrap();
    let dataset = store
        .seal(SealRequest {
            policies,
            provenance: Provenance::Synthetic,
            expected_members: None,
        })
        .await
        .unwrap();
    store
        .create_job(JobRequest {
            idempotency_key: key.into(),
            context: context(dataset.id, "2026-01-05T01:00:00Z"),
            range_start: "2026-01-05T01:00:00Z".parse().unwrap(),
            range_end: "2026-01-05T08:00:00Z".parse().unwrap(),
            retry,
            expected_build: None,
        })
        .await
        .unwrap()
}
pub fn policies() -> Policies {
    let sources = ["TEST.news", "TEST.market", "TEST.reference"];
    Policies {
        availability: Frozen::new(
            "a1".into(),
            AvailabilityPolicy {
                source_delays_seconds: sources.iter().map(|s| (s.to_string(), 0)).collect(),
            },
        )
        .unwrap(),
        selection: Frozen::new(
            "s1".into(),
            SelectionPolicy {
                source_priority: sources.iter().map(|s| (s.to_string(), 1)).collect(),
                parser_versions: sources
                    .iter()
                    .map(|s| (s.to_string(), "test-v1".into()))
                    .collect(),
            },
        )
        .unwrap(),
        calendar: Frozen::new(
            "c1".into(),
            CalendarPolicy {
                revision_ids: BTreeSet::new(),
            },
        )
        .unwrap(),
        universe: Frozen::new(
            "u1".into(),
            UniversePolicy {
                observed_daily: None,
                securities: None,
                evidence: String::new(),
            },
        )
        .unwrap(),
        quality: None,
    }
}

pub fn calendar(date: &str) -> NormalizedRecord {
    let mut r = news("1");
    r.source = "TEST.reference".into();
    r.logical_fact_id = format!("TEST.calendar.{date}");
    r.times.ingested_at = "2026-01-01T00:00:00Z".parse().unwrap();
    r.times.version_published_at = TimeEvidence::Trusted {
        at: r.times.ingested_at,
        evidence: "fixture".into(),
    };
    r.fact = Payload::Calendar(Calendar {
        exchange: "TEST.exchange".into(),
        session_date: date.parse().unwrap(),
        timezone: "Asia/Shanghai".into(),
        is_open: true,
        sessions: vec![Session {
            start: format!("{date}T01:30:00Z").parse().unwrap(),
            end: format!("{date}T07:00:00Z").parse().unwrap(),
        }],
    });
    r
}
pub fn bar(date: &str) -> NormalizedRecord {
    use dx::domain::value::*;
    let mut r = news("1");
    r.source = "TEST.market".into();
    r.logical_fact_id = format!("TEST.bar.{date}");
    r.fact = Payload::MarketBar(Bar {
        security_id: "TEST.security".into(),
        exchange: "TEST.exchange".into(),
        session_date: date.parse().unwrap(),
        interval_kind: IntervalKind::Daily,
        interval_start: format!("{date}T01:30:00Z").parse().unwrap(),
        interval_end: format!("{date}T07:00:00Z").parse().unwrap(),
        price_basis: PriceBasis::Raw,
        open: Exact::parse("10").unwrap(),
        high: Exact::parse("12").unwrap(),
        low: Exact::parse("9").unwrap(),
        close: Exact::parse("11").unwrap(),
        volume: Exact::parse("100").unwrap(),
        volume_unit: VolumeUnit::Share,
        amount: Exact::parse("1100").unwrap(),
        amount_unit: MoneyUnit {
            currency: "CNY".into(),
            multiplier: Exact::parse("1").unwrap(),
        },
    });
    r
}
pub fn context(data_version: Uuid, at: &str) -> ReadContext {
    ReadContext {
        as_of: at.parse().unwrap(),
        mode: Mode::StrictLive,
        data_version,
        availability_policy_version: "a1".into(),
        source_selection_policy_version: "s1".into(),
        calendar_version: "c1".into(),
        universe_version: "u1".into(),
    }
}
pub fn news(key: &str) -> NormalizedRecord {
    NormalizedRecord {
        validity_from_capture: false,
        schema_version: "normalized-0.1".into(),
        source: "TEST.news".into(),
        logical_fact_id: "TEST.article".into(),
        source_revision_key: key.into(),
        source_order: Some(key.parse().unwrap()),
        source_order_evidence: Some("fixture".into()),
        parser_version: "test-v1".into(),
        operation: Operation::Upsert,
        retraction_reason: None,
        times: VersionTimes {
            version_published_at: TimeEvidence::Trusted {
                at: "2026-01-05T01:00:00Z".parse().unwrap(),
                evidence: "fixture".into(),
            },
            version_first_seen_at: TimeEvidence::Missing {
                reason: "fixture".into(),
            },
            ingested_at: "2026-01-05T01:01:00Z".parse().unwrap(),
        },
        raw_payload: RawPayload {
            media_type: "text/plain".into(),
            text: format!("TEST.original.{key}"),
        },
        provenance_kind: Provenance::Synthetic,
        fact: Payload::News(News {
            title: "test".into(),
            body: Some(format!("body {key}")),
            title_only: false,
            body_version_id: format!("TEST.body.{key}"),
            backfilled: false,
            url: None,
            url_missing_reason: Some("fixture".into()),
            original_published_at: TimeEvidence::Missing {
                reason: "fixture".into(),
            },
            event_time: TimeEvidence::Missing {
                reason: "fixture".into(),
            },
        }),
    }
}
