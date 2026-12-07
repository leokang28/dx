use super::*;
use crate::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    comparison_trigger::ComparisonTriggerPolicy,
    outcome_access::OutcomeTarget,
    research_request::{ResearchComparison, ResearchMetric, ResearchResponse, ResearchTarget},
    validation_bootstrap::{ValidationBootstrapGroup, prepare_bootstrap_groups},
    validation_weighted_additive::{
        ValidationAdditiveKind, ValidationAdditiveRow, ValidationAdditiveSpec,
        ValidationAdditiveValue, ValidationPreparedAdditive, prepare_validation_additive,
    },
    validation_weighted_ranking::{
        ValidationPreparedWeightedRanking, ValidationWeightedRankingRow,
        prepare_validation_weighted_ranking,
    },
    validation_weighted_reliability::{
        ValidationPreparedWeightedReliability, ValidationWeightedReliabilityRow,
        prepare_validation_weighted_reliability,
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};
#[path = "validation_expanded_packet_tests.rs"]
mod expanded;
#[path = "validation_packet_interval_tests.rs"]
mod intervals;
fn ok() -> Result<()> {
    Ok(())
}
struct Inputs {
    frame: ValidationBootstrapGroups,
    additive: ValidationPreparedAdditive,
    ranking: ValidationPreparedWeightedRanking,
    reliability: ValidationPreparedWeightedReliability,
    visits: usize,
}
impl Inputs {
    fn new(n: usize, per_group: usize, scope: char) -> Self {
        let groups: Vec<_> = (0..n.div_ceil(per_group))
            .map(|g| ValidationBootstrapGroup {
                group_id: format!("{:064x}", g + 1),
                selected_rows: per_group.min(n - g * per_group),
            })
            .collect();
        let frame =
            prepare_bootstrap_groups(&scope.to_string().repeat(64), &groups, 0, 0, &ok).unwrap();
        let rows: Vec<_> = (0..n)
            .map(|ordinal| ValidationAdditiveRow {
                ordinal,
                group_index: ordinal / per_group,
                candidate: ValidationAdditiveValue::Finite { value: "0.125" },
                baseline: Some(ValidationAdditiveValue::Finite { value: "0.375" }),
            })
            .collect();
        let additive = prepare_validation_additive(
            &frame,
            ValidationAdditiveSpec {
                kind: ValidationAdditiveKind::AbsoluteError,
                applicable: true,
                paired: true,
            },
            &rows,
            frame.reference_visits(),
            0,
            &ok,
        )
        .unwrap();
        drop(rows);
        let policy = ComparisonTriggerPolicy::new(
            &ResearchTarget {
                horizon: 3,
                metric: ResearchMetric::Outcome {
                    target: OutcomeTarget::AnalysisPriceReturn,
                },
                response: ResearchResponse::Binary {
                    comparison: ResearchComparison::Ge,
                    threshold: "0.5".into(),
                },
            },
            &ComparisonThreshold {
                comparison: ResearchComparison::Ge,
                threshold: "0.5".into(),
            },
            None,
            &ComparisonRules::baseline(),
        )
        .unwrap();
        let rows: Vec<_> = (0..n)
            .map(|ordinal| ValidationWeightedRankingRow {
                ordinal,
                group_index: ordinal / per_group,
                score: if ordinal % 3 == 0 { "0.25" } else { "0.75" },
                positive: ordinal % 2 == 0,
            })
            .collect();
        let ranking = prepare_validation_weighted_ranking(
            &frame,
            &policy,
            &rows,
            additive.reference_visits(),
            additive.retained_bytes(),
            &ok,
        )
        .unwrap();
        drop(rows);
        let rows: Vec<_> = (0..n)
            .map(|ordinal| ValidationWeightedReliabilityRow {
                ordinal,
                group_index: ordinal / per_group,
                probability: if ordinal % 3 == 0 { "0.25" } else { "0.75" },
                positive: ordinal % 2 == 0,
            })
            .collect();
        let reliability = prepare_validation_weighted_reliability(
            &frame,
            true,
            &rows,
            ranking.reference_visits(),
            additive.retained_bytes() + ranking.retained_bytes(),
            &ok,
        )
        .unwrap();
        let visits = reliability.reference_visits();
        Self {
            frame,
            additive,
            ranking,
            reliability,
            visits,
        }
    }
    fn inputs(&self) -> [ValidationResamplingInput<'_>; 3] {
        [
            ValidationResamplingInput::Additive(&self.additive),
            ValidationResamplingInput::Ranking(&self.ranking),
            ValidationResamplingInput::Reliability(&self.reliability),
        ]
    }
    fn work(&self, kind: usize, batch_index: usize, seed: u64) -> ValidationResamplingWork<'_> {
        ValidationResamplingWork {
            groups: &self.frame,
            input: self.inputs()[kind],
            seed,
            batch_index,
        }
    }
    fn others(&self, work: &[ValidationResamplingWork<'_>]) -> usize {
        self.inputs()
            .iter()
            .filter(|input| !work.iter().any(|w| same_input(w.input, **input)))
            .map(|input| input.retained_bytes())
            .sum::<usize>()
            + 4096
    }
    fn packet(&self, work: &[ValidationResamplingWork<'_>]) -> ValidationResamplingPacket {
        prepare_validation_resampling_packet(work, self.visits, self.others(work), &ok).unwrap()
    }
}
fn encoded(v: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(v).unwrap()
}

#[test]
fn mixed_original_batches_preserve_complete_bytes_and_fixed_pages() {
    let f = Inputs::new(12, 4, 'a');
    let work = [
        f.work(0, 0, 1),
        f.work(1, 0, 1),
        f.work(2, 0, 1),
        f.work(0, 1, 1),
        f.work(1, 1, 1),
    ];
    let packet = f.packet(&work);
    assert_eq!(packet.batches(), 5);
    assert_eq!(packet.replicate_rows(), 5 * 32 * 12);
    assert_eq!(packet.pages().len(), 2);
    for (i, page) in packet.pages().iter().enumerate() {
        assert_eq!(page.ordinal(), i);
        assert_eq!(page.first_batch(), i * 4);
        assert_eq!(page.next_batch(), ((i + 1) * 4).min(5));
        assert_eq!(page.replicates(), if i == 0 { 128 } else { 32 });
        assert_eq!(page.content_hash().len(), 64);
    }
    for (original, w) in packet.pages().iter().flat_map(|p| p.batches()).zip(&work) {
        let held = f.others(&[*w]) + packet.retained_bytes();
        let direct = prepare_validation_resampling_batch(
            w.groups,
            w.input,
            w.seed,
            w.batch_index,
            f.visits,
            held,
            &ok,
        )
        .unwrap();
        assert_eq!(original.body().as_bytes(), encoded(&direct));
        assert_eq!(original.original_hash(), direct.content_hash());
        assert_eq!(original.coordinate().scope_hash, w.groups.scope_hash());
        assert_eq!(original.coordinate().input_hash, w.input.content_hash());
    }
}

#[test]
fn sixty_four_batches_fit_by_encoding_full_outputs_instead_of_retaining_all_workspaces() {
    let f = Inputs::new(128, 4, 'a');
    let work: Vec<_> = (0..64)
        .map(|i| f.work(0, i % 32, (i / 32) as u64))
        .collect();
    let first = prepare_validation_resampling_batch(
        &f.frame,
        work[0].input,
        0,
        0,
        f.visits,
        f.others(&work),
        &ok,
    )
    .unwrap();
    assert!(first.retained_bytes() * 32 > ValidationRules::baseline().maximum_frozen_bytes);
    drop(first);
    let packet = f.packet(&work);
    assert_eq!(packet.batches(), 64);
    assert_eq!(packet.pages().len(), 16);
    assert_eq!(packet.replicate_rows(), 64 * 32 * 128);
    assert!(packet.retained_bytes() < 16 * 1024 * 1024);
    assert_eq!(
        packet.pages().iter().map(|p| p.replicates()).sum::<usize>(),
        2048
    );
    for (i, original) in packet.pages().iter().flat_map(|p| p.batches()).enumerate() {
        assert_eq!(original.coordinate().batch_index, i % 32);
        assert_eq!(original.coordinate().seed, format!("{:016x}", i / 32));
        let body: serde_json::Value = serde_json::from_str(original.body()).unwrap();
        assert_eq!(body["entries"].as_array().unwrap().len(), 32);
        assert_eq!(body["first_replicate"], (i % 32) * 32);
        assert_eq!(body["next_replicate"], (i % 32 + 1) * 32);
    }
}

#[test]
fn empty_nonfinite_and_original_failure_bodies_are_not_filtered() {
    let empty = Inputs::new(0, 1, 'a');
    let work = [
        empty.work(0, 0, 1),
        empty.work(1, 0, 1),
        empty.work(2, 0, 1),
    ];
    let packet = empty.packet(&work);
    assert_eq!(packet.replicate_rows(), 0);
    assert_eq!(packet.pages()[0].replicates(), 96);
    for b in packet.pages()[0].batches() {
        let v: serde_json::Value = serde_json::from_str(b.body()).unwrap();
        assert_eq!(v["entries"].as_array().unwrap().len(), 32);
        assert!(
            v["entries"]
                .as_array()
                .unwrap()
                .iter()
                .all(|e| e["weighted_rows"] == 0)
        );
    }
    drop(packet);
    drop(empty);
    let f = Inputs::new(4, 2, 'b');
    let error = DomainError::new("numerical_failure", "original_value", "中文\n\\\"failure\"");
    let rows: Vec<_> = (0..4)
        .map(|ordinal| ValidationAdditiveRow {
            ordinal,
            group_index: ordinal / 2,
            candidate: ValidationAdditiveValue::NumericalFailure { error: &error },
            baseline: Some(ValidationAdditiveValue::PositiveInfinity),
        })
        .collect();
    let prepared = prepare_validation_additive(
        &f.frame,
        ValidationAdditiveSpec {
            kind: ValidationAdditiveKind::LogLoss,
            applicable: true,
            paired: true,
        },
        &rows,
        f.visits,
        f.inputs().iter().map(|i| i.retained_bytes()).sum(),
        &ok,
    )
    .unwrap();
    let work = [ValidationResamplingWork {
        groups: &f.frame,
        input: ValidationResamplingInput::Additive(&prepared),
        seed: 17,
        batch_index: 0,
    }];
    let other = f.inputs().iter().map(|i| i.retained_bytes()).sum::<usize>()
        + encoded(&rows).len()
        + encoded(&error).len();
    let packet =
        prepare_validation_resampling_packet(&work, prepared.reference_visits(), other, &ok)
            .unwrap();
    let direct = prepare_validation_resampling_batch(
        &f.frame,
        work[0].input,
        17,
        0,
        prepared.reference_visits(),
        other + packet.retained_bytes(),
        &ok,
    )
    .unwrap();
    assert_eq!(
        packet.pages()[0].batches()[0].body().as_bytes(),
        encoded(&direct)
    );
    assert!(
        packet.pages()[0].batches()[0]
            .body()
            .contains("original_value")
    );
    assert!(
        packet.pages()[0].batches()[0]
            .body()
            .contains("positive_infinity")
    );
}

#[test]
fn count_and_actual_row_work_limits_reject_before_mathematical_execution() {
    let f = Inputs::new(8192, 8192, 'a');
    let work: Vec<_> = (0..32).map(|i| f.work(0, i, 0)).collect();
    let p = preflight(&work, f.visits, f.others(&work), &ok).unwrap();
    assert_eq!(p.replicate_rows, MAXIMUM_PACKET_REPLICATE_ROWS);
    let mut too_much = work.clone();
    too_much.push(f.work(0, 0, 1));
    assert_eq!(
        preflight(&too_much, f.visits, f.others(&too_much), &ok)
            .err()
            .unwrap()
            .field,
        "validation_packet_rows"
    );
    assert_eq!(
        preflight(&[], f.visits, 0, &ok).err().unwrap().field,
        "validation_packet_batches"
    );
    let too_many = vec![f.work(0, 0, 0); 65];
    assert_eq!(
        preflight(&too_many, f.visits, 0, &ok).err().unwrap().field,
        "validation_packet_batches"
    );
    assert_eq!(
        BATCHES_PER_PAGE * ValidationRules::baseline().bootstrap_batch_size,
        ValidationRules::baseline().batch_size
    );
    assert_eq!(
        MAXIMUM_PACKET_REPLICATE_ROWS,
        ValidationRules::baseline().maximum_total_samples
            * ValidationRules::baseline().bootstrap_batch_size
    );
}

#[test]
fn shared_parent_memory_uses_actual_allocations_not_equal_content_roots() {
    let a = Inputs::new(8, 4, 'a');
    let b = Inputs::new(8, 4, 'a');
    assert_eq!(a.frame.content_hash(), b.frame.content_hash());
    assert_eq!(a.additive.content_hash(), b.additive.content_hash());
    let same = [a.work(0, 0, 0), a.work(0, 1, 0)];
    let shared = preflight(&same, a.visits, 0, &ok).unwrap();
    assert_eq!(
        shared.parents,
        a.frame.retained_bytes() + a.additive.retained_bytes()
    );
    let separate = [a.work(0, 0, 0), b.work(0, 1, 0)];
    let copies = preflight(&separate, a.visits + b.visits, 0, &ok).unwrap();
    assert_eq!(
        copies.parents,
        a.frame.retained_bytes()
            + a.additive.retained_bytes()
            + b.frame.retained_bytes()
            + b.additive.retained_bytes()
    );
    assert!(copies.parents > shared.parents);
}

#[test]
fn duplicate_batches_wrong_frames_and_invalid_batch_positions_are_rejected() {
    let f = Inputs::new(4, 2, 'a');
    let other = Inputs::new(4, 2, 'b');
    let visits = f.visits + other.visits;
    let one = f.work(0, 0, 0);
    assert_eq!(
        preflight(&[one, one], visits, 0, &ok).err().unwrap().field,
        "validation_packet_duplicate_batch"
    );
    assert!(preflight(&[f.work(0, 32, 0)], visits, 0, &ok).is_err());
    let wrong = ValidationResamplingWork {
        groups: &other.frame,
        ..one
    };
    assert_eq!(
        preflight(&[wrong], visits, 0, &ok).err().unwrap().field,
        "validation_packet_original_batch"
    );
    assert!(preflight(&[one, f.work(0, 0, 1)], visits, 0, &ok).is_ok());
    assert!(preflight(&[one, other.work(0, 0, 0)], visits, 0, &ok).is_ok());
}

#[test]
fn stable_identity_binds_order_scope_kind_seed_and_original_batch_not_budget_counters() {
    let f = Inputs::new(4, 2, 'a');
    let work = [f.work(0, 0, 0), f.work(1, 1, 0)];
    let p = f.packet(&work);
    let later = prepare_validation_resampling_packet(
        &work,
        f.visits + 19,
        f.others(&work) + p.retained_bytes(),
        &ok,
    )
    .unwrap();
    assert_eq!(encoded(&p), encoded(&later));
    assert_eq!(later.reference_visits(), p.reference_visits() + 19);
    for altered in [
        [work[1], work[0]],
        [f.work(0, 0, 1), work[1]],
        [f.work(2, 0, 0), work[1]],
        [f.work(0, 1, 0), work[1]],
    ] {
        let p2 = prepare_validation_resampling_packet(
            &altered,
            f.visits,
            f.others(&altered) + p.retained_bytes() + later.retained_bytes(),
            &ok,
        )
        .unwrap();
        assert_ne!(p2.ordered_work_hash(), p.ordered_work_hash());
        assert_ne!(p2.content_hash(), p.content_hash());
    }
}

#[test]
fn cumulative_visits_and_exact_shared_bytes_do_not_reset_at_packet_boundaries() {
    let f = Inputs::new(0, 1, 'a');
    let work = [f.work(0, 0, 0)];
    let held = f.others(&work);
    let packet = f.packet(&work);
    let original = encoded(&packet);
    let used = packet.reference_visits() - f.visits;
    drop(packet);
    let maximum = ValidationRules::baseline().maximum_visits;
    let exact = prepare_validation_resampling_packet(&work, maximum - used, held, &ok).unwrap();
    assert_eq!(exact.reference_visits(), maximum);
    assert_eq!(encoded(&exact), original);
    drop(exact);
    assert!(prepare_validation_resampling_packet(&work, maximum - used + 1, held, &ok).is_err());
    assert!(
        prepare_validation_resampling_packet(&work, f.additive.reference_visits() - 1, held, &ok)
            .is_err()
    );
    assert!(prepare_validation_resampling_packet(&work, usize::MAX, held, &ok).is_err());
    let (mut low, mut high) = (held, ValidationRules::baseline().maximum_frozen_bytes);
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if prepare_validation_resampling_packet(&work, f.visits, middle, &ok).is_ok() {
            low = middle
        } else {
            high = middle
        }
    }
    assert_eq!(
        encoded(&prepare_validation_resampling_packet(&work, f.visits, low, &ok).unwrap()),
        original
    );
    assert!(prepare_validation_resampling_packet(&work, f.visits, high, &ok).is_err());
    assert!(prepare_validation_resampling_packet(&work, f.visits, usize::MAX, &ok).is_err());
}

