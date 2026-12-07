use super::*;
use chrono::Duration;

fn at(n: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(n, 0).unwrap()
}
fn source() -> ValidationHistoryCatalogSource {
    ValidationHistoryCatalogSource {
        source_index: 0,
        job_id: Uuid::from_u128(7),
        job_kind: "research_validation".into(),
        request_hash: "a".repeat(64),
        build_fingerprint: "b".repeat(64),
        registered_at: at(10),
        publications: vec![],
    }
}
fn receipt(ordinal: usize) -> ValidationHistoryCatalogReceipt {
    ValidationHistoryCatalogReceipt {
        ordinal,
        generation: 1 + ordinal as i64 / 256,
        committed_at: at(11 + ordinal as i64),
    }
}
#[test]
fn zero_partial_and_full_receipt_directories_preserve_all_original_coordinates() {
    for count in [0, 1, 255, 256, 257, 1024] {
        let mut s = source();
        assert_eq!(
            s.check_header(count, 1024, at(2000)).unwrap(),
            count as usize
        );
        for ordinal in 0..count as usize {
            s.append(receipt(ordinal), count as usize, at(2000))
                .unwrap();
        }
        s.finish(count as usize).unwrap();
        for (ordinal, r) in s.publications().iter().enumerate() {
            assert_eq!(r.ordinal(), ordinal);
            assert_eq!(r.generation(), 1 + ordinal as i64 / 256);
            assert_eq!(r.committed_at(), at(11 + ordinal as i64));
        }
        assert_eq!(s.job_kind(), "research_validation");
        assert_eq!(s.registered_at(), at(10));
    }
}
#[test]
fn invalid_header_or_declared_work_bounds_cannot_become_a_valid_empty_source() {
    for (checkpoint, total) in [(-1, 1), (0, 0), (2, 1), (0, 1025), (i32::MAX, i32::MAX)] {
        assert_eq!(
            source()
                .check_header(checkpoint, total, at(10))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
    }
    for fault in 0..7 {
        let mut s = source();
        match fault {
            0 => s.source_index = 262144,
            1 => s.job_id = Uuid::nil(),
            2 => s.job_kind = "input_capture".into(),
            3 => s.request_hash.pop().map(|_| ()).unwrap(),
            4 => s.build_fingerprint = "g".repeat(64),
            5 => s.registered_at += Duration::microseconds(1),
            _ => s.publications.push(receipt(0)),
        }
        assert_eq!(
            s.check_header(0, 1, at(10)).unwrap_err().code(),
            "context_conflict"
        );
    }
    let mut s = source();
    s.source_index = 262143;
    for kind in [
        "research_experiment",
        "research_comparison",
        "research_validation",
    ] {
        s.job_kind = kind.into();
        assert_eq!(s.check_header(0, 1, at(10)).unwrap(), 0);
    }
}
#[test]
fn omitted_duplicate_reordered_or_extra_receipts_reject_without_mutating_the_prefix() {
    let mut s = source();
    s.append(receipt(0), 3, at(20)).unwrap();
    assert!(s.finish(3).is_err());
    for ordinal in [0, 2, 3, usize::MAX] {
        assert!(
            s.append(
                ValidationHistoryCatalogReceipt {
                    ordinal,
                    generation: 1,
                    committed_at: at(12)
                },
                3,
                at(20)
            )
            .is_err()
        );
        assert_eq!(s.publications().len(), 1);
    }
    s.append(receipt(1), 3, at(20)).unwrap();
    s.append(receipt(2), 3, at(20)).unwrap();
    s.finish(3).unwrap();
    assert!(s.append(receipt(3), 3, at(20)).is_err());
    assert_eq!(s.publications().len(), 3);
}
#[test]
fn equal_clocks_are_valid_but_one_microsecond_or_nonpositive_generation_is_rejected() {
    let mut s = source();
    for ordinal in 0..2 {
        s.append(
            ValidationHistoryCatalogReceipt {
                ordinal,
                generation: 4,
                committed_at: at(10),
            },
            2,
            at(10),
        )
        .unwrap();
    }
    s.finish(2).unwrap();
    for (generation, clock) in [
        (0, at(10)),
        (-1, at(10)),
        (1, at(10) - Duration::microseconds(1)),
        (1, at(10) + Duration::microseconds(1)),
    ] {
        let mut s = source();
        assert!(
            s.append(
                ValidationHistoryCatalogReceipt {
                    ordinal: 0,
                    generation,
                    committed_at: clock
                },
                1,
                at(10)
            )
            .is_err()
        );
        assert!(s.publications().is_empty());
    }
    let mut s = source();
    s.append(receipt(0), 2, at(20)).unwrap();
    assert!(
        s.append(
            ValidationHistoryCatalogReceipt {
                ordinal: 1,
                generation: 2,
                committed_at: at(11) - Duration::microseconds(1)
            },
            2,
            at(20)
        )
        .is_err()
    );
    assert_eq!(s.publications().len(), 1);
}
