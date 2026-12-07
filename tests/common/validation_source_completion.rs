//! Actual opaque dependencies on one small original source; rules are covered by unit tests.
use super::{Case, calibration};
use dx::{
    application::{
        error::AppError,
        validation_calibration_preparation::{
            PreparedValidationCalibration, prepare_validation_calibration,
        },
        validation_dependencies::ValidationDependencySource,
        validation_discovery_preparation::{
            ValidationDiscoveryPreparation, prepare_validation_discovery,
        },
        validation_input_preparation::{PreparedValidationInputPage, ValidationInputPreparation},
        validation_input_reads::ValidationInputReader,
        validation_original_day_preparation::{
            PreparedValidationOriginalDay, ValidationOriginalDayPreparation,
            prepare_validation_original_day,
        },
        validation_page_audit_preparation::{
            PreparedValidationPageAudit, ValidationPageAuditPreparation,
            prepare_validation_page_audit,
        },
        validation_raw_diagnostics::{
            PreparedValidationRawDiagnostics, ValidationRawDiagnosticsPreparation,
            prepare_validation_raw_diagnostics,
        },
        validation_source_completion::{
            ValidationSourceCompletion, ValidationSourceCompletionQuery, ValidationSourceEvidence,
        },
        validation_statistics_inputs::{
            ValidationStatisticsInputQuery, ValidationStatisticsInputReader,
            ValidationStatisticsInputRepository,
        },
        validation_statistics_registration::{
            ValidationStatisticsQuery, ValidationStatisticsUsage,
        },
        validation_work_plan::{ValidationStatisticsPlan, ValidationStatisticsWork},
    },
    domain::{
        policy::content_hash, validation_rules::ValidationRules,
        validation_scope::ValidationComponent,
    },
    infrastructure::facts::PgStore,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use std::time::Instant;

enum Evidence {
    Day(Box<PreparedValidationOriginalDay>),
    Page(
        Box<PreparedValidationInputPage>,
        Box<PreparedValidationPageAudit>,
    ),
    Raw(Box<PreparedValidationRawDiagnostics>),
    Calibration(Box<PreparedValidationCalibration>),
}
impl Evidence {
    fn borrowed(&self) -> ValidationSourceEvidence<'_> {
        match self {
            Self::Day(v) => ValidationSourceEvidence::OriginalDay(v),
            Self::Page(input, audit) => ValidationSourceEvidence::EvaluationPage { input, audit },
            Self::Raw(v) => ValidationSourceEvidence::RawDiagnostics(v),
            Self::Calibration(v) => ValidationSourceEvidence::Calibration(v),
        }
    }
    fn retained(&self) -> usize {
        match self {
            Self::Day(v) => v.retained_bytes(),
            Self::Page(p, a) => p.retained_bytes() + a.retained_bytes(),
            Self::Raw(v) => v.retained_bytes(),
            Self::Calibration(v) => v.retained_bytes(),
        }
    }
    fn usage(&self) -> ValidationStatisticsUsage {
        match self {
            Self::Day(v) => v.usage(),
            Self::Page(_, a) => a.usage(),
            Self::Raw(v) => v.usage(),
            Self::Calibration(v) => v.usage(),
        }
    }
    fn reference(&self) -> Value {
        let (ordinal, unit, result, audit) = match self {
            Self::Day(v) => (v.unit_ordinal(), v.unit_hash(), v.content_hash(), None),
            Self::Page(p, a) => (
                a.unit_ordinal(),
                a.unit_hash(),
                p.content_hash(),
                Some(a.content_hash()),
            ),
            Self::Raw(v) => (v.unit_ordinal(), v.unit_hash(), v.content_hash(), None),
            Self::Calibration(v) => (v.unit_ordinal(), v.unit_hash(), v.content_hash(), None),
        };
        json!({"ordinal":ordinal,"unit_hash":unit,"result_hash":result,"page_audit_hash":audit})
    }
}

