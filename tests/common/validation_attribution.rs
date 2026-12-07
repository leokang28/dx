//! New consumers reuse the existing small complete and empty comparison publications.
use super::*;
use dx::{
    application::{
        comparison_link_sources::ComparisonLinkRepository,
        comparison_member_sources::ComparisonMemberRepository,
        comparison_model_restoration::RestoredComparisonModels,
        comparison_queries::{ComparisonQueryRepository, ComparisonView},
        comparison_runs::ComparisonRegistration,
        error::AppError,
        research_queries::ResearchQueryRepository,
        validation_attribution::ValidationAttributionDay,
        validation_evaluation_source::ValidationEvaluationSource,
    },
    domain::validation_rules::ValidationRules,
};
use std::sync::atomic::{AtomicUsize, Ordering};

pub(super) async fn assert_original_days(
    pool: &PgPool,
    reg: ComparisonRegistration,
    view: &ComparisonView,
    models: RestoredComparisonModels,
) -> (ComparisonRegistration, RestoredComparisonModels) {
    let pool = pool.clone();
    let view = view.clone();
    // Keep nested physical reads off the SQLx test's poll stack. Reuse these exact models.
    tokio::spawn(async move {
        let reader = PgStore::new(pool.clone());
        let origin = reader.comparison_fixed_origin(&view.context).await.unwrap();
        let source = ValidationEvaluationSource::bind(
            &super::validation_evaluation::manifest(&view, false),
            "main",
            &origin,
            &models,
            &ValidationRules::baseline(),
            0,
            &|| Ok(()),
        )
        .unwrap();
        assert_days(&pool, &reg, &source, &models).await;
        (reg, models)
    })
    .await
    .unwrap()
}

