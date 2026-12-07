use super::*;
use chrono::{Datelike, Duration, TimeZone, Weekday};
use std::collections::BTreeMap;

/// Synthetic values on the actual consecutive November 2026 exchange dates.
/// The fixture demonstrates engineering contracts, not source-backed research.
pub(crate) fn fixture() -> StateInputs {
    let rules = StateRules::baseline();
    let confirmed_at = "2026-11-11T07:00:00Z".parse().unwrap();
    let prior_as_of = "2026-11-11T08:00:00Z".parse().unwrap();
    let pool = (1..=5)
        .map(|i| StateMember {
            security_id: format!("TEST.{i:06}.SZ"),
            confirmed_at,
            valid_until: None,
            core: i == 1,
            core_valid_until: None,
            evidence_hash: content_hash(&("synthetic-member", i)).unwrap(),
        })
        .collect::<Vec<_>>();
    let from = NaiveDate::from_ymd_opt(2026, 11, 12).unwrap();
    let to = NaiveDate::from_ymd_opt(2026, 11, 21).unwrap();
    let calendar_days = (0..9)
        .map(|i| {
            let date = from + Duration::days(i);
            (date, !matches!(date.day(), 14 | 15))
        })
        .collect::<BTreeMap<_, _>>();
    let days = calendar_days
        .iter()
        .filter(|(_, open)| **open)
        .enumerate()
        .map(|(index, (session_date, _))| {
            let as_of = Utc.from_utc_datetime(&session_date.and_hms_opt(8, 0, 0).unwrap());
            StateDailyInput {
                session_date: *session_date,
                as_of,
                report_id: Uuid::from_u128(1_000 + index as u128),
                report_hash: content_hash(&("synthetic-report", session_date)).unwrap(),
                episode_run_id: Uuid::from_u128(2_000 + index as u128),
                episode_run_hash: content_hash(&("synthetic-episode-run", session_date)).unwrap(),
                candidate: Some(true),
                independent_evidence: Some(true),
                discovery_complete: true,
                confirmation_complete: true,
                confirmation_source_hash: Some("e".repeat(64)),
                discovery: pool.iter().map(|m| m.security_id.clone()).collect(),
                confirmed: pool.clone(),
                observations: pool
                    .iter()
                    .map(|m| StateSecurityInput {
                        security_id: m.security_id.clone(),
                        available_at: as_of - Duration::minutes(55),
                        feature_hash: content_hash(&(
                            "synthetic-feature",
                            session_date,
                            &m.security_id,
                        ))
                        .unwrap(),
                        raw_close: Some("10".into()),
                        adj_factor: Some("1".into()),
                        amount_cny: Some("100".into()),
                        amount_baseline_cny: Some("100".into()),
                        residual: Some("0.01".into()),
                        z: Some("3".into()),
                    })
                    .collect(),
            }
        })
        .collect();
    StateInputs {
        episode_id: content_hash(&"synthetic-state-episode").unwrap(),
        provenance: Provenance::Synthetic,
        mode: Mode::Exploratory,
        policy_hash: rules.content_hash().unwrap(),
        prior_member_hash: Some(content_hash(&"synthetic-prior-member-run").unwrap()),
        prior_member_as_of: Some(prior_as_of),
        calendar: CalendarSnapshot {
            version: "synthetic-november-2026-v1".into(),
            source: "synthetic-registered-exchange-dates".into(),
            observed_at: prior_as_of,
            from,
            to,
            source_content_hash: content_hash(&calendar_days).unwrap(),
            days: calendar_days,
        },
        pool,
        days,
    }
}

fn assert_rejected(input: &StateInputs, code: &str, field: &str) {
    // Invalid historical input must not acquire an identity usable for publication.
    let error = input.content_hash(&StateRules::baseline()).unwrap_err();
    assert_eq!((error.code.as_str(), error.field.as_str()), (code, field));
}

