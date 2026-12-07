//! Synthetic cases exercise the streaming boundary against the original whole-batch path.
use super::*;

fn streamed(f: &Fixture, page_size: usize) -> ComparisonTuningSelection {
    let mut builder = f.builder();
    for (index, chunk) in f.cases.chunks(256).enumerate() {
        let mut batch = builder.begin_batch(&f.batches[index]).unwrap();
        for (page, rows_chunk) in chunk.chunks(page_size).enumerate() {
            let offset = index * 256 + page * page_size;
            batch
                .accept(
                    &rows(
                        rows_chunk,
                        &f.deps[offset..offset + rows_chunk.len()],
                        offset,
                    ),
                    &f.template.sources,
                )
                .unwrap();
        }
        batch.finish().unwrap();
    }
    builder.finish().unwrap()
}

#[test]
fn comparison_tuning_stream_six_models_keep_exact_hand_losses_and_fixed_selection() {
    for baseline in ResearchBaseline::ALL[1..].iter().copied() {
        let cases = dataset(8);
        let f = Fixture::with(
            cases.clone(),
            dependencies(&cases),
            baseline,
            ResearchTrack::Detector,
        );
        let original = f.model.clone();
        for page in [1, 17, 128] {
            let selected = streamed(&f, page);
            assert_eq!(selected, f.select());
            assert_eq!(selected.selected_penalty(), Some("0.001"));
            assert_eq!(selected.used_samples(), 8);
            if baseline == ResearchBaseline::B1 {
                assert_eq!(
                    selected
                        .losses()
                        .iter()
                        .map(|l| l.sum_squared_error.as_deref().unwrap())
                        .collect::<Vec<_>>(),
                    ["0.000126982112", "0.011834319528", "0.653061224488"]
                );
            }
        }
        assert_eq!(f.model, original);
    }
}

#[test]
fn comparison_tuning_stream_cross_page_and_batch_preserve_every_original_row() {
    let mut cases = dataset(225);
    for c in &mut cases[40..255] {
        stage(c, ResearchStage::Test);
    }
    let f = Fixture::new(cases);
    for page in [1, 17, 127, 128] {
        let result = streamed(&f, page);
        assert_eq!(result, f.select());
        assert_eq!(
            (result.registered_samples(), result.used_samples()),
            (257, 10)
        );
    }
}

