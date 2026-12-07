//! The existing complete plan supplies actual pages; no new upstream job or SQLx fixture.
use dx::{
    application::{
        validation_agreement::ValidationAgreementPage,
        validation_attribution_projection::ValidationAttributionProjector,
        validation_dependencies::ValidationDependencySource,
        validation_dependency_inventory::ValidationDependencyScenarioBinding as Binding,
        validation_input_preparation::{PreparedValidationInputPage, ValidationInputPreparation},
        validation_input_reads::ValidationInputReader,
        validation_manifest::ValidationScenarioKind,
        validation_page_audit_preparation::{
            ValidationPageAuditPreparation, prepare_validation_page_audit,
        },
        validation_statistics_encoding::ValidationStatisticsEncoding,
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
        policy::content_hash, validation_hypotheses::ValidationHypothesisScope,
        validation_rules::ValidationRules, validation_scope::ValidationComponent as C,
    },
    infrastructure::facts::PgStore,
};
use serde_json::Value;
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{collections::BTreeSet, sync::Arc};
use uuid::Uuid;

pub(super) async fn verify(
    pool: &PgPool,
    id: Uuid,
    encoding: Arc<ValidationStatisticsEncoding>,
    plan: Arc<ValidationStatisticsPlan>,
    reserved: usize,
) {
    let pool = pool.clone();
    tokio::spawn(
        async move { Box::pin(verify_inner(&pool, id, &encoding, &plan, reserved)).await },
    )
    .await
    .unwrap();
}

async fn unchanged(pool: &PgPool, id: Uuid) -> Value {
    sqlx::query_scalar("SELECT jsonb_build_object('plan',(SELECT to_jsonb(p) FROM validation_statistics_plan p WHERE job_id=$1),'receipts',(SELECT jsonb_agg(to_jsonb(r) ORDER BY ordinal) FROM validation_statistics_receipt r WHERE job_id=$1),'evaluation',(SELECT jsonb_agg(to_jsonb(p) ORDER BY source_ordinal,ordinal) FROM validation_evaluation_page p WHERE job_id=$1))")
        .bind(id).fetch_one(pool).await.unwrap()
}
struct Case<'a> {
    id: Uuid,
    encoding: &'a ValidationStatisticsEncoding,
    plan: &'a ValidationStatisticsPlan,
    reserved: usize,
}
impl Case<'_> {
    fn usage(&self) -> ValidationStatisticsUsage {
        ValidationStatisticsUsage {
            source_bytes: 17,
            reference_visits: self
                .encoding
                .reference_visits()
                .max(self.plan.reference_visits()),
            workspace_peak_bytes: 65536,
        }
    }
    fn query<'a>(
        &'a self,
        page: &'a PreparedValidationInputPage,
    ) -> ValidationPageAuditPreparation<'a> {
        ValidationPageAuditPreparation {
            protocol_id: self.id,
            source_index: 0,
            plan: self.plan,
            encoding: self.encoding,
            page,
            previous_usage: self.usage(),
            reserved_bytes: self.reserved,
            timeout_seconds: 300,
        }
    }
}