#[test]
fn fixed_pool_fixture_roundtrips_with_complete_calendar_and_exact_values() {
    let input = fixture();
    let rules = StateRules::baseline();
    input.validate(&rules).unwrap();
    assert_eq!(input.days.len(), 7);
    assert_eq!(input.pool.len(), 5);
    assert_eq!(input.pool.iter().filter(|m| m.core).count(), 1);
    assert!(input.pool[0].core);
    for day in [14, 15] {
        assert!(!input.calendar.days[&NaiveDate::from_ymd_opt(2026, 11, day).unwrap()]);
    }
    assert_eq!(input.days[1].session_date.day(), 13);
    assert_eq!(input.days[2].session_date.day(), 16);
    let encoded = serde_json::to_vec(&input).unwrap();
    let restored: StateInputs = serde_json::from_slice(&encoded).unwrap();
    assert_eq!(
        input.content_hash(&rules).unwrap(),
        restored.content_hash(&rules).unwrap()
    );
    assert_eq!(
        restored.days[0].observations[0].raw_close.as_deref(),
        Some("10")
    );
    assert_eq!(
        restored.days[6].observations[4].residual.as_deref(),
        Some("0.01")
    );
}

#[test]
fn late_confirmation_and_late_features_cannot_enter_a_historical_window() {
    let original = fixture();
    let mut input = original.clone();
    input.pool[0].confirmed_at = input.days[0].as_of + Duration::microseconds(1);
    assert_rejected(&input, "context_conflict", "member_confirmation");

    input = original.clone();
    input.prior_member_as_of = Some(input.days[0].as_of);
    assert_rejected(&input, "context_conflict", "prior_members");

    input = original.clone();
    input.days[3].confirmed[0].confirmed_at = input.days[3].as_of + Duration::microseconds(1);
    assert_rejected(&input, "context_conflict", "member_confirmation");

    input = original.clone();
    input.days[3].observations[0].available_at = input.days[3].as_of;
    input.validate(&StateRules::baseline()).unwrap();
    input.days[3].observations[0].available_at += Duration::microseconds(1);
    assert_rejected(&input, "context_conflict", "state_feature_time");

    input = original;
    input.pool[0].valid_until = Some(input.days[0].as_of);
    input.pool[0].core_valid_until = Some(input.days[0].as_of);
    assert_rejected(&input, "context_conflict", "frozen_membership");
}

#[test]
fn calendar_gaps_duplicates_and_reordered_days_cannot_shorten_the_window() {
    let original = fixture();
    let mut input = original.clone();
    input.days.remove(2); // Monday cannot disappear between Friday and Tuesday.
    assert_rejected(&input, "context_conflict", "state_calendar");

    input = original.clone();
    input.days.insert(2, input.days[1].clone());
    assert_rejected(&input, "context_conflict", "state_calendar");

    input = original.clone();
    input.days.swap(2, 3);
    assert_rejected(&input, "context_conflict", "state_calendar");

    input = original;
    input.days[2].session_date = NaiveDate::from_ymd_opt(2026, 11, 14).unwrap();
    assert_rejected(&input, "context_conflict", "state_calendar");
}

#[test]
fn missing_observations_and_new_dynamic_members_preserve_the_frozen_pool() {
    let mut input = fixture();
    let frozen_hash = content_hash(&input.pool).unwrap();
    let missing = input.days[3].observations.remove(2).security_id;
    input.days[4].observations[1].raw_close = None;
    input.days[4].observations[1].amount_cny = None;
    let mut newcomer = input.pool[0].clone();
    newcomer.security_id = "TEST.000006.SZ".into();
    newcomer.confirmed_at = input.days[3].as_of;
    newcomer.evidence_hash = content_hash(&"synthetic-new-confirmation").unwrap();
    input.days[3].discovery.push(newcomer.security_id.clone());
    input.days[3].confirmed.push(newcomer);
    input.validate(&StateRules::baseline()).unwrap();
    let restored: StateInputs =
        serde_json::from_slice(&serde_json::to_vec(&input).unwrap()).unwrap();
    assert_eq!(content_hash(&restored.pool).unwrap(), frozen_hash);
    assert_eq!(restored.pool.len(), 5);
    assert!(restored.pool.iter().any(|m| m.security_id == missing));
    assert_eq!(restored.days[3].observations.len(), 4);
    assert_eq!(restored.days[3].confirmed.len(), 6);
    assert!(restored.days[4].observations[1].amount_cny.is_none());

    let absent_hash = input.content_hash(&StateRules::baseline()).unwrap();
    input.days[4].observations[1].amount_cny = Some("0".into());
    assert_ne!(
        input.content_hash(&StateRules::baseline()).unwrap(),
        absent_hash
    );
}

