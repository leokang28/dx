//! Synthetic numeric/dependency references; original label/isolation algorithms remain in use.
use super::*;
use crate::domain::{
    comparison_cohorts::tests::{Case, case, parts},
    comparison_scaling::tests::{fit, identify, inputs, value},
    research_capabilities::{ResearchBaseline, ResearchFeatureFamily},
    research_dependencies::ResearchDependencyInput,
    research_request::ResearchTrack,
};

pub(crate) fn label(c: &mut Case, raw: &str) {
    let id = c.isolation.interval.sample_id.clone();
    let l = c.label.as_mut().unwrap();
    l.value = Some(ResearchLabelValue::Continuous { value: raw.into() });
    l.content_hash = l.fingerprint().unwrap();
    c.isolate(true);
    c.isolation.interval.sample_id = id;
}
pub(crate) fn stage(c: &mut Case, s: ResearchStage) {
    let id = c.isolation.interval.sample_id.clone();
    c.parts = parts(s);
    c.isolate(true);
    c.isolation.interval.sample_id = id;
}
pub(crate) fn dependencies(cases: &[Case]) -> Vec<ResearchDependencySample> {
    cases
        .iter()
        .enumerate()
        .map(|(i, c)| ResearchDependencySample {
            input: ResearchDependencyInput {
                sample_id: c.isolation.interval.sample_id.clone(),
                snapshot_id: content_hash(&("synthetic-statistics-snapshot", i)).unwrap(),
            },
            groups: [
                ResearchDependencyKind::Lineage,
                ResearchDependencyKind::Security,
                ResearchDependencyKind::TimeBlock,
            ]
            .into_iter()
            .map(|kind| {
                (
                    kind,
                    content_hash(&("synthetic-axis", kind, i % 3)).unwrap(),
                )
            })
            .collect(),
            combined_group_id: content_hash(&("synthetic-combined", i % 3)).unwrap(),
            partition_eligible: c.isolation.partition_eligible,
            cross_partition_overlaps: vec![],
        })
        .collect()
}
pub(crate) fn rows<'a>(
    cases: &'a [Case],
    deps: &'a [ResearchDependencySample],
    offset: usize,
) -> Vec<ComparisonStatisticsInput<'a>> {
    cases
        .iter()
        .zip(deps)
        .enumerate()
        .map(|(i, (c, dep))| ComparisonStatisticsInput {
            sample: ComparisonScalingInput {
                ordinal: offset + i,
                row: crate::domain::comparison_scaling::tests::row(c),
            },
            dependency: dep,
        })
        .collect()
}
fn context<'a>(
    schema: &'a ComparisonModelSchema,
    scaler: &'a ComparisonScaler,
    target: &'a ResearchTarget,
    n: usize,
    rules: &'a ComparisonRules,
) -> ComparisonStatisticsContext<'a> {
    ComparisonStatisticsContext {
        schema,
        scaler,
        target,
        expected_samples: n,
        rules,
    }
}
pub(crate) fn run(cases: &[Case], model: ResearchBaseline) -> Result<ComparisonStatistics> {
    let template = case(&[]);
    let c = cases.first().unwrap_or(&template);
    let scaler = fit(cases, model, ResearchTrack::Detector, 256)?;
    let deps = dependencies(cases);
    let rules = ComparisonRules::baseline();
    let ctx = context(
        &c.schema,
        &scaler,
        &c.label.as_ref().unwrap().target,
        cases.len(),
        &rules,
    );
    let mut builder = ComparisonStatisticsBuilder::new(ctx)?;
    for (batch, chunk) in cases.chunks(256).enumerate() {
        let offset = batch * 256;
        let b = calculate_statistics_batch(
            ctx,
            batch,
            &rows(chunk, &deps[offset..offset + chunk.len()], offset),
            &c.sources,
        )?;
        builder.accept(&b)?;
    }
    builder.finish()
}

