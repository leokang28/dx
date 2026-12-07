//! Synthetic source products, complete matrix composition, and disposable real PostgreSQL.
use super::{
    research_sources::{drive_to, request, setup, view},
    *,
};
use dx::{
    application::{
        history_runs::HistoryRepository,
        research_capability_sources::{CapabilityDayInputs, assemble_capability_day},
        research_inputs::ResearchSourceRepository,
    },
    domain::{
        research_capabilities::{
            ResearchBaseline as B, ResearchCapabilityEvidence as E,
            ResearchCapabilityStatus as Status, ResearchFeatureFamily as F,
        },
        research_request::ResearchRunRequest,
    },
};

#[sqlx::test(migrations = "./migrations")]
async fn research_capability_sources_complete_prefix_repeats_on_one_readonly_connection(
    pool: PgPool,
) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 1).await;
    let first = request(&[view(&store, parent, 0, history.sources[0].as_of).await]);
    let single_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let single = PgStore::new(single_pool.clone());
    let old = single.research_capabilities(&first).await.unwrap();
    drive_to(&store, parent, 2).await;
    assert_eq!(
        old.content_hash,
        single
            .research_capabilities(&first)
            .await
            .unwrap()
            .content_hash
    );
    let full = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    let result = single.research_capabilities(&full).await.unwrap();
    assert_eq!(result.days.len(), 2);
    assert_eq!(result.days[0].content_hash, old.days[0].content_hash);
    assert_eq!(
        result.history.content_hash,
        store
            .research_history_index(&full)
            .await
            .unwrap()
            .content_hash
    );
    assert!(result.matrix.limited_scope && !result.matrix.research_eligible);
    assert_eq!(result.matrix.baselines[&B::B3].status, Status::Unsupported);
    // Qualification-only empty design: consume the actual full source matrix, not a
    // caller-declared capability. This does not claim a complete comparison run.
    {
        use dx::domain::{
            comparison_linear::{
                ComparisonCandidateFitStatus, ComparisonTrainingExclusion, fit_b3_candidates,
            },
            comparison_models::comparison_model_schema,
            comparison_rules::ComparisonRules,
            comparison_scaling::ComparisonScalingBuilder,
            comparison_statistics::{ComparisonStatisticsBuilder, ComparisonStatisticsContext},
        };
        let rules = ComparisonRules::baseline();
        let schema = comparison_model_schema(&result.matrix, &rules).unwrap();
        let scaler = ComparisonScalingBuilder::new(&schema, full.track, B::B3, 0, &rules)
            .unwrap()
            .finish()
            .unwrap();
        let context = ComparisonStatisticsContext {
            schema: &schema,
            scaler: &scaler,
            target: &full.target,
            expected_samples: 0,
            rules: &rules,
        };
        let statistics = ComparisonStatisticsBuilder::new(context)
            .unwrap()
            .finish()
            .unwrap();
        let model = fit_b3_candidates(&result.matrix, context, &statistics).unwrap();
        assert_eq!(
            model.original_capability(),
            &result.matrix.baselines[&B::B3]
        );
        assert!(
            model
                .original_capability()
                .missing_families
                .contains(&F::HistoricalConcept)
        );
        assert!(
            model
                .original_capability()
                .limitations
                .iter()
                .any(|r| r
                    == "historical_concept:no_registered_historical_concept_membership_source")
        );
        assert!(
            model
                .training()
                .exclusions
                .contains(&ComparisonTrainingExclusion::Unsupported)
        );
        assert_eq!(model.scaler().columns().len(), 11);
        assert_eq!(model.candidates().len(), 3);
        assert!(model.candidates().iter().all(|c| c.status
            == ComparisonCandidateFitStatus::TrainingUnavailable
            && c.solution.is_none()));
    }
    assert_eq!(result.matrix.baselines[&B::B6].status, Status::Unsupported);
    assert!(
        result.matrix.baselines[&B::B6]
            .missing_families
            .contains(&F::States)
    );
    // The real complete reader's missing States cannot be upgraded by the new B6 entry.
    // This empty design proves the source capability gate, not an executed comparison.
    {
        use dx::domain::{
            comparison_linear::{ComparisonTrainingExclusion, fit_b6_candidates},
            comparison_models::comparison_model_schema,
            comparison_rules::ComparisonRules,
            comparison_scaling::ComparisonScalingBuilder,
            comparison_statistics::{ComparisonStatisticsBuilder, ComparisonStatisticsContext},
        };
        let rules = ComparisonRules::baseline();
        let schema = comparison_model_schema(&result.matrix, &rules).unwrap();
        let scaler = ComparisonScalingBuilder::new(&schema, full.track, B::B6, 0, &rules)
            .unwrap()
            .finish()
            .unwrap();
        let context = ComparisonStatisticsContext {
            schema: &schema,
            scaler: &scaler,
            target: &full.target,
            expected_samples: 0,
            rules: &rules,
        };
        let statistics = ComparisonStatisticsBuilder::new(context)
            .unwrap()
            .finish()
            .unwrap();
        let model = fit_b6_candidates(&result.matrix, context, &statistics).unwrap();
        assert_eq!(
            model.original_capability(),
            &result.matrix.baselines[&B::B6]
        );
        assert!(
            model
                .training()
                .exclusions
                .contains(&ComparisonTrainingExclusion::Unsupported)
        );
        assert_eq!(
            model.scaler().columns().len(),
            schema.model(B::B6).columns().len()
        );
        assert_eq!(
            model
                .scaler()
                .columns()
                .iter()
                .filter(|c| c.key.starts_with("state_"))
                .count(),
            14
        );
        assert_eq!(model.candidates().len(), 3);
        assert!(model.candidates().iter().all(|c| c.solution.is_none()));
    }
    for day in &result.days {
        let n = day.ordinal;
        assert_eq!(day.day, result.matrix.sources[n]);
        assert_eq!(day.day.families.len(), 11);
        assert_eq!(day.evidence_hashes.len(), 11);
        for family in [
            F::HistoricalIndustry,
            F::HistoricalStyle,
            F::HistoricalConcept,
            F::ValidatedMembers,
            F::States,
        ] {
            assert!(matches!(day.day.families[&family], E::Missing { .. }));
        }
        assert_eq!(day.counts.members.complete_confirmed_members, None);
        assert_eq!(day.counts.observed_business_links, None);
        assert!(day.counts.states.unknown_metric_cells > 0);
        let market = store.research_market_evidence(&full, n).await.unwrap();
        let news = store.research_news_evidence(&full, n).await.unwrap();
        let groups = store.research_group_evidence(&full, n).await.unwrap();
        let links = store.research_link_evidence(&full, n).await.unwrap();
        let members = store.research_member_evidence(&full, n).await.unwrap();
        let states = store.research_state_evidence(&full, n).await.unwrap();
        for (family, hash) in [
            (F::PriceHistory, market.content_hash),
            (F::News, news.content_hash),
            (F::AbnormalGroups, groups.content_hash),
            (F::DynamicLinks, links.content_hash),
            (F::ValidatedMembers, members.content_hash),
            (F::States, states.content_hash),
        ] {
            assert_eq!(day.evidence_hashes[&family], hash);
        }
        for evidence in day.day.families.values() {
            if let E::Available {
                known_at,
                received_at,
                ..
            } = evidence
            {
                assert!(known_at.at().unwrap() <= day.day.as_of);
                assert!(*received_at > day.day.as_of);
            }
        }
    }
    // No caller-controlled capability can enter this read request.
    let mut forged = serde_json::to_value(&full).unwrap();
    forged["capabilities"] = serde_json::json!({"historical_concept":"available"});
    assert!(serde_json::from_value::<ResearchRunRequest>(forged).is_err());
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_vec(&result).unwrap(),
        serde_json::to_vec(&single.research_capabilities(&full).await.unwrap()).unwrap()
    );
    single_pool.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_capability_sources_independent_state_cannot_restore_missing_base_factors(
    pool: PgPool,
) {
    let (store, req) = tokio::spawn(async move {
        super::research_member_response::state_independent_label_fixture(&pool).await
    })
    .await
    .unwrap();
    let value = store.research_capabilities(&req).await.unwrap();
    let day = &value.days[0];
    for family in [F::News, F::DynamicLinks, F::ValidatedMembers, F::States] {
        assert!(
            matches!(day.day.families[&family], E::Available { .. }),
            "{family:?}"
        );
    }
    assert_eq!(day.counts.members.complete_confirmed_members, Some(4));
    assert_eq!(day.counts.states.qualified_state_labels, 1);
    for baseline in [B::B2, B::B4, B::B5, B::B6] {
        let base = &value.matrix.baselines[&baseline];
        assert_eq!(base.status, Status::Degraded, "{base:?}");
        assert!(base.actual_name.starts_with("B1+market_proxy"));
        assert!(base.missing_families.contains(&F::HistoricalIndustry));
        assert!(base.missing_families.contains(&F::HistoricalStyle));
    }
    assert_eq!(value.matrix.baselines[&B::B3].status, Status::Unsupported);
    assert!(!value.matrix.research_eligible);
}

