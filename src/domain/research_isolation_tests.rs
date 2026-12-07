use super::*;
use crate::domain::research_request::ResearchPartition;
use chrono::{Datelike, Duration};
fn at(day: u32) -> DateTime<Utc> {
    format!("2026-11-{day:02}T08:00:00Z").parse().unwrap()
}
fn fixture() -> (ResearchPartitions, ResearchIsolation, CalendarSnapshot) {
    let partition = |start, end| ResearchPartition {
        start: at(start),
        end: at(end),
        label_read_as_of: at(end),
    };
    let parts = ResearchPartitions {
        train: partition(13, 17),
        tune: partition(17, 20),
        calibration: partition(20, 25),
        test: partition(25, 30),
    };
    let from = NaiveDate::from_ymd_opt(2026, 11, 1).unwrap();
    let to = NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
    let days = (0..(to - from).num_days())
        .map(|i| {
            let day = from + Duration::days(i);
            (day, day.weekday().number_from_monday() <= 5)
        })
        .collect();
    (
        parts,
        ResearchIsolation {
            embargo_sessions: 0,
            time_block_sessions: 5,
        },
        CalendarSnapshot {
            version: "synthetic-isolation-calendar".into(),
            source: "synthetic".into(),
            observed_at: at(13),
            from,
            to,
            source_content_hash: content_hash(&days).unwrap(),
            days,
        },
    )
}
fn sample(
    id: usize,
    day: u32,
    end: Option<DateTime<Utc>>,
    parts: &ResearchPartitions,
) -> ResearchInformationInterval {
    let stage = parts.stage_at(at(day)).unwrap();
    ResearchInformationInterval {
        sample_id: content_hash(&("synthetic-interval", id)).unwrap(),
        trigger_at: at(day),
        population_member: true,
        label_hash: stage.map(|_| "a".repeat(64)),
        label_read_as_of: stage.map(|s| parts.partition(s).label_read_as_of),
        actual_label_end: end,
        temporal_eligible: stage
            .is_some_and(|s| end.is_some_and(|end| end <= parts.partition(s).label_read_as_of)),
    }
}
fn calculate(
    parts: &ResearchPartitions,
    policy: &ResearchIsolation,
    calendar: &CalendarSnapshot,
    rows: &[ResearchInformationInterval],
) -> ResearchIsolationLedger {
    isolate_samples(parts, policy, calendar, rows, &ResearchRules::baseline()).unwrap()
}
fn by_id<'a>(
    result: &'a ResearchIsolationLedger,
    row: &ResearchInformationInterval,
) -> &'a ResearchIsolatedSample {
    result
        .samples
        .iter()
        .find(|r| r.interval.sample_id == row.sample_id)
        .unwrap()
}

#[test]
fn actual_end_not_nominal_horizon_controls_purging_including_equal_boundary() {
    let (parts, policy, calendar) = fixture();
    let rows = vec![
        sample(0, 13, Some(at(16)), &parts),
        sample(1, 13, Some(at(17) - Duration::microseconds(1)), &parts),
        sample(2, 13, Some(at(17)), &parts),
        sample(3, 13, Some(at(20)), &parts),
    ];
    let result = calculate(&parts, &policy, &calendar, &rows);
    assert_eq!(result.samples.len(), 4);
    for row in &rows[..2] {
        assert!(by_id(&result, row).partition_eligible);
    }
    for row in &rows[2..] {
        let isolated = by_id(&result, row);
        assert!(!isolated.partition_eligible);
        assert_eq!(isolated.purged_at, Some(at(17)));
        assert!(
            isolated
                .reasons
                .contains(&ResearchIsolationReason::PurgedNextPartition)
        );
    }
    // Equal endpoint is temporally mature but remains unsafe for the next partition.
    assert!(rows[2].temporal_eligible);
    assert!(!rows[3].temporal_eligible);
    assert!(
        by_id(&result, &rows[3])
            .reasons
            .contains(&ResearchIsolationReason::LabelNotTemporal)
    );
}