#[test]
fn comparison_statistics_hand_computed_matrices_keep_train_and_tune_separate() {
    let mut cases = inputs(&["-2", "6", "4", "100", "200"]);
    for (c, y) in cases.iter_mut().zip(["1", "3", "2", "999", "888"]) {
        label(c, y);
    }
    stage(&mut cases[2], ResearchStage::Tune);
    stage(&mut cases[3], ResearchStage::Calibration);
    stage(&mut cases[4], ResearchStage::Test);
    let actual = run(&cases, ResearchBaseline::B1).unwrap();
    assert_eq!(actual.registered_samples, 5);
    let tr = &actual.training;
    assert_eq!(
        (
            tr.eligible_samples,
            tr.sample_count,
            tr.combined_groups.len()
        ),
        (2, 2, 2)
    );
    assert_eq!(tr.sum_x, ["0", "0", "0", "0"]);
    assert_eq!(
        (&*tr.sum_y, &*tr.sum_xx[0][0], &*tr.sum_xy[0], &*tr.sum_yy),
        ("4", "0.5", "1", "10")
    );
    assert_eq!(tr.positive_samples, None);
    let tu = &actual.tuning;
    assert_eq!((tu.eligible_samples, tu.sample_count), (1, 1));
    assert_eq!(
        (
            &*tu.sum_x[0],
            &*tu.sum_y,
            &*tu.sum_xx[0][0],
            &*tu.sum_xy[0],
            &*tu.sum_yy
        ),
        ("0.25", "2", "0.0625", "0.5", "4")
    );
}

#[test]
fn comparison_statistics_future_extreme_values_and_labels_do_not_enter_arithmetic() {
    let mut cases = inputs(&["-2", "6", "4", "100", "200"]);
    for c in &mut cases {
        label(c, "1");
    }
    stage(&mut cases[2], ResearchStage::Tune);
    stage(&mut cases[3], ResearchStage::Calibration);
    stage(&mut cases[4], ResearchStage::Test);
    let before = run(&cases, ResearchBaseline::B1).unwrap();
    for c in &mut cases[3..] {
        value(c, 0, &Decimal::MAX.to_string());
        label(c, &Decimal::MAX.to_string());
    }
    let after = run(&cases, ResearchBaseline::B1).unwrap();
    assert_eq!(before.training, after.training);
    assert_eq!(before.tuning, after.tuning);
    assert_ne!(before.content_hash, after.content_hash);
}

#[test]
fn comparison_statistics_quantizes_each_product_but_never_truncates_original_sum_y() {
    let mut cases = inputs(&["-1", "1"]);
    label(&mut cases[0], "0.000000000001");
    label(&mut cases[1], "0.000000000003");
    let actual = run(&cases, ResearchBaseline::B1).unwrap();
    assert_eq!(actual.training.sum_y, "0.000000000004");
    assert_eq!(actual.training.sum_xy[0], "0.000000000002"); // sum then round would be 1e-12.
    assert_eq!(actual.training.sum_yy, "0");
    for c in &mut cases {
        label(c, "0.0000000000001");
    }
    let tiny = run(&cases, ResearchBaseline::B1).unwrap();
    assert_eq!(tiny.training.sum_y, "0.0000000000002");
    assert_eq!(tiny.training.sum_yy, "0");
}

#[test]
fn comparison_statistics_known_binary_response_uses_exact_original_threshold() {
    let mut cases = inputs(&["0", "1"]);
    let mut target = cases[0].label.as_ref().unwrap().target.clone();
    target.response = ResearchResponse::Binary {
        comparison: ResearchComparison::Gt,
        threshold: "0.1234567890123456789012345678".into(),
    };
    for (i, c) in cases.iter_mut().enumerate() {
        let l = c.label.as_mut().unwrap();
        l.target = target.clone();
        l.value = Some(ResearchLabelValue::Binary {
            measurement: if i == 0 {
                "0.1234567890123456789012345678"
            } else {
                "0.1234567890123456789012345679"
            }
            .into(),
            positive: i == 1,
        });
        l.content_hash = l.fingerprint().unwrap();
        c.isolate(true);
        identify(c, i);
        let original = crate::domain::research_capabilities::derive_capabilities(
            c.capabilities.sources.clone(),
            &target.response,
            &c.capabilities.random_seed,
            &crate::domain::research_rules::ResearchRules::baseline(),
        )
        .unwrap();
        c.schema = crate::domain::comparison_models::comparison_model_schema(
            &original,
            &ComparisonRules::baseline(),
        )
        .unwrap();
    }
    let actual = run(&cases, ResearchBaseline::B1).unwrap();
    assert_eq!(actual.training.positive_samples, Some(1));
    assert_eq!(
        (
            &*actual.training.sum_y,
            &*actual.training.sum_xy[0],
            &*actual.training.sum_yy
        ),
        ("1", "0.5", "1")
    );
    let l = cases[1].label.as_mut().unwrap();
    if let Some(ResearchLabelValue::Binary { positive, .. }) = &mut l.value {
        *positive = false;
    }
    l.content_hash = l.fingerprint().unwrap();
    cases[1].isolate(true);
    identify(&mut cases[1], 1);
    assert!(run(&cases, ResearchBaseline::B1).is_err());
}