#[test]
fn unmapped_candidate_survives_without_a_prior_member_pool() {
    let mut input = fixture();
    input.pool.clear();
    input.prior_member_hash = None;
    input.prior_member_as_of = None;
    for day in &mut input.days {
        day.discovery.clear();
        day.confirmed.clear();
        day.observations.clear();
        day.independent_evidence = None;
    }
    let hash = input.content_hash(&StateRules::baseline()).unwrap();
    let restored: StateInputs =
        serde_json::from_value(serde_json::to_value(&input).unwrap()).unwrap();
    assert_eq!(restored.days.len(), 7);
    assert!(restored.days.iter().all(|d| d.candidate == Some(true)));
    assert!(restored.pool.is_empty());
    assert_eq!(
        restored.content_hash(&StateRules::baseline()).unwrap(),
        hash
    );
}

#[test]
fn mixed_provenance_and_invalid_source_identities_cannot_receive_a_hash() {
    let original = fixture();
    for location in ["pool", "discovery", "confirmed", "observation"] {
        let mut input = original.clone();
        match location {
            "pool" => input.pool[0].security_id = "000001.SZ".into(),
            "discovery" => input.days[0].discovery[0] = "000001.SZ".into(),
            "confirmed" => input.days[0].confirmed[0].security_id = "000001.SZ".into(),
            _ => input.days[0].observations[0].security_id = "000001.SZ".into(),
        }
        assert_rejected(&input, "context_conflict", "synthetic_namespace");
    }
    let mut mislabeled = original.clone();
    mislabeled.provenance = Provenance::Source;
    assert_rejected(&mislabeled, "invalid_schema", "code");
    for location in [
        "episode",
        "policy",
        "prior",
        "report",
        "episode_run",
        "feature",
        "member",
    ] {
        let mut input = original.clone();
        let malformed = "g".repeat(64);
        let field = match location {
            "episode" => {
                input.episode_id = malformed;
                "state_identity"
            }
            "policy" => {
                input.policy_hash = malformed;
                "state_identity"
            }
            "prior" => {
                input.prior_member_hash = Some(malformed);
                "state_identity"
            }
            "report" => {
                input.days[0].report_hash = malformed;
                "state_day"
            }
            "episode_run" => {
                input.days[0].episode_run_hash = malformed;
                "state_day"
            }
            "feature" => {
                input.days[0].observations[0].feature_hash = malformed;
                "state_feature_time"
            }
            _ => {
                input.pool[0].evidence_hash = malformed;
                "member_confirmation"
            }
        };
        assert_rejected(&input, "context_conflict", field);
    }
    let mut input = original.clone();
    input.days[1].report_id = input.days[0].report_id;
    assert_rejected(&input, "context_conflict", "state_day");
    input = original;
    input.days[0].episode_run_id = Uuid::nil();
    assert_rejected(&input, "context_conflict", "state_day");
}