async fn verify_inner(
    pool: &PgPool,
    id: Uuid,
    encoding: &ValidationStatisticsEncoding,
    plan: &ValidationStatisticsPlan,
    reserved: usize,
) {
    let pages = plan
        .units()
        .iter()
        .filter_map(|u| {
            if let ValidationStatisticsWork::EvaluationPage {
                source_index: 0,
                page_ordinal,
                ..
            } = u.work
            {
                Some(page_ordinal)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    if pages.is_empty() {
        return;
    } // No invented evaluation page for a true empty source.
    let before = unchanged(pool, id).await;
    let one = PgPoolOptions::new()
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
    let case = Case {
        id,
        encoding,
        plan,
        reserved: reserved + 4 * serde_json::to_vec(&before).unwrap().len(),
    };
    for ordinal in BTreeSet::from([0, *pages.last().unwrap()]) {
        let (page, expected_rows, expected_pairs) = Box::pin(capture(&store, &case, ordinal)).await;
        let expected_bytes = 4 * serde_json::to_vec(&(&expected_rows, &expected_pairs))
            .unwrap()
            .len();
        let mut query = case.query(&page);
        query.reserved_bytes += expected_bytes;
        let actual = Box::pin(prepare_validation_page_audit(&store, query, &|| Ok(())))
            .await
            .unwrap();
        let body: Value = serde_json::from_str(actual.content()).unwrap();
        assert_eq!(body["version"], "m4-validation-page-audit-preparation-v1");
        assert_eq!(body["identity"]["protocol_id"], id.to_string());
        assert_eq!(body["statistics_hash"], encoding.content_hash());
        assert_eq!(body["plan_hash"], plan.content_hash());
        assert_eq!(body["input_hash"], page.content_hash());
        assert_eq!(body["evaluation_hash"], page.evaluation().content_hash());
        assert_eq!(body["attribution"], Value::Array(expected_rows));
        let agreements = body["agreements"].as_array().unwrap();
        assert_eq!(agreements.len(), expected_pairs.len());
        for (actual, ((candidate, baseline), expected)) in agreements.iter().zip(expected_pairs) {
            assert_eq!(
                actual["candidate"],
                serde_json::to_value(candidate).unwrap()
            );
            assert_eq!(actual["baseline"], serde_json::to_value(baseline).unwrap());
            assert!(!actual["scope_indices"].as_array().unwrap().is_empty());
            assert_eq!(actual["original_policy"], expected);
        }
        let unit = plan.units().iter().find(|u| matches!(u.work, ValidationStatisticsWork::EvaluationPage { source_index:0, page_ordinal, .. } if page_ordinal == ordinal)).unwrap();
        assert_eq!(actual.unit_ordinal(), unit.ordinal);
        assert_eq!(body["unit_hash"], unit.content_hash);
        assert_eq!(actual.unit_hash(), unit.content_hash);
        assert_eq!(actual.page_ordinal(), ordinal);
        assert_eq!(actual.first_sample(), page.first_sample());
        assert_eq!(actual.samples(), page.evaluation().rows().len());
        assert_eq!(actual.input_hash(), page.content_hash());
        assert_eq!(actual.content_hash(), content_hash(&body).unwrap());
        assert!(actual.usage().source_bytes > case.usage().source_bytes);
        let mut query = case.query(&page);
        query.previous_usage = actual.usage();
        query.reserved_bytes +=
            expected_bytes + actual.retained_bytes() + 4 * serde_json::to_vec(&body).unwrap().len();
        let again = Box::pin(prepare_validation_page_audit(&store, query, &|| Ok(())))
            .await
            .unwrap();
        assert_eq!(again.content(), actual.content());
        assert_eq!(again.content_hash(), actual.content_hash());
        assert!(again.usage().source_bytes > actual.usage().source_bytes);
        assert!(again.usage().reference_visits > actual.usage().reference_visits);
        let mut invalid = case.query(&page);
        invalid.protocol_id = Uuid::new_v4();
        assert_eq!(
            prepare_validation_page_audit(&store, invalid, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        let mut invalid = case.query(&page);
        invalid.reserved_bytes = ValidationRules::baseline().maximum_frozen_bytes;
        assert_eq!(
            prepare_validation_page_audit(&store, invalid, &|| Ok(()))
                .await
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        eprintln!(
            "actual page audit: page={} first={} rows={} days={} contrasts={} complete original diagnostics and canonical replay before own publication verified",
            ordinal,
            actual.first_sample(),
            actual.samples(),
            body["days"].as_array().unwrap().len(),
            agreements.len()
        );
    }
    assert_eq!(unchanged(pool, id).await, before);
    assert_eq!(one.size(), 1);
    one.close().await;
}

async fn capture(
    store: &PgStore,
    case: &Case<'_>,
    target: usize,
) -> (
    PreparedValidationInputPage,
    Vec<Value>,
    Vec<((C, C), Value)>,
) {
    let reader = store
        .statistics_validation_inputs(
            ValidationStatisticsInputQuery {
                statistics: ValidationStatisticsQuery {
                    protocol_id: case.id,
                    expected: case.encoding,
                    reserved_bytes: case.reserved + case.plan.retained_bytes() + 65536,
                    previous_source_bytes: case.usage().source_bytes,
                    previous_visits: case.usage().reference_visits,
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
            case.reserved
                + case.plan.retained_bytes()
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
    let mut selected = None;
    for ordinal in 0..=target {
        let raw_page = raw
            .page(
                ordinal,
                dependencies.retained_bytes()
                    + source.retained_bytes()
                    + preparation.retained_bytes(),
            )
            .await
            .unwrap();
        let page = preparation.accept(&raw_page, 0, &|| raw.check()).unwrap();
        if ordinal == target {
            selected = Some(page);
        }
    }
    let page = selected.unwrap();
    let days = &raw
        .inputs()
        .original()
        .research()
        .prepared
        .source
        .day_sources;
    let mut expected_rows = vec![None; page.evaluation().rows().len()];
    let mut held =
        page.retained_bytes() + dependencies.retained_bytes() + preparation.retained_bytes();
    for (ordinal, day) in days.iter().enumerate() {
        let indices = page
            .evaluation()
            .rows()
            .iter()
            .enumerate()
            .filter_map(|(index, row)| {
                let context = &row.original().context;
                (context.trigger_at == day.as_of
                    && context.mode == day.mode
                    && context.provenance == day.provenance)
                    .then_some(index)
            })
            .collect::<Vec<_>>();
        if indices.is_empty() {
            continue;
        }
        let pair = raw
            .attribution_day(ordinal, source.retained_bytes() + held)
            .await
            .unwrap();
        let projector =
            ValidationAttributionProjector::new(&source, &pair.0, &pair.1, held, &|| raw.check())
                .unwrap();
        let bound = projector
            .bind_page(page.evaluation(), 0, &|| raw.check())
            .unwrap();
        for index in indices {
            assert!(expected_rows[index].is_none());
            let row = bound.project(index, held, &|| raw.check()).unwrap();
            held += 4 * serde_json::to_vec(&row).unwrap().len();
            expected_rows[index] = Some(serde_json::to_value(row).unwrap());
        }
    }
    let request = raw.inputs().registration().document().request();
    let scenarios = raw.inputs().registration().document().parent().scenarios();
    let main = request
        .manifest
        .scenarios
        .iter()
        .zip(scenarios)
        .any(|(s, a)| {
            matches!(s.evaluation, ValidationScenarioKind::Main { .. })
                && matches!(a.binding, Binding::Actual { source_index: 0 })
        });
    let mut pairs = BTreeSet::from([
        (C::B6, C::B1),
        (C::B6, C::B2),
        (C::B6, C::B4),
        (C::B6, C::B5),
    ]);
    for h in request
        .hypotheses
        .families
        .iter()
        .flat_map(|f| &f.hypotheses)
    {
        let selected = match &h.scope {
            ValidationHypothesisScope::MainTests {} => main,
            ValidationHypothesisScope::ScenarioTest { scenario_id } => scenarios.iter().any(|s| {
                &s.scenario_id == scenario_id
                    && matches!(
                        s.binding,
                        Binding::Actual { source_index: 0 }
                            | Binding::ReusedMain { source_index: 0 }
                    )
            }),
        };
        if selected {
            pairs.insert((h.candidate, h.baseline));
        }
    }
    let mut expected_pairs = Vec::new();
    for pair in pairs {
        let audit =
            ValidationAgreementPage::bind(&source, page.evaluation(), pair, held, &|| raw.check())
                .unwrap();
        held += 4 * serde_json::to_vec(&audit).unwrap().len();
        expected_pairs.push((pair, serde_json::to_value(audit).unwrap()));
    }
    drop(preparation);
    drop(dependencies);
    drop(source);
    reader.close().await.unwrap();
    (
        page,
        expected_rows.into_iter().map(Option::unwrap).collect(),
        expected_pairs,
    )
}