#[test]
fn comparison_statistics_unknown_isolation_and_missing_inputs_keep_original_denominator() {
    let mut cases = inputs(&["1", "5", "100", "200", "300"]);
    for c in &mut cases {
        label(c, "1");
    }
    cases[2].unknown();
    identify(&mut cases[2], 2);
    cases[3].policy.embargo_sessions = 1;
    cases[3].parts.train.start = cases[3].context.trigger_at;
    cases[3].isolate(true);
    identify(&mut cases[3], 3);
    cases[4].missing("price_momentum_5");
    let actual = run(&cases, ResearchBaseline::B1).unwrap();
    assert_eq!(actual.registered_samples, 5);
    assert_eq!(actual.training.sample_count, 2);
    assert_eq!(actual.training.eligible_samples, 2);
    assert_eq!(actual.training.sum_y, "2");
}

#[test]
fn comparison_statistics_empty_training_keeps_eligible_tune_without_default_transform() {
    let mut cases = inputs(&["1", "5"]);
    for c in &mut cases {
        stage(c, ResearchStage::Tune);
    }
    let actual = run(&cases, ResearchBaseline::B1).unwrap();
    assert_eq!(actual.registered_samples, 2);
    assert_eq!(
        (
            actual.training.sample_count,
            actual.tuning.eligible_samples,
            actual.tuning.sample_count
        ),
        (0, 2, 0)
    );
    assert!(actual.tuning.combined_groups.is_empty());
    assert_eq!(actual.tuning.sum_y, "0");
    let empty = run(&[], ResearchBaseline::B1).unwrap();
    assert_eq!(empty.registered_samples, 0);
    assert!(empty.batch_hashes.is_empty());
    let missing = case(&[ResearchFeatureFamily::HistoricalConcept]);
    let unsupported = run(&[missing], ResearchBaseline::B3).unwrap();
    assert_eq!(unsupported.registered_samples, 1);
    assert_eq!(unsupported.training.sample_count, 0);
    let zero = run(&inputs(&["1", "5"]), ResearchBaseline::B0).unwrap();
    assert_eq!(zero.training.sample_count, 2);
    assert!(zero.training.sum_xx.is_empty());
}

fn many() -> Vec<Case> {
    let template = case(&[]);
    (0..257)
        .map(|i| {
            let mut c = template.clone();
            identify(&mut c, i);
            value(&mut c, 0, if i % 2 == 0 { "0" } else { "2" });
            label(&mut c, "1");
            c
        })
        .collect()
}

#[test]
fn comparison_statistics_merges_fixed_batches_and_deduplicates_combined_groups() {
    let cases = many();
    let actual = run(&cases, ResearchBaseline::B1).unwrap();
    assert_eq!(actual.registered_samples, 257);
    assert_eq!(actual.batch_hashes.len(), 2);
    let tr = &actual.training;
    assert_eq!((tr.sample_count, tr.combined_groups.len()), (257, 3));
    assert_eq!(
        (
            &*tr.sum_x[0],
            &*tr.sum_xx[0][0],
            &*tr.sum_xy[0],
            &*tr.sum_y,
            &*tr.sum_yy
        ),
        ("-0.5", "64.25", "-0.5", "257", "257")
    );
    assert_eq!(run(&cases, ResearchBaseline::B1).unwrap(), actual);
}