pub(super) async fn assert_days(
    pool: &PgPool,
    reg: &ComparisonRegistration,
    source: &ValidationEvaluationSource<'_>,
    models: &RestoredComparisonModels,
) {
    let before = super::comparison_worker::facts(pool, reg.job_id()).await;
    let old = super::research_registration::old_products(pool).await;
    let single = super::comparison_body_queries::readonly(pool).await;
    Box::pin(super::validation_strata_population::assert_population(
        &single, pool, reg, source, models,
    ))
    .await;
    let original_header = serde_json::to_value(reg.header()).unwrap();
    let days = original_header["days"].as_array().unwrap();
    assert!(
        !days.is_empty(),
        "synthetic original day must exist even with zero candidates"
    );
    for (ordinal, expected_day) in days.iter().enumerate() {
        super::validation_stratification::assert_day(&single, reg, source, ordinal).await;
        let task_pool = single.clone();
        let request = reg.request().clone();
        // The nested original readers get their own poll stack, as in the existing ready fixtures.
        let (links, members, other_links) = tokio::spawn(async move {
            let reader = PgStore::new(task_pool);
            let links = reader.comparison_link_day(&request, ordinal).await.unwrap();
            let members = reader
                .comparison_member_day(&request, ordinal)
                .await
                .unwrap();
            let mut later = request.original.request().unwrap();
            later.read_as_of += chrono::Duration::microseconds(1);
            let other_original = reader.research_view(&later).await.unwrap();
            assert_ne!(other_original.context, request.original);
            let mut other_request = request;
            other_request.original = other_original.context;
            let other_links = reader
                .comparison_link_day(&other_request, ordinal)
                .await
                .unwrap();
            (links, members, other_links)
        })
        .await
        .unwrap();
        let material_before = serde_json::to_vec(&(&links, &members)).unwrap();
        super::validation_attribution_candidates::assert_candidate_pages(
            &PgStore::new(single.clone()),
            reg,
            source,
            models,
            &links,
            &members,
        )
        .await;
        let calls = AtomicUsize::new(0);
        let audit = ValidationAttributionDay::bind(source, &links, &members, 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
        assert_eq!(audit.source_hash(), source.content_hash());
        assert_eq!(audit.original_day().ordinal, ordinal);
        assert_eq!(
            serde_json::to_value(audit.original_day()).unwrap(),
            *expected_day
        );
        assert!(std::ptr::eq(audit.original_links(), links.evidence()));
        assert!(std::ptr::eq(
            audit.original_members(),
            &members.material().evidence
        ));
        assert_eq!(audit.original_day().candidates, links.candidates().len());
        assert_eq!(audit.original_day().candidates, members.candidates().len());
        assert!(audit.retained_bytes() >= material_before.len());
        let encoded = serde_json::to_vec(&audit).unwrap();
        let exact_reserve = ValidationRules::baseline().maximum_frozen_bytes
            - source.retained_bytes()
            - audit.retained_bytes()
            - encoded.len();
        assert!(
            ValidationAttributionDay::bind(source, &links, &members, exact_reserve, &|| Ok(()))
                .is_ok()
        );
        assert_eq!(
            ValidationAttributionDay::bind(source, &links, &members, exact_reserve + 1, &|| Ok(()))
                .unwrap_err()
                .code(),
            "capacity_exceeded"
        );
        let value = serde_json::to_value(&audit).unwrap();
        assert_eq!(
            value["original_links"],
            serde_json::to_value(links.evidence()).unwrap()
        );
        assert_eq!(
            value["original_members"],
            serde_json::to_value(&members.material().evidence).unwrap()
        );
        // Pool counts belong to selected runs, while all predecessor proofs remain available.
        let original = audit.original_members();
        let selected: Vec<_> = original
            .proofs
            .iter()
            .filter(|p| original.selected_runs.contains(&p.run_id))
            .collect();
        assert_eq!(
            selected.iter().map(|p| p.members.len()).sum::<usize>(),
            original.counts.selected_pool_rows
        );
        assert_eq!(
            selected
                .iter()
                .flat_map(|p| &p.members)
                .filter(|m| m.independently_confirmed.is_none())
                .count(),
            original.counts.unknown_members
        );
        assert_eq!(
            original.counts.complete_response_trials,
            original.counts.passed_response_trials + original.counts.failed_response_trials
        );
        if source.view().original.counts.registered == 0 {
            assert_eq!(audit.original_day().candidates, 0);
            assert_eq!(original.counts.selected_pool_rows, 0);
            assert_eq!(original.counts.complete_confirmed_members, None);
        }
        let final_check = calls.load(Ordering::SeqCst) - 1;
        calls.store(0, Ordering::SeqCst);
        assert_eq!(
            ValidationAttributionDay::bind(source, &links, &members, 0, &|| {
                if calls.fetch_add(1, Ordering::SeqCst) == final_check {
                    Err(AppError::WorkTimeout)
                } else {
                    Ok(())
                }
            })
            .unwrap_err()
            .code(),
            "work_timeout"
        );
        for reserved in [usize::MAX, ValidationRules::baseline().maximum_frozen_bytes] {
            assert_eq!(
                ValidationAttributionDay::bind(source, &links, &members, reserved, &|| Ok(()))
                    .unwrap_err()
                    .code(),
                "capacity_exceeded"
            );
        }
        assert_eq!(
            ValidationAttributionDay::bind(source, &other_links, &members, 0, &|| Ok(()))
                .unwrap_err()
                .code(),
            "context_conflict"
        );
        let repeat =
            ValidationAttributionDay::bind(source, &links, &members, 0, &|| Ok(())).unwrap();
        assert_eq!(serde_json::to_vec(&repeat).unwrap(), encoded);
        assert_eq!(
            serde_json::to_vec(&(&links, &members)).unwrap(),
            material_before
        );
    }
    single.close().await;
    assert_eq!(
        super::comparison_worker::facts(pool, reg.job_id()).await,
        before
    );
    assert_eq!(super::research_registration::old_products(pool).await, old);
}