fn extend_to_sessions(input: &mut StateInputs, sessions: usize) {
    // This bounded synthetic extension stays in ordinary November/December weekdays.
    while input.days.len() < sessions {
        let mut date = input.days.last().unwrap().session_date.succ_opt().unwrap();
        while matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
            date = date.succ_opt().unwrap();
        }
        let mut day = input.days.last().unwrap().clone();
        day.session_date = date;
        day.as_of = Utc.from_utc_datetime(&date.and_hms_opt(8, 0, 0).unwrap());
        day.report_id = Uuid::from_u128(1_000 + input.days.len() as u128);
        day.episode_run_id = Uuid::from_u128(2_000 + input.days.len() as u128);
        day.report_hash = content_hash(&("synthetic-report", date)).unwrap();
        day.episode_run_hash = content_hash(&("synthetic-episode-run", date)).unwrap();
        for observation in &mut day.observations {
            observation.available_at = day.as_of - Duration::minutes(55);
        }
        input.days.push(day);
    }
    input.calendar.to = input.days.last().unwrap().session_date.succ_opt().unwrap();
    input.calendar.days = (0..(input.calendar.to - input.calendar.from).num_days())
        .map(|i| {
            let date = input.calendar.from + Duration::days(i);
            (date, !matches!(date.weekday(), Weekday::Sat | Weekday::Sun))
        })
        .collect();
    input.calendar.source_content_hash = content_hash(&input.calendar.days).unwrap();
}

#[test]
fn registered_session_and_member_limits_accept_the_boundary_without_truncation() {
    let rules = StateRules::baseline();
    let mut input = fixture();
    extend_to_sessions(&mut input, rules.maximum_sessions);
    input.validate(&rules).unwrap();
    assert_eq!(input.days.len(), 21);
    extend_to_sessions(&mut input, rules.maximum_sessions + 1);
    assert_rejected(&input, "capacity_exceeded", "state_dimensions");

    input = fixture();
    input.pool = (0..rules.maximum_members)
        .map(|i| {
            let mut member = input.pool[0].clone();
            member.security_id = format!("TEST.{i:06}.SZ");
            member.core = i == 0;
            member
        })
        .collect();
    input.validate(&rules).unwrap();
    assert_eq!(input.pool.len(), rules.maximum_members);
    let mut extra = input.pool[0].clone();
    extra.security_id = format!("TEST.{:06}.SZ", rules.maximum_members);
    input.pool.push(extra);
    assert_rejected(&input, "capacity_exceeded", "state_dimensions");

    input = fixture();
    input.days[0].discovery = (0..rules.maximum_members)
        .map(|i| format!("TEST.{i:06}.SZ"))
        .collect();
    input.validate(&rules).unwrap();
    input.days[0].discovery.push("TEST.999999.SZ".into());
    assert_rejected(&input, "capacity_exceeded", "state_members");
}

#[test]
fn compact_byte_budget_counts_utf8_and_escaping_at_the_exact_boundary() {
    let input = fixture();
    let bytes = serde_json::to_vec(&input).unwrap().len();
    bounded_encoding(&input, bytes).unwrap();
    let error = bounded_encoding(&input, bytes - 1).unwrap_err();
    assert_eq!(
        (error.code.as_str(), error.field.as_str()),
        ("capacity_exceeded", "state_bytes")
    );
    let text = "合成证据\"\n";
    let bytes = serde_json::to_vec(text).unwrap().len();
    bounded_encoding(&text, bytes).unwrap();
    assert!(bounded_encoding(&text, bytes - 1).is_err());
}

#[test]
fn full_registered_observation_grid_is_retained_and_one_extra_is_rejected() {
    let rules = StateRules::baseline();
    let mut input = fixture();
    extend_to_sessions(&mut input, rules.maximum_sessions);
    for day in &mut input.days {
        let mut sample = day.observations[0].clone();
        // Missing features are valid explicit unknowns, even at the maximum grid.
        sample.raw_close = None;
        sample.adj_factor = None;
        sample.amount_cny = None;
        sample.amount_baseline_cny = None;
        sample.residual = None;
        sample.z = None;
        day.observations = (0..rules.maximum_members)
            .map(|i| {
                let mut observation = sample.clone();
                observation.security_id = format!("TEST.{i:06}.SZ");
                observation
            })
            .collect();
    }
    input.validate(&rules).unwrap();
    assert_eq!(
        input
            .days
            .iter()
            .map(|day| day.observations.len())
            .sum::<usize>(),
        rules.maximum_observations
    );
    let last = input.days.last_mut().unwrap();
    let mut extra = last.observations[0].clone();
    extra.security_id = "TEST.999999.SZ".into();
    last.observations.push(extra);
    assert_rejected(&input, "capacity_exceeded", "state_observations");
}