#[test]
fn comparison_statistics_failed_merge_keeps_prefix_and_missing_batch_cannot_finish() {
    let cases = many();
    let deps = dependencies(&cases);
    let rules = ComparisonRules::baseline();
    let scaler = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 256).unwrap();
    let ctx = context(
        &cases[0].schema,
        &scaler,
        &cases[0].label.as_ref().unwrap().target,
        cases.len(),
        &rules,
    );
    let first = calculate_statistics_batch(
        ctx,
        0,
        &rows(&cases[..256], &deps[..256], 0),
        &cases[0].sources,
    )
    .unwrap();
    let last = calculate_statistics_batch(
        ctx,
        1,
        &rows(&cases[256..], &deps[256..], 256),
        &cases[0].sources,
    )
    .unwrap();
    let mut incomplete = ComparisonStatisticsBuilder::new(ctx).unwrap();
    incomplete.accept(&first).unwrap();
    assert!(incomplete.finish().is_err());
    for variant in 0..5 {
        let mut builder = ComparisonStatisticsBuilder::new(ctx).unwrap();
        assert!(builder.accept(&last).is_err());
        builder.accept(&first).unwrap();
        assert!(builder.accept(&first).is_err());
        let mut bad = last.clone();
        match variant {
            0 => bad.training.sum_y = "999".into(), // unchanged root
            1 => {
                bad.sample_ids[0] = first.sample_ids[0].clone();
                bad.content_hash = bad.fingerprint().unwrap();
            }
            2 => {
                bad.training.sum_xx[0].pop();
                bad.content_hash = bad.fingerprint().unwrap();
            }
            3 => {
                bad.context_hash = "a".repeat(64);
                bad.content_hash = bad.fingerprint().unwrap();
            }
            _ => {
                bad.training.eligible_samples = 2;
                bad.content_hash = bad.fingerprint().unwrap();
            }
        }
        assert!(builder.accept(&bad).is_err());
        builder.accept(&last).unwrap();
        assert_eq!(builder.finish().unwrap().training.sample_count, 257);
    }
}

#[test]
fn comparison_statistics_rejects_bad_original_dependency_target_or_row_order() {
    let cases = inputs(&["1", "5"]);
    let deps = dependencies(&cases);
    let rules = ComparisonRules::baseline();
    let scaler = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 256).unwrap();
    let ctx = context(
        &cases[0].schema,
        &scaler,
        &cases[0].label.as_ref().unwrap().target,
        2,
        &rules,
    );
    for variant in 0..5 {
        let mut bad = deps.clone();
        match variant {
            0 => bad[1].input.sample_id = bad[0].input.sample_id.clone(),
            1 => bad[1].partition_eligible = false,
            2 => bad[1].combined_group_id = "invalid".into(),
            3 => {
                bad[1].groups.remove(&ResearchDependencyKind::Lineage);
            }
            _ => bad[1].input.snapshot_id = "invalid".into(),
        }
        assert!(
            calculate_statistics_batch(ctx, 0, &rows(&cases, &bad, 0), &cases[0].sources).is_err()
        );
    }
    assert!(
        calculate_statistics_batch(ctx, 0, &rows(&cases, &deps, 1), &cases[0].sources).is_err()
    );
    assert!(
        calculate_statistics_batch(ctx, 0, &rows(&cases[..1], &deps[..1], 0), &cases[0].sources)
            .is_err()
    );
    let mut target = ctx.target.clone();
    target.horizon = 3;
    assert!(
        calculate_statistics_batch(
            ComparisonStatisticsContext {
                target: &target,
                ..ctx
            },
            0,
            &rows(&cases, &deps, 0),
            &cases[0].sources
        )
        .is_err()
    );
    assert!(
        ComparisonStatisticsBuilder::new(ComparisonStatisticsContext {
            expected_samples: 65537,
            ..ctx
        })
        .is_err()
    );
}

#[test]
fn comparison_statistics_numerical_failure_is_not_a_zero_or_sample_shortage() {
    let mut cases = inputs(&["1", "5"]);
    label(&mut cases[0], &Decimal::MAX.to_string());
    assert_eq!(
        run(&cases, ResearchBaseline::B1).unwrap_err().code,
        "numerical_failure"
    );
    // Exact product cannot represent 1e-56: quantization must not conceal that failure.
    label(&mut cases[0], "0.0000000000000000000000000001");
    assert_eq!(
        run(&cases, ResearchBaseline::B1).unwrap_err().code,
        "numerical_failure"
    );
}

