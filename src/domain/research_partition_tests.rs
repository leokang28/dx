use super::*;
use crate::domain::research_request::tests::fixture;
use chrono::Duration;

fn trigger(index: usize, at: DateTime<Utc>) -> ResearchTrigger {
    ResearchTrigger {
        sample_id: content_hash(&("synthetic-partition-sample", index)).unwrap(),
        trigger_at: at,
    }
}

#[test]
fn exact_touching_boundaries_assign_once_and_freeze_each_stages_read_cutoff() {
    let request = fixture();
    let parts = &request.partitions;
    let mut rows = Vec::new();
    for (index, stage) in ResearchStage::ALL.into_iter().enumerate() {
        let part = parts.partition(stage);
        rows.push(trigger(index * 2, part.start));
        rows.push(trigger(index * 2 + 1, part.end - Duration::microseconds(1)));
        assert_eq!(parts.stage_at(part.start).unwrap(), Some(stage));
        assert_eq!(
            parts
                .stage_at(part.end - Duration::microseconds(1))
                .unwrap(),
            Some(stage)
        );
    }
    rows.push(trigger(8, parts.train.start - Duration::microseconds(1)));
    rows.push(trigger(9, parts.test.end));
    let result = partition_samples(parts, &rows, &request.rules).unwrap();
    assert_eq!(result.assignments.len(), 10);
    assert_eq!(result.outside_registered_intervals, 2);
    assert!(
        result
            .counts
            .iter()
            .all(|count| count.registered_samples == 2)
    );
    for assignment in &result.assignments {
        if let ResearchPartitionMembership::Assigned {
            stage,
            label_read_as_of,
        } = assignment.membership
        {
            assert_eq!(label_read_as_of, parts.partition(stage).label_read_as_of);
            assert!(assignment.trigger.trigger_at < parts.partition(stage).end);
        }
    }
    rows.reverse();
    assert_eq!(
        result,
        partition_samples(parts, &rows, &request.rules).unwrap()
    );
}

#[test]
fn gaps_and_empty_stages_remain_in_the_complete_ledger() {
    let mut request = fixture();
    request.partitions.tune.start += Duration::days(1);
    let gap = request.partitions.train.end;
    let rows = [trigger(0, gap), trigger(1, request.partitions.test.start)];
    let result = partition_samples(&request.partitions, &rows, &request.rules).unwrap();
    assert_eq!(
        result
            .counts
            .iter()
            .map(|count| count.registered_samples)
            .collect::<Vec<_>>(),
        [0, 0, 0, 1]
    );
    assert_eq!(result.outside_registered_intervals, 1);
    assert_eq!(
        result.assignments[0].membership,
        ResearchPartitionMembership::OutsideRegisteredIntervals {}
    );
    let empty = partition_samples(&request.partitions, &[], &request.rules).unwrap();
    assert_eq!(empty.counts.len(), 4);
    assert!(
        empty
            .counts
            .iter()
            .all(|count| count.registered_samples == 0)
    );
    assert!(empty.assignments.is_empty());
}

#[test]
fn final_test_cannot_be_calibration_and_clock_precision_is_enforced() {
    let original = fixture();
    let at = original.partitions.test.start;
    let rows = [trigger(0, at)];
    let mut reused = original.clone();
    reused.partitions.calibration = reused.partitions.test.clone();
    assert!(partition_samples(&reused.partitions, &rows, &reused.rules).is_err());
    let mut reversed = original.clone();
    std::mem::swap(
        &mut reversed.partitions.train,
        &mut reversed.partitions.tune,
    );
    assert!(partition_samples(&reversed.partitions, &rows, &reversed.rules).is_err());
    let mut future_cutoff = original.clone();
    future_cutoff.partitions.train.label_read_as_of += Duration::microseconds(1);
    assert!(partition_samples(&future_cutoff.partitions, &rows, &future_cutoff.rules).is_err());
    let too_precise = [trigger(0, at + Duration::nanoseconds(1))];
    assert_eq!(
        partition_samples(&original.partitions, &too_precise, &original.rules)
            .unwrap_err()
            .code,
        "invalid_timestamp"
    );
}

#[test]
fn identities_and_capacity_reject_duplicates_or_truncation() {
    let request = fixture();
    let row = trigger(0, request.partitions.train.start);
    let duplicate = [
        row.clone(),
        ResearchTrigger {
            trigger_at: request.partitions.test.start,
            ..row.clone()
        },
    ];
    assert_eq!(
        partition_samples(&request.partitions, &duplicate, &request.rules)
            .unwrap_err()
            .field,
        "research_partition_sample_id"
    );
    let too_many = vec![row; request.rules.maximum_samples + 1];
    assert_eq!(
        partition_samples(&request.partitions, &too_many, &request.rules)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    let invalid = [ResearchTrigger {
        sample_id: "not-a-digest".into(),
        trigger_at: request.partitions.train.start,
    }];
    assert!(partition_samples(&request.partitions, &invalid, &request.rules).is_err());
}

#[test]
fn assignments_only_depend_on_frozen_triggers_rules_and_partitions() {
    let mut request = fixture();
    let rows = [trigger(0, request.partitions.train.start)];
    let original = partition_samples(&request.partitions, &rows, &request.rules).unwrap();
    request.histories[0].as_of += Duration::days(100);
    request.outcome_version_ids.clear();
    request.track = crate::domain::research_request::ResearchTrack::Detector;
    assert_eq!(
        original,
        partition_samples(&request.partitions, &rows, &request.rules).unwrap()
    );
    request.partitions.test.label_read_as_of += Duration::days(1);
    let changed = partition_samples(&request.partitions, &rows, &request.rules).unwrap();
    assert_eq!(original.assignments, changed.assignments);
    assert_ne!(original.content_hash, changed.content_hash);
}
