//! Actual prepared write inputs reuse complete source fixtures; no database mutation here.
use dx::{
    application::{
        error::{AppError, Result},
        validation_dependencies::ValidationDependencySource,
        validation_input_preparation::{PreparedValidationInputPage, ValidationInputPreparation},
        validation_input_publication::{
            PreparedValidationInputWrite, ValidationInputPublicationPreparation,
            ValidationInputWriteKind,
        },
        validation_input_reads::{
            ValidationInputQuery, ValidationInputReader, ValidationInputRepository,
        },
        validation_parent_plan::{ValidationParentStageKind, ValidationSourceCoordination},
        validation_registration::ValidationRegistration,
        validation_statistics_encoding::ValidationStatisticsEncoding,
        validation_statistics_registration::ValidationStatisticsUsage,
        validation_work_plan::ValidationStatisticsPlan,
    },
    domain::validation_rules::ValidationRules,
    infrastructure::facts::PgStore,
};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub(super) async fn reject_other_parent(
    store: &PgStore,
    parent: uuid::Uuid,
    scenario: &str,
    comparison: &dx::application::comparison_queries::ComparisonReadContext,
    encoding: &ValidationStatisticsEncoding,
    plan: &ValidationStatisticsPlan,
) {
    let held = encoding.retained_bytes() + plan.retained_bytes();
    let reader = store
        .validation_inputs(
            ValidationInputQuery {
                protocol_id: parent,
                scenario_id: scenario,
                comparison,
                reserved_bytes: held,
                previous_source_bytes: 0,
                previous_visits: encoding.reference_visits(),
                timeout_seconds: 300,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    {
        let inputs = reader.inputs();
        assert_ne!(
            inputs.registration().document().parent().content_hash(),
            plan.parent_hash(),
            "negative test needs a genuinely different actual parent"
        );
        let source = inputs.source(held, &|| reader.check()).unwrap();
        let deps =
            ValidationDependencySource::bind(&source, inputs.original().research(), 0, &|| {
                reader.check()
            })
            .unwrap();
        let mut preparation =
            ValidationInputPreparation::new(inputs, &source, &deps, 0, &|| reader.check()).unwrap();
        assert!(!source.view().plan.input_pages().is_empty());
        let raw = reader
            .page(
                0,
                source.retained_bytes() + deps.retained_bytes() + preparation.retained_bytes(),
            )
            .await
            .unwrap();
        let page = preparation
            .accept(&raw, raw.retained_bytes(), &|| reader.check())
            .unwrap();
        let usage = reader.usage().unwrap();
        let context = ValidationInputPublicationPreparation {
            plan,
            encoding,
            inputs,
            previous_usage: ValidationStatisticsUsage {
                source_bytes: usage.source_bytes,
                reference_visits: usage
                    .reference_visits
                    .max(encoding.reference_visits())
                    .max(plan.reference_visits()),
                workspace_peak_bytes: 1,
            },
            reserved_bytes: source.retained_bytes()
                + deps.retained_bytes()
                + preparation.retained_bytes()
                + raw.retained_bytes(),
        };
        let AppError::Domain(error) = context.page(&page, &|| reader.check()).unwrap_err() else {
            panic!("expected original plan rejection")
        };
        assert_eq!(error.code, "context_conflict");
        assert_eq!(error.field, "validation_input_commit_original_plan");
    }
    reader.close().await.unwrap();
    eprintln!(
        "input write binding: actual page and its own original inputs cannot use another actual parent/plan; rejected at original plan check"
    );
}

pub(super) async fn capture(
    store: &PgStore,
    registration: &ValidationRegistration,
    encoding: &ValidationStatisticsEncoding,
    plan: &ValidationStatisticsPlan,
    previous_source_bytes: usize,
    reserved_bytes: usize,
) -> Vec<PreparedValidationInputWrite> {
    let deadline = Instant::now() + Duration::from_secs(300);
    let bounded = || {
        if Instant::now() < deadline {
            Ok(())
        } else {
            Err(AppError::WorkTimeout)
        }
    };
    let mut bytes = previous_source_bytes;
    let mut visits = encoding
        .reference_visits()
        .max(registration.reference_visits());
    let mut foreign: Option<PreparedValidationInputPage> = None;
    let mut pages = 0;
    let mut captured = Vec::new();
    let mut captured_bytes = reserved_bytes;
    for stage in registration.document().parent().stages() {
        let ValidationParentStageKind::Source {
            source_index,
            scenario_id,
            coordination,
            ..
        } = &stage.work
        else {
            continue;
        };
        let ValidationSourceCoordination::RetrospectiveReview { comparison } =
            coordination.as_ref()
        else {
            panic!("actual review fixture required")
        };
        let source_start_bytes = captured_bytes;
        let extra = captured_bytes
            + registration.retained_bytes()
            + encoding.retained_bytes()
            + plan.retained_bytes()
            + foreign
                .as_ref()
                .map_or(0, PreparedValidationInputPage::retained_bytes);
        let reader = store
            .validation_inputs(
                ValidationInputQuery {
                    protocol_id: registration.job().id,
                    scenario_id,
                    comparison,
                    reserved_bytes: extra,
                    previous_source_bytes: bytes,
                    previous_visits: visits,
                    timeout_seconds: deadline
                        .saturating_duration_since(Instant::now())
                        .as_secs()
                        .clamp(1, 300) as u32,
                },
                &bounded,
            )
            .await
            .unwrap();
        let mut physical = reader.usage().unwrap().reference_visits;
        visits = physical;
        {
            let inputs = reader.inputs();
            let source = inputs.source(extra, &|| reader.check()).unwrap();
            let dependencies =
                ValidationDependencySource::bind(&source, inputs.original().research(), 0, &|| {
                    reader.check()
                })
                .unwrap();
            let mut preparation =
                ValidationInputPreparation::new(inputs, &source, &dependencies, 0, &|| {
                    reader.check()
                })
                .unwrap();
            for page_ordinal in 0..source.view().plan.input_pages().len() {
                let raw = reader
                    .page(
                        page_ordinal,
                        source.retained_bytes()
                            + dependencies.retained_bytes()
                            + preparation.retained_bytes()
                            + captured_bytes
                            - source_start_bytes,
                    )
                    .await
                    .unwrap();
                let read = reader.usage().unwrap();
                visits += read.reference_visits - physical;
                physical = read.reference_visits;
                let prepared = preparation
                    .accept(
                        &raw,
                        raw.retained_bytes() + captured_bytes - source_start_bytes,
                        &|| reader.check(),
                    )
                    .unwrap();
                let held = captured_bytes
                    + registration.retained_bytes()
                    + source.retained_bytes()
                    + dependencies.retained_bytes()
                    + preparation.retained_bytes()
                    + raw.retained_bytes()
                    + foreign
                        .as_ref()
                        .map_or(0, PreparedValidationInputPage::retained_bytes);
                let context = ValidationInputPublicationPreparation {
                    plan,
                    encoding,
                    inputs,
                    previous_usage: ValidationStatisticsUsage {
                        source_bytes: read.source_bytes,
                        reference_visits: visits,
                        workspace_peak_bytes: 1,
                    },
                    reserved_bytes: held,
                };
                if page_ordinal == 0 {
                    let make =
                        |q: &ValidationInputPublicationPreparation<'_>,
                         check: &(dyn Fn() -> Result<()> + Sync)| {
                            q.page(&prepared, check)
                        };
                    limits(&context, &make, &|| reader.check());
                }
                let prepared_write = context.page(&prepared, &|| reader.check()).unwrap();
                assert_eq!(
                    prepared_write.content(),
                    serde_json::to_string(&prepared).unwrap()
                );
                assert_eq!(prepared_write.content_hash(), prepared.content_hash());
                let header: serde_json::Value =
                    serde_json::from_str(prepared_write.source_content()).unwrap();
                assert_eq!(
                    header,
                    json!({
                        "job_id":registration.job().id,"source_ordinal":source_index,"scenario_id":scenario_id,
                        "comparison_job_id":comparison.job_id,"comparison_context":comparison,
                        "registered_samples":source.view().original.counts.registered,"expected_pages":source.view().plan.input_pages().len(),
                        "identity":{"protocol_id":registration.job().id,"protocol_hash":plan.protocol_hash(),"parent_plan_hash":plan.parent_hash(),
                            "source_index":source_index,"scenario_id":scenario_id,"source_hash":inputs.source_hash(),"dependency_hash":inputs.dependency_hash()}
                    })
                );
                let ValidationInputWriteKind::Page {
                    unit_ordinal,
                    unit_hash,
                    page_ordinal: actual,
                    first_sample,
                    samples,
                } = prepared_write.kind()
                else {
                    panic!("page cannot become a scan")
                };
                assert_eq!(*actual, page_ordinal);
                assert_eq!(*first_sample, prepared.first_sample());
                assert_eq!(*samples, prepared.evaluation().rows().len());
                assert_eq!(&plan.units()[*unit_ordinal].content_hash, unit_hash);
                assert_eq!(prepared_write.statistics_hash(), encoding.content_hash());
                assert_eq!(prepared_write.plan_hash(), plan.content_hash());
                assert_eq!(prepared_write.protocol_id(), registration.job().id);
                assert_eq!(prepared_write.source_index(), *source_index);
                if let Some(other) = foreign.as_ref() {
                    assert_eq!(
                        context.page(other, &|| reader.check()).unwrap_err().code(),
                        "context_conflict"
                    );
                }
                let next = prepared_write.usage();
                captured_bytes += prepared_write.retained_bytes();
                captured.push(prepared_write);
                visits = next.reference_visits;
                pages += 1;
                if *source_index == 0
                    && page_ordinal == 0
                    && registration.document().parent().total_stages() > 2
                {
                    foreign = Some(prepared);
                }
            }
            let scan = preparation
                .finish(captured_bytes - source_start_bytes, &|| reader.check())
                .unwrap();
            let context = ValidationInputPublicationPreparation {
                plan,
                encoding,
                inputs,
                previous_usage: ValidationStatisticsUsage {
                    source_bytes: reader.usage().unwrap().source_bytes,
                    reference_visits: visits,
                    workspace_peak_bytes: 1,
                },
                reserved_bytes: captured_bytes
                    + registration.retained_bytes()
                    + source.retained_bytes()
                    + dependencies.retained_bytes()
                    + foreign
                        .as_ref()
                        .map_or(0, PreparedValidationInputPage::retained_bytes),
            };
            if scan.scan().pages() == 0 {
                limits(&context, &|q, check| q.scan(&scan, check), &|| {
                    reader.check()
                });
            }
            let write = context.scan(&scan, &|| reader.check()).unwrap();
            assert_eq!(write.content(), serde_json::to_string(&scan).unwrap());
            assert_eq!(write.content_hash(), scan.content_hash());
            assert_eq!(
                write.kind(),
                &ValidationInputWriteKind::CompleteScan {
                    pages: scan.scan().pages(),
                    registered_samples: scan.scan().original_counts().registered
                }
            );
            visits = write.usage().reference_visits;
            captured_bytes += write.retained_bytes();
            captured.push(write);
            eprintln!(
                "actual input write preparation: source={source_index} complete {} rows/{} pages, original source/header/body/unit and scan preserved",
                scan.scan().original_counts().registered,
                scan.scan().pages()
            );
        }
        let end = reader.close().await.unwrap();
        bytes = end.source_bytes;
        visits += end.reference_visits - physical;
    }
    eprintln!(
        "input publication preparation: {pages} actual pages, shared capacity/late cancellation/byte-identical retry and complete scan verified; no SQL writes"
    );
    captured
}

fn limits(
    original: &ValidationInputPublicationPreparation<'_>,
    make: &impl Fn(
        &ValidationInputPublicationPreparation<'_>,
        &(dyn Fn() -> Result<()> + Sync),
    ) -> Result<PreparedValidationInputWrite>,
    check: &(dyn Fn() -> Result<()> + Sync),
) {
    let mut q = ValidationInputPublicationPreparation {
        plan: original.plan,
        encoding: original.encoding,
        inputs: original.inputs,
        previous_usage: original.previous_usage,
        reserved_bytes: original.reserved_bytes,
    };
    let calls = AtomicUsize::new(0);
    let good = make(&q, &|| {
        calls.fetch_add(1, Ordering::SeqCst);
        check()
    })
    .unwrap();
    let last = calls.load(Ordering::SeqCst) - 1;
    let cost = good.usage().reference_visits - q.previous_usage.reference_visits;
    let body = good.content().to_owned();
    drop(good);
    // The saved expected text is held only for this test; reserve it in subsequent preparations.
    q.reserved_bytes += body.capacity();
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        make(&q, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == last {
                Err(AppError::WorkTimeout)
            } else {
                check()
            }
        })
        .unwrap_err()
        .code(),
        "work_timeout"
    );
    assert_eq!(make(&q, check).unwrap().content(), body);
    let saved = q.reserved_bytes;
    q.reserved_bytes = ValidationRules::baseline().maximum_frozen_bytes;
    assert_eq!(make(&q, check).unwrap_err().code(), "capacity_exceeded");
    q.reserved_bytes = saved;
    q.previous_usage.reference_visits = ValidationRules::baseline().maximum_visits - cost;
    q.previous_usage.source_bytes = ValidationRules::baseline().maximum_source_bytes;
    q.previous_usage.workspace_peak_bytes = ValidationRules::baseline().maximum_frozen_bytes;
    let exact = make(&q, check).unwrap();
    assert_eq!(
        exact.usage().reference_visits,
        ValidationRules::baseline().maximum_visits
    );
    assert_eq!(
        exact.usage().source_bytes,
        ValidationRules::baseline().maximum_source_bytes
    );
    assert_eq!(
        exact.usage().workspace_peak_bytes,
        ValidationRules::baseline().maximum_frozen_bytes
    );
    drop(exact);
    q.previous_usage.reference_visits += 1;
    assert_eq!(make(&q, check).unwrap_err().code(), "capacity_exceeded");
    q.previous_usage = original.previous_usage;
    q.previous_usage.reference_visits = 0;
    assert_eq!(make(&q, check).unwrap_err().code(), "context_conflict");
}
