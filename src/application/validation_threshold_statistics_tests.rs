use super::*;
use crate::{
    application::error::AppError,
    domain::{
        research_request::ResearchTrack,
        validation_threshold_detection::tests::{fixture, rule},
    },
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn ok() -> Result<()> {
    Ok(())
}
fn failure(storage: bool) -> AppError {
    if storage {
        AppError::Storage {
            code: "synthetic-check".into(),
            retryable: true,
        }
    } else {
        AppError::WorkTimeout
    }
}
fn unchanged_error(error: AppError, storage: bool) {
    assert!(error.retryable());
    match (error, storage) {
        (AppError::WorkTimeout, false) => {}
        (AppError::Storage { code, retryable }, true) => {
            assert_eq!(code, "synthetic-check");
            assert!(retryable);
        }
        other => panic!("application error was replaced: {other:?}"),
    }
}

#[test]
fn detection_application_errors_survive_inner_and_final_checks_without_committing_rows() {
    let f = fixture(ResearchTrack::Common);
    let r = rule(&f.data, "1.25");
    let make = || {
        ValidationThresholdDetectionBuilder::new(f.data.context(), &f.data.models(), &r, 0, 0, &ok)
            .unwrap()
    };
    let rows: Vec<_> = f.rows.iter().map(Vec::as_slice).collect();
    let calls = AtomicUsize::new(0);
    let mut probe = make();
    probe
        .accept_rows(&rows, probe.reference_visits(), 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<(), AppError>(())
        })
        .unwrap();
    let count = calls.load(Ordering::SeqCst);
    let expected = probe.finish(probe.reference_visits(), 0, &ok).unwrap();
    for (index, stop) in [0, count / 2, count - 1].into_iter().enumerate() {
        let mut b = make();
        let prefix = b.reference_visits();
        calls.store(0, Ordering::SeqCst);
        let storage = index == 1;
        unchanged_error(
            b.accept_rows(&rows, prefix, 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(failure(storage))
                } else {
                    Ok(())
                }
            })
            .unwrap_err(),
            storage,
        );
        assert_eq!(b.reference_visits(), prefix);
        assert!(b.finish(prefix, 0, &ok).is_err());
        b.accept_rows(&rows, prefix, 0, &ok).unwrap();
        assert_eq!(
            b.finish(b.reference_visits(), 0, &ok)
                .unwrap()
                .content_hash(),
            expected.content_hash()
        );
    }
    calls.store(0, Ordering::SeqCst);
    probe
        .finish(probe.reference_visits(), 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<(), AppError>(())
        })
        .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    unchanged_error(
        probe
            .finish(probe.reference_visits(), 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == last {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err(),
        false,
    );
    assert_eq!(
        probe
            .finish(probe.reference_visits(), 0, &ok)
            .unwrap()
            .content_hash(),
        expected.content_hash()
    );
}

#[test]
fn delay_application_errors_preserve_the_complete_detection_and_second_pass_prefix() {
    let f = fixture(ResearchTrack::Detector);
    let r = rule(&f.data, "1.25");
    let mut first =
        ValidationThresholdDetectionBuilder::new(f.data.context(), &f.data.models(), &r, 0, 0, &ok)
            .unwrap();
    let rows: Vec<_> = f.rows.iter().map(Vec::as_slice).collect();
    first
        .accept_rows(&rows, first.reference_visits(), 0, &ok)
        .unwrap();
    let detection = first.finish(first.reference_visits(), 0, &ok).unwrap();
    let before = serde_json::to_vec(&detection).unwrap();
    let rows: Vec<_> = rows
        .iter()
        .map(|rows| ValidationThresholdDelayInput {
            episode_id: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            snapshot_id: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            rows,
        })
        .collect();
    let make = || {
        ValidationThresholdDelayBuilder::new(&detection, detection.reference_visits(), 0, &ok)
            .unwrap()
    };
    let mut probe = make();
    let calls = AtomicUsize::new(0);
    probe
        .accept(&rows, probe.reference_visits(), 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<(), AppError>(())
        })
        .unwrap();
    let count = calls.load(Ordering::SeqCst);
    let expected = probe.finish(probe.reference_visits(), 0, &ok).unwrap();
    for (index, stop) in [0, count / 2, count - 1].into_iter().enumerate() {
        let mut b = make();
        let prefix = b.reference_visits();
        calls.store(0, Ordering::SeqCst);
        let storage = index == 1;
        unchanged_error(
            b.accept(&rows, prefix, 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == stop {
                    Err(failure(storage))
                } else {
                    Ok(())
                }
            })
            .unwrap_err(),
            storage,
        );
        assert_eq!(b.accepted_batches(), 0);
        assert_eq!(b.reference_visits(), prefix);
        b.accept(&rows, prefix, 0, &ok).unwrap();
        assert_eq!(
            b.finish(b.reference_visits(), 0, &ok)
                .unwrap()
                .content_hash(),
            expected.content_hash()
        );
    }
    calls.store(0, Ordering::SeqCst);
    probe
        .finish(probe.reference_visits(), 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok::<(), AppError>(())
        })
        .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    unchanged_error(
        probe
            .finish(probe.reference_visits(), 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == last {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err(),
        false,
    );
    assert_eq!(
        probe
            .finish(probe.reference_visits(), 0, &ok)
            .unwrap()
            .content_hash(),
        expected.content_hash()
    );
    assert_eq!(serde_json::to_vec(&detection).unwrap(), before);
    // The same application errors must survive rebinding the already-owned prefix.
    for (stop, storage) in [(0, false), (1, true), (2, false)] {
        let state = make().into_continuation();
        let previous = state.reference_visits();
        calls.store(0, Ordering::SeqCst);
        unchanged_error(
            state
                .resume(&detection, previous, 0, &|| {
                    if calls.fetch_add(1, Ordering::SeqCst) == stop {
                        Err(failure(storage))
                    } else {
                        Ok(())
                    }
                })
                .err()
                .unwrap(),
            storage,
        );
    }
    let previous = probe.reference_visits();
    let resumed = probe
        .into_continuation()
        .resume(&detection, previous + 37, 0, &ok)
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&resumed.finish(resumed.reference_visits(), 0, &ok).unwrap()).unwrap(),
        serde_json::to_vec(&expected).unwrap()
    );
    assert_eq!(serde_json::to_vec(&detection).unwrap(), before);
}