#[test]
fn comparison_tuning_stream_rejected_page_keeps_temporary_prefix_and_original_source_checks() {
    let f = Fixture::new(dataset(225));
    let mut builder = f.builder();
    assert!(builder.begin_batch(&f.batches[1]).is_err());
    let mut batch = builder.begin_batch(&f.batches[0]).unwrap();
    let first = rows(&f.cases[..128], &f.deps[..128], 0);
    let last = rows(&f.cases[128..256], &f.deps[128..256], 128);
    let before = batch.retained_bytes(f.rules.maximum_frozen_bytes).unwrap();
    assert_eq!(
        batch.accept(&[], &f.template.sources).unwrap_err().code,
        "context_conflict"
    );
    assert_eq!(
        batch
            .accept(
                &rows(&f.cases[..129], &f.deps[..129], 0),
                &f.template.sources
            )
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    assert!(batch.accept(&last, &f.template.sources).is_err());
    assert!(batch.accept(&first, &BTreeMap::new()).is_err());
    assert_eq!(
        batch.retained_bytes(f.rules.maximum_frozen_bytes).unwrap(),
        before
    );
    batch.accept(&first, &f.template.sources).unwrap();
    let held = batch.retained_bytes(f.rules.maximum_frozen_bytes).unwrap();
    assert!(held > before);
    assert!(batch.accept(&first, &f.template.sources).is_err());
    let mut bad_deps = f.deps[128..256].to_vec();
    bad_deps[0].combined_group_id = "bad".into();
    assert!(
        batch
            .accept(
                &rows(&f.cases[128..256], &bad_deps, 128),
                &f.template.sources
            )
            .is_err()
    );
    assert_eq!(
        batch.retained_bytes(f.rules.maximum_frozen_bytes).unwrap(),
        held
    );
    batch.accept(&last, &f.template.sources).unwrap();
    batch.finish().unwrap();
    assert!(builder.begin_batch(&f.batches[0]).is_err());
    let mut last = builder.begin_batch(&f.batches[1]).unwrap();
    last.accept(
        &rows(&f.cases[256..], &f.deps[256..], 256),
        &f.template.sources,
    )
    .unwrap();
    last.finish().unwrap();
    assert_eq!(builder.finish().unwrap(), f.select());
}

#[test]
fn comparison_tuning_stream_drop_missing_tail_and_wrong_input_chain_never_commit_a_batch() {
    let f = Fixture::new(dataset(225));
    let mut builder = f.builder();
    let initial = builder
        .retained_bytes(f.rules.maximum_frozen_bytes)
        .unwrap();
    {
        let mut partial = builder.begin_batch(&f.batches[0]).unwrap();
        partial
            .accept(
                &rows(&f.cases[..128], &f.deps[..128], 0),
                &f.template.sources,
            )
            .unwrap();
        // Dropping a reader after interruption has exactly this ownership effect.
    }
    assert_eq!(
        builder
            .retained_bytes(f.rules.maximum_frozen_bytes)
            .unwrap(),
        initial
    );
    let mut short = builder.begin_batch(&f.batches[0]).unwrap();
    short
        .accept(
            &rows(&f.cases[..128], &f.deps[..128], 0),
            &f.template.sources,
        )
        .unwrap();
    assert!(short.finish().is_err());
    let mut changed = f.cases[..256].to_vec();
    label(&mut changed[128], "2");
    let mut damaged = builder.begin_batch(&f.batches[0]).unwrap();
    damaged
        .accept(
            &rows(&f.cases[..128], &f.deps[..128], 0),
            &f.template.sources,
        )
        .unwrap();
    damaged
        .accept(
            &rows(&changed[128..], &f.deps[128..256], 128),
            &f.template.sources,
        )
        .unwrap();
    assert!(damaged.finish().is_err());
    assert_eq!(
        builder
            .retained_bytes(f.rules.maximum_frozen_bytes)
            .unwrap(),
        initial
    );
    let mut first = builder.begin_batch(&f.batches[0]).unwrap();
    for offset in [0, 128] {
        first
            .accept(
                &rows(
                    &f.cases[offset..offset + 128],
                    &f.deps[offset..offset + 128],
                    offset,
                ),
                &f.template.sources,
            )
            .unwrap();
    }
    first.finish().unwrap();
    assert!(builder.finish().is_err());
    assert_eq!(streamed(&f, 128), f.select());
}

#[test]
fn comparison_tuning_stream_numeric_failure_preserves_full_denominator_across_pages() {
    let mut cases = dataset(8);
    value(&mut cases[32], 0, "1");
    label(&mut cases[32], "0.00000000000001");
    let f = Fixture::new(cases);
    for size in [1, 33, 128] {
        let selected = streamed(&f, size);
        assert_eq!(selected, f.select());
        assert_eq!(selected.selected_penalty(), Some("0.1"));
        assert_eq!(selected.used_samples(), 8);
        for loss in &selected.losses()[..2] {
            assert_eq!((loss.scored_samples, loss.failed_samples), (7, 1));
            assert_eq!(loss.first_failure.as_ref().unwrap().ordinal, 32);
        }
    }
}

#[test]
fn comparison_tuning_stream_future_and_common_gates_preserve_original_decisions() {
    let mut cases = dataset(10);
    stage(&mut cases[40], ResearchStage::Calibration);
    stage(&mut cases[41], ResearchStage::Test);
    let before = Fixture::new(cases.clone());
    for c in &mut cases[40..] {
        value(c, 0, &Decimal::MAX.to_string());
        label(c, &Decimal::MAX.to_string());
    }
    let after = Fixture::new(cases.clone());
    let a = streamed(&before, 17);
    let b = streamed(&after, 1);
    assert_eq!(a.decision_hash(), b.decision_hash());
    assert_eq!(a.losses(), b.losses());
    assert_ne!(a.content_hash(), b.content_hash());
    cases[32].missing("news_event_count");
    for track in [ResearchTrack::Common, ResearchTrack::Detector] {
        let f = Fixture::with(
            cases.clone(),
            dependencies(&cases),
            ResearchBaseline::B1,
            track,
        );
        let actual = streamed(&f, 17);
        assert_eq!(actual, f.select());
        assert_eq!(
            actual.used_samples(),
            if track == ResearchTrack::Common { 7 } else { 8 }
        );
    }
}

#[test]
fn comparison_tuning_stream_zero_unavailable_and_shared_retained_state_stay_explicit() {
    let zero = Fixture::new(vec![]);
    assert_eq!(streamed(&zero, 128), zero.select());
    let mut cases = dataset(8);
    for c in &mut cases[..32] {
        stage(c, ResearchStage::Calibration);
    }
    let f = Fixture::new(cases);
    let selected = streamed(&f, 1);
    assert_eq!(selected, f.select());
    assert_eq!(
        (selected.eligible_samples(), selected.used_samples()),
        (8, 0)
    );
    let mut builder = f.builder();
    assert_eq!(
        builder.retained_bytes(1).unwrap_err().code,
        "capacity_exceeded"
    );
    let parent = builder
        .retained_bytes(f.rules.maximum_frozen_bytes)
        .unwrap();
    let mut batch = builder.begin_batch(&f.batches[0]).unwrap();
    assert_eq!(
        batch.retained_bytes(1).unwrap_err().code,
        "capacity_exceeded"
    );
    batch
        .accept(&rows(&f.cases, &f.deps, 0), &f.template.sources)
        .unwrap();
    let held = batch.retained_bytes(f.rules.maximum_frozen_bytes).unwrap();
    assert!(parent + held < f.rules.maximum_frozen_bytes);
    assert!(batch.retained_bytes(held - 1).is_err());
    batch.finish().unwrap();
    assert_eq!(builder.finish().unwrap(), selected);
}