#[test]
fn cancellation_including_after_last_encoded_page_returns_no_partial_packet() {
    let f = Inputs::new(0, 1, 'a');
    let work = [
        f.work(0, 0, 0),
        f.work(1, 0, 0),
        f.work(2, 0, 0),
        f.work(0, 1, 0),
        f.work(0, 2, 0),
    ];
    let before = encoded(&(&f.frame, &f.additive, &f.ranking, &f.reliability));
    let calls = AtomicUsize::new(0);
    let packet = prepare_validation_resampling_packet(&work, f.visits, f.others(&work), &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        Ok::<_, DomainError>(())
    })
    .unwrap();
    let expected = encoded(&packet);
    drop(packet);
    let total = calls.load(Ordering::SeqCst);
    for stop in [0, 1, total / 4, total / 2, total - 2, total - 1] {
        let calls = AtomicUsize::new(0);
        let result =
            prepare_validation_resampling_packet(&work, f.visits, f.others(&work), &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(DomainError::new(
                        "cancelled",
                        "synthetic_packet",
                        "cancelled",
                    ))
                } else {
                    Ok(())
                }
            });
        assert_eq!(result.err().unwrap().code, "cancelled");
    }
    assert_eq!(
        encoded(&(&f.frame, &f.additive, &f.ranking, &f.reliability)),
        before
    );
    assert_eq!(encoded(&f.packet(&work)), expected);
}