#[test]
fn comparison_statistics_off_diagonal_covariation_retains_sign_and_symmetry() {
    let mut cases = inputs(&["-2", "0", "2"]);
    for (i, c) in cases.iter_mut().enumerate() {
        value(c, 1, ["2", "0", "-2"][i]);
        label(c, ["-1", "0", "1"][i]);
    }
    let actual = run(&cases, ResearchBaseline::B1).unwrap();
    let m = &actual.training;
    assert_eq!(
        (
            &*m.sum_xx[0][0],
            &*m.sum_xx[0][1],
            &*m.sum_xx[1][0],
            &*m.sum_xx[1][1]
        ),
        ("0.5", "-0.5", "-0.5", "0.5")
    );
    assert_eq!(
        (&*m.sum_xy[0], &*m.sum_xy[1], &*m.sum_y, &*m.sum_yy),
        ("1", "-1", "0", "2")
    );
}

#[test]
fn comparison_statistics_merge_overflow_is_atomic_and_not_hidden_by_quantization() {
    let mut cases = many();
    for (i, c) in cases.iter_mut().enumerate() {
        if i == 0 || i == 256 {
            label(c, "200000000000000");
        } else {
            c.unknown();
            identify(c, i);
        }
    }
    let deps = dependencies(&cases);
    let rules = ComparisonRules::baseline();
    let scaler = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 256).unwrap();
    let target = cases[0].label.as_ref().unwrap().target.clone();
    let schema = cases[0].schema.clone();
    let ctx = context(&schema, &scaler, &target, 257, &rules);
    let first = calculate_statistics_batch(
        ctx,
        0,
        &rows(&cases[..256], &deps[..256], 0),
        &cases[0].sources,
    )
    .unwrap();
    let last = calculate_statistics_batch(
        ctx,
        1,
        &rows(&cases[256..], &deps[256..], 256),
        &cases[0].sources,
    )
    .unwrap();
    assert_eq!(first.training.sample_count, 1);
    assert_eq!(last.training.sample_count, 1);
    let mut builder = ComparisonStatisticsBuilder::new(ctx).unwrap();
    builder.accept(&first).unwrap();
    assert_eq!(builder.accept(&last).unwrap_err().code, "numerical_failure");
    // Independent corrected synthetic input demonstrates the rejected merge did not advance.
    label(&mut cases[256], "1");
    let corrected = calculate_statistics_batch(
        ctx,
        1,
        &rows(&cases[256..], &deps[256..], 256),
        &cases[0].sources,
    )
    .unwrap();
    builder.accept(&corrected).unwrap();
    let actual = builder.finish().unwrap();
    assert_eq!(actual.training.sample_count, 2);
    assert_eq!(actual.training.sum_yy, "40000000000000000000000000001");
}

#[test]
fn comparison_statistics_registered_scaling_count_and_maximum_batch_are_checked() {
    let mut cases = inputs(&["1", "5"]);
    let rules = ComparisonRules::baseline();
    let scaler = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 256).unwrap();
    for c in &mut cases {
        stage(c, ResearchStage::Tune);
    }
    let deps = dependencies(&cases);
    let ctx = context(
        &cases[0].schema,
        &scaler,
        &cases[0].label.as_ref().unwrap().target,
        2,
        &rules,
    );
    let batch =
        calculate_statistics_batch(ctx, 0, &rows(&cases, &deps, 0), &cases[0].sources).unwrap();
    let mut builder = ComparisonStatisticsBuilder::new(ctx).unwrap();
    builder.accept(&batch).unwrap();
    assert!(builder.finish().is_err()); // Training membership no longer matches the frozen scaler.
    let many = many();
    let deps = dependencies(&many);
    let ctx = ComparisonStatisticsContext {
        expected_samples: 257,
        ..ctx
    };
    assert_eq!(
        calculate_statistics_batch(ctx, 0, &rows(&many, &deps, 0), &many[0].sources)
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
}