#[sqlx::test(migrations = "./migrations")]
async fn research_capability_sources_reject_mixed_evidence_even_with_rehashed_dtos(pool: PgPool) {
    let (store, history, parent) = setup(&pool).await;
    drive_to(&store, parent, 2).await;
    let req = request(&[view(&store, parent, 1, history.sources[1].as_of).await]);
    let source = store.history_input(parent).await.unwrap().days.remove(0);
    let market = store.research_market_evidence(&req, 0).await.unwrap();
    let mut news = store.research_news_evidence(&req, 0).await.unwrap();
    let groups = store.research_group_evidence(&req, 0).await.unwrap();
    let mut links = store.research_link_evidence(&req, 0).await.unwrap();
    let members = store.research_member_evidence(&req, 0).await.unwrap();
    let states = store.research_state_evidence(&req, 0).await.unwrap();
    let assemble =
        |news: &dx::application::research_news::ResearchNewsEvidence,
         links: &dx::application::research_links::ResearchLinkEvidence| {
            assemble_capability_day(
                0,
                CapabilityDayInputs {
                    source: &source,
                    market: &market,
                    news,
                    groups: &groups,
                    links,
                    members: &members,
                    states: &states,
                },
                &req.rules,
            )
        };
    let original = assemble(&news, &links).unwrap();
    assert_eq!(
        original.content_hash,
        store.research_capabilities(&req).await.unwrap().days[0].content_hash
    );
    let other = store.research_news_evidence(&req, 1).await.unwrap();
    assert_eq!(
        assemble(&other, &links).unwrap_err().field,
        "research_capability_source_binding"
    );
    news.report_id = Uuid::from_u128(998);
    news.content_hash = news.fingerprint(&req.rules).unwrap();
    assert_eq!(
        assemble(&news, &links).unwrap_err().field,
        "research_capability_source_binding"
    );
    news = store.research_news_evidence(&req, 0).await.unwrap();
    links.news_evidence_hash = "a".repeat(64);
    links.content_hash = links.fingerprint(&req.rules).unwrap();
    assert_eq!(
        assemble(&news, &links).unwrap_err().field,
        "research_capability_source_binding"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_capability_sources_unknown_group_control_and_damaged_state_remain_distinct(
    pool: PgPool,
) {
    let (store, req) =
        super::research_groups::fixture(&pool, super::research_groups::Case::PartialGroup, false)
            .await;
    let value = store.research_capabilities(&req).await.unwrap();
    let counts = &value.days[0].counts;
    assert_eq!(counts.observed_groups, Some(1));
    assert_eq!(counts.passed_null_groups, None);
    assert_eq!(counts.observed_business_links, None);
    assert_eq!(counts.members.complete_confirmed_members, None);
    let state = store.research_state_inventory(&req, 0).await.unwrap();
    assert!(!state.selected.is_empty());
    sqlx::query("ALTER TABLE theme_state_snapshot DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_state_snapshot SET state='inactive' WHERE run_id=$1")
        .bind(state.selected[0].receipt.child_id)
        .execute(&pool)
        .await
        .unwrap();
    assert!(store.research_capabilities(&req).await.is_err());
}
