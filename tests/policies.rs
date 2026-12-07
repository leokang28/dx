use dx::domain::policy::*;
use dx::domain::time::Mode;
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[test]
fn context_policy_mismatch_and_missing_source_rules_fail_closed() {
    let mut p = Policies {
        availability: Frozen::new(
            "a1".into(),
            AvailabilityPolicy {
                source_delays_seconds: BTreeMap::from([("TEST.s".into(), 0)]),
            },
        )
        .unwrap(),
        selection: Frozen::new(
            "s1".into(),
            SelectionPolicy {
                source_priority: BTreeMap::from([("TEST.s".into(), 1)]),
                parser_versions: BTreeMap::from([("TEST.s".into(), "p1".into())]),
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
    };
    let mut ctx = ReadContext {
        as_of: "2026-01-01T00:00:00Z".parse().unwrap(),
        mode: Mode::StrictLive,
        data_version: Uuid::new_v4(),
        availability_policy_version: "a1".into(),
        source_selection_policy_version: "s1".into(),
        calendar_version: "c1".into(),
        universe_version: "u1".into(),
    };
    p.validate_context(&ctx).unwrap();
    ctx.calendar_version = "c2".into();
    assert_eq!(
        p.validate_context(&ctx).unwrap_err().code,
        "context_conflict"
    );
    p.availability = Frozen::new(
        "a2".into(),
        AvailabilityPolicy {
            source_delays_seconds: BTreeMap::from([("TEST.s".into(), -1)]),
        },
    )
    .unwrap();
    assert!(p.validate().is_err());
    p.availability = Frozen::new(
        "a3".into(),
        AvailabilityPolicy {
            source_delays_seconds: BTreeMap::from([("TEST.other".into(), 0)]),
        },
    )
    .unwrap();
    assert!(p.validate().is_err());
}