pub(super) async fn verify(
    pool: &PgPool,
    case: &Case<'_>,
    plan: &ValidationStatisticsPlan,
    reserved: usize,
) {
    let started = Instant::now();
    let one = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .connect_with(
            pool.connect_options()
                .as_ref()
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let store = PgStore::for_fixtures(one.clone());
    let q = calibration::request(case, plan, 0, ValidationComponent::B0Historical);
    let fixed = reserved + q.reserved_bytes + 65536;
    let mut held = fixed;
    let mut usage = q.previous_usage;
    // Each original unit has its own existing deadline. The completion collector starts
    // only after these preceding units are ready; no timeout or cost is reset inside it.
    let mut evidence = Vec::new();
    for unit in plan.units() {
        let prepared = match unit.work {
            ValidationStatisticsWork::OriginalDay {
                source_index: 0,
                day_ordinal,
                ..
            } => Evidence::Day(
                Box::pin(prepare_validation_original_day(
                    &store,
                    ValidationOriginalDayPreparation {
                        protocol_id: case.id,
                        source_index: 0,
                        day_ordinal,
                        plan,
                        encoding: case.encoding,
                        previous_usage: usage,
                        reserved_bytes: held,
                        timeout_seconds: 300,
                    },
                    &|| Ok(()),
                ))
                .await
                .unwrap()
                .into(),
            ),
            ValidationStatisticsWork::EvaluationPage {
                source_index: 0,
                page_ordinal,
                ..
            } => {
                let (page, read) =
                    Box::pin(capture_page(&store, case, plan, page_ordinal, usage, held)).await;
                usage = read;
                let audit = Box::pin(prepare_validation_page_audit(
                    &store,
                    ValidationPageAuditPreparation {
                        protocol_id: case.id,
                        source_index: 0,
                        plan,
                        encoding: case.encoding,
                        page: &page,
                        previous_usage: usage,
                        reserved_bytes: held,
                        timeout_seconds: 300,
                    },
                    &|| Ok(()),
                ))
                .await
                .unwrap();
                Evidence::Page(Box::new(page), Box::new(audit))
            }
            ValidationStatisticsWork::SourceRawDiagnostics {
                source_index: 0,
                component,
            } => Evidence::Raw(
                Box::pin(prepare_validation_raw_diagnostics(
                    &store,
                    ValidationRawDiagnosticsPreparation {
                        protocol_id: case.id,
                        source_index: 0,
                        component,
                        plan,
                        encoding: case.encoding,
                        previous_usage: usage,
                        reserved_bytes: held,
                        timeout_seconds: 300,
                    },
                    &|| Ok(()),
                ))
                .await
                .unwrap()
                .into(),
            ),
            ValidationStatisticsWork::Calibration {
                source_index: 0,
                component,
            } => {
                let mut q = calibration::request(case, plan, 0, component);
                q.previous_usage = usage;
                q.reserved_bytes = held;
                Evidence::Calibration(
                    Box::pin(prepare_validation_calibration(&store, q, &|| Ok(())))
                        .await
                        .unwrap()
                        .into(),
                )
            }
            ValidationStatisticsWork::SourceComplete { source_index: 0 } => break,
            _ => panic!("single original source must be the first complete block"),
        };
        assert!(prepared.usage().source_bytes >= usage.source_bytes);
        assert!(prepared.usage().reference_visits >= usage.reference_visits);
        usage = prepared.usage();
        held += prepared.retained();
        assert!(held < ValidationRules::baseline().maximum_frozen_bytes);
        evidence.push(prepared);
    }
    let discovery = Box::pin(prepare_validation_discovery(
        &store,
        ValidationDiscoveryPreparation {
            protocol_id: case.id,
            source_index: 0,
            plan,
            encoding: case.encoding,
            previous_usage: usage,
            reserved_bytes: held,
            timeout_seconds: 300,
        },
        &|| Ok(()),
    ))
    .await
    .unwrap();
    usage = discovery.usage();
    held += discovery.retained_bytes();
    let query = || ValidationSourceCompletionQuery {
        protocol_id: case.id,
        source_index: 0,
        plan,
        encoding: case.encoding,
        previous_usage: usage,
        reserved_bytes: fixed,
        timeout_seconds: 300,
    };
    let mut complete = ValidationSourceCompletion::new(query(), &|| Ok(())).unwrap();
    assert!(
        complete
            .finish(
                &discovery,
                complete.usage(),
                held - fixed - discovery.retained_bytes(),
                &|| Ok(())
            )
            .is_err()
    );
    let rows = discovery.registered_samples();
    let mut refs = Vec::new();
    let mut expected_input = None;
    for (index, e) in evidence.iter().enumerate() {
        let reserved = held - fixed - e.retained();
        if index == 0 {
            assert!(matches!(
                complete.accept(e.borrowed(), complete.usage(), reserved, &|| Err(
                    AppError::WorkTimeout
                )),
                Err(AppError::WorkTimeout)
            ));
            assert_eq!(complete.accepted_units(), 0);
        }
        complete
            .accept(e.borrowed(), complete.usage(), reserved, &|| Ok(()))
            .unwrap();
        assert_eq!(complete.accepted_units(), index + 1);
        let reference = e.reference();
        held += 4 * serde_json::to_vec(&reference).unwrap().len();
        refs.push(reference);
        if let Evidence::Raw(v) = e {
            let root = content_hash(v.input()).unwrap();
            if let Some(original) = &expected_input {
                assert_eq!(&root, original);
            }
            expected_input = Some(root);
        }
    }
    let result = complete
        .finish(
            &discovery,
            complete.usage(),
            held - fixed - discovery.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
    let body: Value = serde_json::from_str(result.content()).unwrap();
    held += result.retained_bytes() + 4 * result.content().len();
    assert_eq!(result.protocol_id(), case.id);
    assert_eq!(result.source_index(), 0);
    assert_eq!(result.statistics_hash(), case.encoding.content_hash());
    assert_eq!(result.plan_hash(), plan.content_hash());
    assert_eq!(result.unit_ordinal(), discovery.unit_ordinal());
    assert_eq!(result.unit_hash(), discovery.unit_hash());
    assert_eq!(body["dependencies"], Value::Array(refs));
    assert_eq!(body["registered_samples"], rows);
    assert_eq!(body["evaluation_pages"], usize::from(rows > 0));
    assert_eq!(body["published_input_hash"], expected_input.unwrap());
    assert_eq!(body["discovery_hash"], discovery.content_hash());
    assert_eq!(body["discovery_content"], discovery.content());
    assert_eq!(content_hash(&body).unwrap(), result.content_hash());
    let again = complete
        .finish(
            &discovery,
            complete.usage(),
            held - fixed - discovery.retained_bytes(),
            &|| Ok(()),
        )
        .unwrap();
    assert_eq!(again.content(), result.content());
    assert_eq!(again.content_hash(), result.content_hash());
    assert!(again.usage().reference_visits > result.usage().reference_visits);
    assert_eq!(again.usage().source_bytes, result.usage().source_bytes);
    assert_eq!(one.size(), 1);
    one.close().await;
    eprintln!(
        "complete source: rows={rows} units={} all original days/pages, eight raw/calibration pairs, exact input/audit roots and complete Summary; readonly single connection, repeat/cancel preserved; elapsed={:.3}s",
        evidence.len(),
        started.elapsed().as_secs_f64()
    );
}

async fn capture_page(
    store: &PgStore,
    case: &Case<'_>,
    plan: &ValidationStatisticsPlan,
    ordinal: usize,
    usage: ValidationStatisticsUsage,
    reserved: usize,
) -> (PreparedValidationInputPage, ValidationStatisticsUsage) {
    // These two existing fixtures have zero or one page; no repeated full-prefix capture.
    assert_eq!(ordinal, 0);
    let reader = store
        .statistics_validation_inputs(
            ValidationStatisticsInputQuery {
                statistics: ValidationStatisticsQuery {
                    protocol_id: case.id,
                    expected: case.encoding,
                    reserved_bytes: reserved + plan.retained_bytes() + 65536,
                    previous_source_bytes: usage.source_bytes,
                    previous_visits: usage.reference_visits,
                    timeout_seconds: 300,
                },
                source_index: 0,
            },
            &|| Ok(()),
        )
        .await
        .unwrap();
    let raw = reader.input();
    let source = raw
        .inputs()
        .source(
            reserved
                + plan.retained_bytes()
                + case.encoding.retained_bytes()
                + reader.statistics().retained_bytes()
                + 65536,
            &|| raw.check(),
        )
        .unwrap();
    let dependencies =
        ValidationDependencySource::bind(&source, raw.inputs().original().research(), 0, &|| {
            raw.check()
        })
        .unwrap();
    let mut preparation =
        ValidationInputPreparation::new(raw.inputs(), &source, &dependencies, 0, &|| raw.check())
            .unwrap();
    let raw_page = raw
        .page(
            0,
            source.retained_bytes() + dependencies.retained_bytes() + preparation.retained_bytes(),
        )
        .await
        .unwrap();
    let page = preparation
        .accept(&raw_page, raw_page.retained_bytes(), &|| raw.check())
        .unwrap();
    drop(raw_page);
    drop(preparation);
    drop(dependencies);
    drop(source);
    let read = reader.close().await.unwrap();
    (
        page,
        ValidationStatisticsUsage {
            source_bytes: read.source_bytes,
            reference_visits: read.reference_visits,
            workspace_peak_bytes: ValidationRules::baseline().maximum_frozen_bytes,
        },
    )
}
