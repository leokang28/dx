//! Synthetic source-shaped fixtures in disposable PostgreSQL, never real member evidence.
use super::{
    research_members::{Selection, fixture},
    research_sources::{domain, drive_to, request, view},
    *,
};
use dx::{
    application::{
        history_runs::HistoryRepository, member_runs::MemberRepository,
        research_inputs::ResearchSourceRepository,
    },
    domain::{
        history_request::HistoryRunRequest, member_request::MemberRunRequest,
        member_rules::MemberRules, research_request::ResearchRunRequest,
        theme_result::ThemeObservation,
    },
};
use std::time::Duration;

#[sqlx::test(migrations = "./migrations")]
async fn research_member_facts_use_original_earlier_news_and_deduplicate_predecessor_sources(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Selection::CorePredecessor, false).await;
    let inventory = store.research_member_inventory(&req, 0).await.unwrap();
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(single.clone());
    let result = reader.research_member_fact_inputs(&req, 0).await.unwrap();
    assert_eq!(result.inventory.content_hash, inventory.content_hash);
    assert_eq!(result.inventory.runs.len(), 2);
    assert_eq!(
        result.sources.len(),
        1,
        "both runs bind the same original evidence, not the later report"
    );
    let source = &result.sources[0];
    let selected = result
        .inventory
        .runs
        .iter()
        .find(|r| result.inventory.selected_runs.contains(&r.run.id))
        .unwrap();
    assert!(source.report.as_of < selected.run.context.as_of);
    assert_ne!(source.report.id, selected.run.evaluation_report_id);
    assert_eq!(source.evidence.id, selected.run.evidence_run_id);
    assert_eq!(source.news.len(), 1);
    assert!(source.business.is_empty());
    assert!(source.latest_received_at > source.report.as_of);
    for (ordinal, candidate) in &source.news {
        let actual: serde_json::Value = sqlx::query_scalar(
            "SELECT content FROM news_run_candidate WHERE run_id=$1 AND ordinal=$2",
        )
        .bind(source.report.news_run_id)
        .bind(*ordinal as i32)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(serde_json::to_value(&candidate.content).unwrap(), actual);
    }
    assert!(
        serde_json::to_value(&result)
            .unwrap()
            .get("capability")
            .is_none()
    );
    sqlx::query("DROP TABLE stock_daily")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        result.content_hash,
        reader
            .research_member_fact_inputs(&req, 0)
            .await
            .unwrap()
            .content_hash
    );
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_facts_keep_no_selection_distinct_from_selected_unmapped_news(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Selection::Unmapped, false).await;
    let result = store.research_member_fact_inputs(&req, 0).await.unwrap();
    assert_eq!(result.inventory.selected_runs.len(), 1);
    assert_eq!(result.inventory.selected_pool_rows, 0);
    assert_eq!(result.sources.len(), 1);
    assert!(result.sources[0].links.is_empty());
    assert_eq!(result.sources[0].observations.len(), 1);
    assert_eq!(result.sources[0].news.len(), 1);
    let source = &result.sources[0];
    let history:HistoryRunRequest = serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-unselected-member-facts", "sources":[{"evidence_run_id":source.evidence.id,"as_of":source.evidence.context.as_of}],
        "calendar":store.report_request(source.report.id).await.unwrap().calendar,
    })).unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let empty = store
        .research_member_fact_inputs(
            &request(&[view(&store, parent, 0, source.evidence.context.as_of).await]),
            0,
        )
        .await
        .unwrap();
    assert!(empty.inventory.selected_runs.is_empty());
    assert!(empty.sources.is_empty());
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_facts_read_complete_selected_link_pages_without_manufacturing_news_facts(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Selection::Group, true).await;
    let result = store.research_member_fact_inputs(&req, 0).await.unwrap();
    let source = &result.sources[0];
    assert!(source.links.len() > 128);
    assert_eq!(
        source.links.len(),
        result.inventory.runs[0].rows.links.len()
    );
    assert!(source.news.is_empty() && source.business.is_empty());
    assert!(
        source
            .observations
            .iter()
            .all(|o| matches!(o.content, ThemeObservation::Group { .. }))
    );
    let actual: Vec<(String, serde_json::Value)> = sqlx::query_as(
        "SELECT id,content FROM theme_link WHERE run_id=$1 AND theme_id=$2 ORDER BY id",
    )
    .bind(source.evidence.id)
    .bind(&result.inventory.runs[0].run.theme_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(actual.len(), source.links.len());
    for (link, (id, body)) in source.links.iter().zip(actual) {
        assert_eq!(link.id, id);
        assert_eq!(serde_json::to_value(&link.evidence).unwrap(), body);
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_facts_reject_news_local_rehash_and_missing_original_candidate(
    pool: PgPool,
) {
    use dx::domain::news_result::CandidateContent;
    let (store, req) = fixture(&pool, Selection::CorePredecessor, false).await;
    let result = store.research_member_fact_inputs(&req, 0).await.unwrap();
    let source = &result.sources[0];
    let candidate = source.news.values().next().unwrap();
    let mut changed: CandidateContent = candidate.content.clone();
    changed
        .business_signature
        .push_str(" synthetic coherent local modification");
    let protected =
        sqlx::query("UPDATE news_run_candidate SET content=$3 WHERE run_id=$1 AND ordinal=$2")
            .bind(source.report.news_run_id)
            .bind(candidate.ordinal as i32)
            .bind(serde_json::to_value(&changed).unwrap())
            .execute(&pool)
            .await
            .unwrap_err();
    assert_eq!(
        protected.as_database_error().unwrap().code().as_deref(),
        Some("55000")
    );
    sqlx::query("ALTER TABLE news_run_candidate DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE news_run_candidate SET content=$3,content_hash=$4 WHERE run_id=$1 AND ordinal=$2",
    )
    .bind(source.report.news_run_id)
    .bind(candidate.ordinal as i32)
    .bind(serde_json::to_value(&changed).unwrap())
    .bind(content_hash(&changed).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    let err = store
        .research_member_fact_inputs(&req, 0)
        .await
        .unwrap_err();
    assert_eq!(err.code(), "context_conflict");
    sqlx::query("ALTER TABLE news_run_candidate DISABLE TRIGGER ALL")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM news_run_candidate WHERE run_id=$1 AND ordinal=$2")
        .bind(source.report.news_run_id)
        .bind(candidate.ordinal as i32)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store
            .research_member_fact_inputs(&req, 0)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_news_candidates",
    );
}

async fn business_member(pool: &PgPool) -> (PgStore, ResearchRunRequest) {
    let (store, _, id) = super::research_lineage::business_fixture(pool).await;
    let evidence = store.theme_run(id).await.unwrap();
    let theme:String=sqlx::query_scalar("SELECT theme_id FROM theme_link WHERE run_id=$1 AND link_kind='fundamental_link' ORDER BY id LIMIT 1")
        .bind(id).fetch_one(pool).await.unwrap();
    let member:MemberRunRequest=serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-business-member-facts","evidence_run_id":id,"theme_id":theme,
        "freeze_report_id":evidence.report_id,"evaluation_report_id":evidence.report_id,
        "evaluation_context":evidence.context,"rules":MemberRules::baseline(),"numeric_environment":env!("DX_NUMERIC_ENV"),
    })).unwrap();
    let job = store.create_member_job(&member).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, job.id).await;
    let history:HistoryRunRequest=serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-business-member-facts-history","sources":[{"evidence_run_id":id,"as_of":evidence.context.as_of,"member_run_ids":[job.id]}],
        "calendar":store.report_request(evidence.report_id).await.unwrap().calendar,
    })).unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, evidence.context.as_of).await]);
    (store, req)
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_facts_verify_actual_selected_business_revision_and_full_dataset_root(
    pool: PgPool,
) {
    use dx::domain::record::NormalizedRecord;
    let (store, req) = business_member(&pool).await;
    let result = store.research_member_fact_inputs(&req, 0).await.unwrap();
    let source = &result.sources[0];
    assert_eq!(source.business.len(), 1);
    assert!(source.news.is_empty());
    let revision = source.business.values().next().unwrap();
    let actual: serde_json::Value =
        sqlx::query_scalar("SELECT normalized_evidence FROM fact_revision WHERE id=$1")
            .bind(revision.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(serde_json::to_value(&revision.record).unwrap(), actual);
    use dx::application::comparison_member_sources::ComparisonMemberRepository;
    let original = super::comparison_link_sources::register(&store, &req).await;
    let comparison = super::comparison_samples::request(&original);
    let day = store.comparison_member_day(&comparison, 0).await.unwrap();
    assert_eq!(day.material().facts[0].business.len(), 1);
    assert_eq!(
        content_hash(&day.material().facts[0].business).unwrap(),
        content_hash(&source.business).unwrap()
    );
    let mut changed: NormalizedRecord = revision.record.clone();
    changed
        .raw_payload
        .text
        .push_str(" synthetic changed evidence");
    sqlx::query("ALTER TABLE fact_revision DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE fact_revision SET normalized_evidence=$2,content_hash=$3 WHERE id=$1")
        .bind(revision.id)
        .bind(serde_json::to_value(&changed).unwrap())
        .bind(content_hash(&changed).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store
            .research_member_fact_inputs(&req, 0)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_business_manifest",
    );
    domain(
        store
            .comparison_member_day(&comparison, 0)
            .await
            .unwrap_err(),
        "context_conflict",
        "research_business_manifest",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_facts_do_not_replace_original_business_with_later_source_versions(
    pool: PgPool,
) {
    use dx::{
        application::ingestion::ingest_one,
        domain::{record::Payload, time::TimeEvidence},
    };
    let (store, req) = business_member(&pool).await;
    let original = store.research_member_fact_inputs(&req, 0).await.unwrap();
    let source = &original.sources[0];
    let revision = source.business.values().next().unwrap();
    let mut later = revision.record.clone();
    later.source_revision_key = "2".into();
    later.source_order = Some(2);
    let published = source.report.as_of + chrono::Duration::days(2);
    later.times.version_published_at = TimeEvidence::Trusted {
        at: published,
        evidence: "synthetic later publication".into(),
    };
    later.raw_payload.text = "synthetic later business version".into();
    if let Payload::SecurityRelation(r) = &mut later.fact {
        r.validity.valid_from = published;
        r.target = "synthetic later target".into();
    }
    let new = ingest_one(&store, later).await.unwrap();
    assert_ne!(new.revision_id, revision.id);
    let repeated = store.research_member_fact_inputs(&req, 0).await.unwrap();
    assert_eq!(original.content_hash, repeated.content_hash);
    assert!(!repeated.sources[0].business.contains_key(&new.revision_id));
}

#[sqlx::test(migrations = "./migrations")]
async fn research_member_facts_union_multiple_themes_without_dropping_fact_types(pool: PgPool) {
    // This composite fixture runs M0–M3 workers. Poll it as its own task so its
    // debug stack is not added to this larger multi-theme test's stack frame.
    // Both use the default executor/thread stack; all failures remain fatal.
    let fixture_pool = pool.clone();
    let (store, base) = tokio::spawn(async move { business_member(&fixture_pool).await })
        .await
        .unwrap();
    let original = store.research_member_fact_inputs(&base, 0).await.unwrap();
    let source = &original.sources[0];
    let theme:String=sqlx::query_scalar("SELECT theme_id FROM theme_link WHERE run_id=$1 AND link_kind='news_link' AND security_id='000001.SZ' ORDER BY id LIMIT 1")
        .bind(source.evidence.id).fetch_one(&pool).await.unwrap();
    let member:MemberRunRequest=serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-mixed-fact-members","evidence_run_id":source.evidence.id,"theme_id":theme,
        "freeze_report_id":source.report.id,"evaluation_report_id":source.report.id,"evaluation_context":source.evidence.context,
        "rules":MemberRules::baseline(),"numeric_environment":env!("DX_NUMERIC_ENV"),
    })).unwrap();
    let job = store.create_member_job(&member).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, job.id).await;
    let history:HistoryRunRequest=serde_json::from_value(serde_json::json!({
        "intent_key":"synthetic-mixed-fact-history","sources":[{"evidence_run_id":source.evidence.id,"as_of":source.report.as_of,
            "member_run_ids":[original.inventory.selected_runs[0],job.id]}],
        "calendar":store.report_request(source.report.id).await.unwrap().calendar,
    })).unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, source.report.as_of).await]);
    let result = store.research_member_fact_inputs(&req, 0).await.unwrap();
    assert_eq!(result.inventory.selected_runs.len(), 2);
    assert_eq!(result.sources.len(), 1);
    let facts = &result.sources[0];
    assert_eq!(facts.news.len(), 1);
    assert_eq!(facts.business.len(), 1);
    let expected: std::collections::BTreeSet<_> = result
        .inventory
        .runs
        .iter()
        .flat_map(|r| r.rows.links.iter().map(|l| l.link_id.as_str()))
        .collect();
    assert_eq!(
        facts
            .links
            .iter()
            .map(|l| l.id.as_str())
            .collect::<std::collections::BTreeSet<_>>(),
        expected
    );
    assert_eq!(
        facts.business.keys().collect::<Vec<_>>(),
        source.business.keys().collect::<Vec<_>>()
    );
    assert_eq!(
        result.content_hash,
        store
            .research_member_fact_inputs(&req, 0)
            .await
            .unwrap()
            .content_hash
    );
    let proof = store.research_member_evidence(&req, 0).await.unwrap();
    assert_eq!(proof.counts.selected_runs, 2);
    assert_eq!(proof.proofs.len(), 2);
    assert_eq!(proof.counts.confirmed_members, 2);
    assert_eq!(proof.counts.complete_confirmed_members, Some(2));
}