#[test]
fn comparison_statistics_streamed_pages_preserve_complete_old_bytes_and_moments() {
    let cases = many();
    let deps = dependencies(&cases);
    let rules = ComparisonRules::baseline();
    let scaler = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 128).unwrap();
    let ctx = context(
        &cases[0].schema,
        &scaler,
        &cases[0].label.as_ref().unwrap().target,
        cases.len(),
        &rules,
    );
    for (batch, page) in cases.chunks(256).enumerate() {
        let offset = batch * 256;
        let rows = rows(page, &deps[offset..offset + page.len()], offset);
        let old = calculate_statistics_batch(ctx, batch, &rows, &cases[0].sources).unwrap();
        for chunk in [1, 17, 128] {
            let mut builder = ComparisonStatisticsBatchBuilder::new(ctx, batch).unwrap();
            for part in rows.chunks(chunk) {
                builder.accept(part, &cases[0].sources).unwrap();
                assert!(
                    builder.retained_bytes(rules.maximum_frozen_bytes).unwrap()
                        < rules.maximum_frozen_bytes
                );
            }
            assert_eq!(
                serde_json::to_vec(&builder.finish().unwrap()).unwrap(),
                serde_json::to_vec(&old).unwrap()
            );
        }
    }
    // Independent hand reference from 128 lows / 128 highs in the first unit.
    let first = calculate_statistics_batch(
        ctx,
        0,
        &rows(&cases[..256], &deps[..256], 0),
        &cases[0].sources,
    )
    .unwrap();
    assert_eq!(first.training.sample_count, 256);
    assert_eq!(first.training.sum_x[0], "0");
    assert_eq!(first.training.sum_xx[0][0], "64");
    assert_eq!(first.training.sum_y, "256");
    assert_eq!(first.training.sum_yy, "256");
}

#[test]
fn comparison_statistics_streamed_failed_page_preserves_prefix_and_rejects_partial() {
    let cases = many();
    let deps = dependencies(&cases);
    let rules = ComparisonRules::baseline();
    let scaler = fit(&cases, ResearchBaseline::B1, ResearchTrack::Detector, 128).unwrap();
    let ctx = context(
        &cases[0].schema,
        &scaler,
        &cases[0].label.as_ref().unwrap().target,
        cases.len(),
        &rules,
    );
    let mut incomplete = ComparisonStatisticsBatchBuilder::new(ctx, 0).unwrap();
    incomplete
        .accept(&rows(&cases[..128], &deps[..128], 0), &cases[0].sources)
        .unwrap();
    assert!(incomplete.finish().is_err());
    for variant in 0..5 {
        let mut builder = ComparisonStatisticsBatchBuilder::new(ctx, 0).unwrap();
        assert!(builder.accept(&[], &cases[0].sources).is_err());
        assert_eq!(
            builder
                .accept(&rows(&cases[..129], &deps[..129], 0), &cases[0].sources)
                .unwrap_err()
                .code,
            "capacity_exceeded"
        );
        builder
            .accept(&rows(&cases[..128], &deps[..128], 0), &cases[0].sources)
            .unwrap();
        let before = (
            builder.sample_ids.clone(),
            builder.input_hash.clone(),
            builder.input_bytes,
            builder.training.snapshot(),
            builder.tuning.snapshot(),
        );
        let mut bad = cases[128..256].to_vec();
        let mut dep = deps[128..256].to_vec();
        match variant {
            0 => {
                bad[0].isolation.interval.sample_id = cases[0].isolation.interval.sample_id.clone();
                dep[0].input.sample_id = bad[0].isolation.interval.sample_id.clone();
            }
            1 => dep[1].combined_group_id = "invalid".into(),
            2 => label(&mut bad[1], &Decimal::MAX.to_string()),
            3 => {
                bad[1].cells[0].sources.clear();
            }
            _ => {
                dep[0].groups.remove(&ResearchDependencyKind::Security);
            }
        }
        assert!(
            builder
                .accept(&rows(&bad, &dep, 128), &cases[0].sources)
                .is_err()
        );
        assert_eq!(
            before,
            (
                builder.sample_ids.clone(),
                builder.input_hash.clone(),
                builder.input_bytes,
                builder.training.snapshot(),
                builder.tuning.snapshot()
            )
        );
        builder
            .accept(
                &rows(&cases[128..256], &deps[128..256], 128),
                &cases[0].sources,
            )
            .unwrap();
        let old = calculate_statistics_batch(
            ctx,
            0,
            &rows(&cases[..256], &deps[..256], 0),
            &cases[0].sources,
        )
        .unwrap();
        assert_eq!(builder.finish().unwrap(), old);
    }
}
