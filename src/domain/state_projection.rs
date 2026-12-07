//! Project complete sealed confirmations, preserving expiration and excluded identities.
use super::{
    error::{DomainError, Result},
    market_features::SecurityFeature,
    market_rules::CalendarSnapshot,
    member_pools::{Confirmation, ConfirmationBasis, confirmation_active},
    member_rules::MemberRules,
    member_state::{MemberRole, MemberState},
    policy::content_hash,
    state_inputs::{StateMember, StateSecurityInput},
    state_rules::StateRules,
};
use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatePoolExclusion {
    pub security_id: String,
    pub reasons: Vec<String>,
}
/// Original state projection. The exploratory report cutoff is separate from actual receipt evidence.
pub fn project_market_feature(
    f: &SecurityFeature,
    hash: String,
    available_at: DateTime<Utc>,
) -> StateSecurityInput {
    let residual = f.residuals.iter().find(|r| r.date == f.session_date);
    let current = f
        .price_context
        .current
        .as_ref()
        .filter(|p| p.date == f.session_date);
    // These are sealed exploratory features; receipt timestamps are not backdated.
    let accepted = f.source_status == "accepted";
    StateSecurityInput {
        security_id: f.security_id.clone(),
        available_at,
        feature_hash: hash,
        raw_close: current.filter(|_| accepted).map(|p| p.raw_close.clone()),
        adj_factor: current
            .filter(|_| accepted)
            .and_then(|p| p.adj_factor.clone()),
        amount_cny: if accepted {
            f.activity.current_amount.clone()
        } else {
            None
        },
        amount_baseline_cny: if matches!(f.activity.status.as_str(), "normal" | "anomaly") {
            f.activity.median_amount.clone()
        } else {
            None
        },
        residual: residual
            .filter(|r| accepted && r.fit.is_some())
            .and_then(|r| r.residual.clone()),
        z: residual
            .filter(|r| accepted && r.fit.is_some())
            .and_then(|r| r.z.clone()),
    }
}