#[test]
fn embargo_counts_exchange_sessions_across_weekends_for_every_stage() {
    let (parts, mut policy, calendar) = fixture();
    policy.embargo_sessions = 2;
    let rows = vec![
        sample(0, 13, Some(at(16)), &parts),
        sample(1, 16, Some(at(16) + Duration::hours(1)), &parts),
        sample(2, 17, Some(at(18)), &parts),
        sample(3, 19, Some(at(19)), &parts),
        sample(4, 20, Some(at(23)), &parts),
        sample(5, 25, Some(at(26)), &parts),
        sample(6, 27, Some(at(27)), &parts),
    ];
    let result = calculate(&parts, &policy, &calendar, &rows);
    assert_eq!(
        result.embargo_dates[&ResearchStage::Train],
        vec![at(13).date_naive(), at(16).date_naive()]
    );
    assert_eq!(
        result.embargo_dates[&ResearchStage::Calibration],
        vec![at(20).date_naive(), at(23).date_naive()]
    );
    for index in [0, 1, 2, 4, 5] {
        assert!(
            by_id(&result, &rows[index])
                .reasons
                .contains(&ResearchIsolationReason::EmbargoSession)
        );
    }
    for index in [3, 6] {
        assert!(by_id(&result, &rows[index]).partition_eligible);
    }
    assert_eq!(result.samples.len(), rows.len());
}

#[test]
fn unknown_outside_population_and_outside_partitions_are_retained_independently() {
    let (parts, policy, calendar) = fixture();
    let mut rows = vec![
        sample(0, 13, None, &parts),
        sample(1, 12, None, &parts),
        sample(2, 13, Some(at(16)), &parts),
    ];
    rows[2].population_member = false;
    let result = calculate(&parts, &policy, &calendar, &rows);
    assert_eq!(result.samples.len(), 3);
    assert!(
        by_id(&result, &rows[0])
            .reasons
            .contains(&ResearchIsolationReason::UnknownLabelEnd)
    );
    assert!(
        by_id(&result, &rows[1])
            .reasons
            .contains(&ResearchIsolationReason::OutsidePartitions)
    );
    assert_eq!(
        by_id(&result, &rows[2]).reasons,
        vec![ResearchIsolationReason::OutsidePopulation]
    );
    assert!(result.samples.iter().all(|row| !row.partition_eligible));
    rows.reverse();
    assert_eq!(
        result.content_hash,
        calculate(&parts, &policy, &calendar, &rows).content_hash
    );
    let empty = calculate(&parts, &policy, &calendar, &[]);
    assert!(empty.samples.is_empty());
    assert_eq!(empty.embargo_dates.len(), 4);
}

#[test]
fn insufficient_calendar_is_a_capability_error_and_zero_embargo_is_explicit() {
    let (parts, mut policy, mut calendar) = fixture();
    policy.embargo_sessions = 2;
    calendar.to = NaiveDate::from_ymd_opt(2026, 11, 26).unwrap();
    calendar.days.retain(|day, _| *day < calendar.to);
    calendar.source_content_hash = content_hash(&calendar.days).unwrap();
    assert_eq!(
        isolate_samples(&parts, &policy, &calendar, &[], &ResearchRules::baseline())
            .unwrap_err()
            .code,
        "capability_missing"
    );
    policy.embargo_sessions = 0;
    assert!(
        calculate(&parts, &policy, &calendar, &[])
            .embargo_dates
            .values()
            .all(Vec::is_empty)
    );
    let closed = sample(0, 14, Some(at(16)), &parts);
    assert_eq!(
        isolate_samples(
            &parts,
            &policy,
            &calendar,
            &[closed],
            &ResearchRules::baseline()
        )
        .unwrap_err()
        .field,
        "research_trigger_calendar"
    );
}

#[test]
fn contradictory_clocks_duplicate_ids_and_oversized_ledgers_are_rejected() {
    let (parts, policy, calendar) = fixture();
    let row = sample(0, 13, Some(at(16)), &parts);
    for case in 0..5 {
        let mut changed = row.clone();
        match case {
            0 => changed.label_read_as_of = Some(at(18)),
            1 => changed.actual_label_end = Some(at(12)),
            2 => changed.actual_label_end = None,
            3 => changed.label_hash = None,
            _ => changed.trigger_at += Duration::nanoseconds(1),
        }
        assert!(
            isolate_samples(
                &parts,
                &policy,
                &calendar,
                &[changed],
                &ResearchRules::baseline()
            )
            .is_err(),
            "{case}"
        );
    }
    assert!(
        isolate_samples(
            &parts,
            &policy,
            &calendar,
            &[row.clone(), row.clone()],
            &ResearchRules::baseline()
        )
        .is_err()
    );
    let oversized = vec![row; ResearchRules::baseline().maximum_samples + 1];
    assert_eq!(
        isolate_samples(
            &parts,
            &policy,
            &calendar,
            &oversized,
            &ResearchRules::baseline()
        )
        .unwrap_err()
        .code,
        "capacity_exceeded"
    );
}