fn conflict() -> DomainError {
    DomainError::new(
        "context_conflict",
        "state_confirmations",
        "sealed confirmation chronology or membership differs",
    )
}
fn end(c: &Confirmation, calendar: &CalendarSnapshot) -> Result<Option<DateTime<Utc>>> {
    let start = match &c.basis {
        ConfirmationBasis::CoreBusiness { validity, .. } => return Ok(validity.valid_to),
        ConfirmationBasis::CoreNews { published_at, .. } => published_at
            .with_timezone(&chrono_tz::Asia::Shanghai)
            .date_naive(),
        ConfirmationBasis::Responsive { session_date, .. } => *session_date,
    };
    // Confirmations remain active through age=20; the 21st following session expires them.
    Ok(calendar
        .days
        .range((std::ops::Bound::Excluded(start), std::ops::Bound::Unbounded))
        .filter(|(_, open)| **open)
        .nth(usize::from(MemberRules::baseline().member_max_age_sessions))
        .map(|(date, _)| {
            chrono_tz::Asia::Shanghai
                .from_local_datetime(&date.and_hms_opt(15, 0, 0).expect("close"))
                .single()
                .expect("Shanghai")
                .with_timezone(&Utc)
        }))
}
fn union_end(
    confirmations: &[&Confirmation],
    calendar: &CalendarSnapshot,
) -> Result<Option<DateTime<Utc>>> {
    let mut latest = None;
    for c in confirmations {
        let Some(t) = end(c, calendar)? else {
            return Ok(None);
        };
        latest = Some(latest.map_or(t, |old: DateTime<Utc>| old.max(t)));
    }
    Ok(latest)
}
pub fn project_confirmed(
    members: &[MemberState],
    source_as_of: DateTime<Utc>,
    as_of: DateTime<Utc>,
    calendar: &CalendarSnapshot,
) -> Result<(Vec<StateMember>, Vec<StatePoolExclusion>)> {
    calendar.validate()?;
    super::time::validate_timestamp(source_as_of, "member_source_as_of")?;
    super::time::validate_timestamp(as_of, "member_as_of")?;
    if source_as_of > as_of {
        return Err(conflict());
    }
    if members.len() > StateRules::baseline().maximum_members
        || members.iter().map(|m| m.confirmations.len()).sum::<usize>() > 200000
    {
        return Err(DomainError::new(
            "capacity_exceeded",
            "state_confirmations",
            "at most 10000 members and 200000 confirmations per source",
        ));
    }
    let mut ids = BTreeSet::new();
    let mut included = Vec::new();
    let mut excluded = Vec::new();
    let date = as_of.with_timezone(&chrono_tz::Asia::Shanghai).date_naive();
    for m in members {
        if !ids.insert(&m.security_id)
            || m.confirmations
                .iter()
                .any(|c| c.confirmed_at > source_as_of)
            || ((m.membership == MemberRole::Candidate) != m.confirmations.is_empty())
        {
            return Err(conflict());
        }
        let mut active = Vec::new();
        let mut reasons = Vec::new();
        let mut proofs = BTreeSet::new();
        for c in &m.confirmations {
            if !proofs.insert(content_hash(c)?) {
                return Err(conflict());
            }
            match confirmation_active(
                c,
                as_of,
                date,
                calendar,
                MemberRules::baseline().member_max_age_sessions,
            )? {
                Ok(()) => active.push(c),
                Err(reason) => reasons.push(reason),
            }
        }
        if active.is_empty() {
            if reasons.is_empty() {
                reasons.push("no_independent_confirmation".into());
            }
            reasons.sort();
            reasons.dedup();
            excluded.push(StatePoolExclusion {
                security_id: m.security_id.clone(),
                reasons,
            });
            continue;
        }
        let core = active
            .iter()
            .copied()
            .filter(|c| !matches!(c.basis, ConfirmationBasis::Responsive { .. }))
            .collect::<Vec<_>>();
        included.push(StateMember {
            security_id: m.security_id.clone(),
            confirmed_at: active
                .iter()
                .map(|c| c.confirmed_at)
                .min()
                .expect("nonempty"),
            valid_until: union_end(&active, calendar)?,
            core: !core.is_empty(),
            core_valid_until: if core.is_empty() {
                None
            } else {
                union_end(&core, calendar)?
            },
            evidence_hash: content_hash(&active)?,
        });
    }
    included.sort_by(|a, b| a.security_id.cmp(&b.security_id));
    excluded.sort_by(|a, b| a.security_id.cmp(&b.security_id));
    Ok((included, excluded))
}

/// Union complete frozen calendar windows without dropping the early confirmation history.
pub fn merge_calendars(calendars: &[&CalendarSnapshot]) -> Result<CalendarSnapshot> {
    if calendars.is_empty() || calendars.len() > StateRules::baseline().maximum_sessions {
        return Err(conflict());
    }
    let mut merged = calendars[0].clone();
    for calendar in calendars {
        calendar.validate()?;
        if calendar.source != merged.source {
            return Err(conflict());
        }
        merged.from = merged.from.min(calendar.from);
        merged.to = merged.to.max(calendar.to);
        merged.observed_at = merged.observed_at.max(calendar.observed_at);
        if (merged.to - merged.from).num_days() > 400 {
            return Err(DomainError::new(
                "capacity_exceeded",
                "state_calendar",
                "merged natural-date coverage exceeds 400 days",
            ));
        }
        for (date, open) in &calendar.days {
            if merged
                .days
                .insert(*date, *open)
                .is_some_and(|old| old != *open)
            {
                return Err(conflict());
            }
        }
    }
    merged.version = "m3-state-calendar-union-v1".into();
    merged.source_content_hash = content_hash(&merged.days)?;
    merged.validate()?;
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Datelike, Duration, NaiveDate};
    fn calendar(from: &str, to: &str) -> CalendarSnapshot {
        let from: NaiveDate = from.parse().unwrap();
        let to: NaiveDate = to.parse().unwrap();
        let days = (0..(to - from).num_days())
            .map(|n| {
                let d = from + Duration::days(n);
                (d, d.weekday().number_from_monday() <= 5)
            })
            .collect();
        CalendarSnapshot {
            version: "synthetic-v1".into(),
            source: "synthetic".into(),
            observed_at: "2026-11-01T08:00:00Z".parse().unwrap(),
            from,
            to,
            source_content_hash: content_hash(&days).unwrap(),
            days,
        }
    }
    fn member(confirmations: Vec<Confirmation>) -> MemberState {
        serde_json::from_value(serde_json::json!({"security_id":"TEST.000001.SZ","membership":"core","discovered":true,"confirmations":confirmations,"reasons":[],"strength":{"security_id":"TEST.000001.SZ","status":"unknown","reasons":[],"own":{"security_id":"TEST.000001.SZ"},"peers":[],"missing_peers":[],"denominator":0}})).unwrap()
    }
    fn news(time: &str) -> Confirmation {
        let t = time.parse().unwrap();
        Confirmation {
            confirmed_at: t,
            basis: ConfirmationBasis::CoreNews {
                link_id: "a".repeat(64),
                published_at: t,
            },
        }
    }
    #[test]
    fn appending_a_rolling_calendar_cannot_remove_the_initial_confirmed_member() {
        let first = calendar("2026-11-18", "2026-11-21");
        let last = calendar("2026-11-20", "2026-11-24");
        let known = "2026-11-19T08:00:00Z".parse().unwrap();
        let freeze = "2026-11-20T08:00:00Z".parse().unwrap();
        let members = vec![member(vec![news("2026-11-19T07:00:00Z")])];
        assert_eq!(
            project_confirmed(&members, known, freeze, &first)
                .unwrap()
                .0
                .len(),
            1
        );
        assert!(
            project_confirmed(&members, known, freeze, &last)
                .unwrap()
                .0
                .is_empty()
        );
        let merged = merge_calendars(&[&first, &last]).unwrap();
        assert_eq!(
            project_confirmed(&members, known, freeze, &merged)
                .unwrap()
                .0
                .len(),
            1
        );
        assert_eq!(merged.from, first.from);
        assert_eq!(merged.to, last.to);
        let mut conflict = last.clone();
        conflict.days.insert("2026-11-20".parse().unwrap(), false);
        conflict.source_content_hash = content_hash(&conflict.days).unwrap();
        assert!(merge_calendars(&[&first, &conflict]).is_err());
    }
    #[test]
    fn core_and_membership_expirations_are_separate_and_future_proofs_are_rejected() {
        let cal = calendar("2026-11-01", "2026-12-15");
        let known = "2026-11-19T08:00:00Z".parse().unwrap();
        let freeze = "2026-11-20T08:00:00Z".parse().unwrap();
        let mut m = member(vec![
            news("2026-11-02T07:00:00Z"),
            Confirmation {
                confirmed_at: known,
                basis: ConfirmationBasis::Responsive {
                    validation_hash: "b".repeat(64),
                    session_date: "2026-11-19".parse().unwrap(),
                },
            },
        ]);
        let (pool, excluded) = project_confirmed(&[m.clone()], known, freeze, &cal).unwrap();
        assert!(excluded.is_empty());
        assert!(pool[0].core);
        assert!(pool[0].valid_until.is_none());
        assert_eq!(
            pool[0].core_valid_until,
            Some("2026-12-01T07:00:00Z".parse().unwrap())
        );
        m.confirmations[1].confirmed_at = freeze;
        assert!(project_confirmed(&[m], known, freeze, &cal).is_err());
    }
    #[test]
    fn expired_unmapped_candidates_remain_explicit_exclusions() {
        let cal = calendar("2026-11-01", "2026-12-15");
        let known = "2026-11-02T08:00:00Z".parse().unwrap();
        let at = "2026-12-02T08:00:00Z".parse().unwrap();
        let m = member(vec![news("2026-11-02T07:00:00Z")]);
        let (pool, excluded) = project_confirmed(&[m], known, at, &cal).unwrap();
        assert!(pool.is_empty());
        assert_eq!(excluded[0].reasons, ["confirmation_expired"]);
    }
}
