//! Synthetic M1-M3 products, real PostgreSQL, and complete original member inventories.
use super::{
    research_groups::{Case, source_fixture},
    research_sources::{domain, drive_to, request, view},
    *,
};
use dx::{
    application::{
        history_runs::HistoryRepository, member_runs::MemberRepository,
        research_inputs::ResearchSourceRepository,
    },
    domain::{
        history_request::HistoryRunRequest,
        member_request::MemberRunRequest,
        member_result::{FrozenSecurity, MemberOutputManifest},
        member_rules::MemberRules,
        member_state::{MemberRole, MemberState},
        research_request::ResearchRunRequest,
    },
};
use std::{collections::BTreeMap, time::Duration};

#[derive(Clone, Copy)]
pub(super) enum Selection {
    None,
    Group,
    Unmapped,
    Predecessor,
    Core,
    CorePredecessor,
    OlderBuild,
    DistinctFreezeReport,
    MissingSecurity,
    PartialCore,
}

pub(super) async fn fixture(
    pool: &PgPool,
    selection: Selection,
    wide: bool,
) -> (PgStore, ResearchRunRequest) {
    let (store, base, episode) = if matches!(
        selection,
        Selection::MissingSecurity | Selection::PartialCore
    ) {
        let body = if matches!(selection, Selection::PartialCore) {
            "000001.SZ 签订订单1亿元。000002.SZ 今日股价上涨。"
        } else {
            "000999.SZ 签订订单1亿元"
        };
        let (store, sources, base) = m1::fixture_with_news(pool, Some(body)).await;
        let episode = source(&store, &sources, &base, "synthetic-member-missing-security").await;
        (store, base, episode)
    } else {
        source_fixture(pool, Case::Unvalidated, wide).await
    };
    let evidence = store.theme_run(episode.evidence_run_id).await.unwrap();
    let mut current = evidence.clone();
    let mut selected = Vec::new();
    let mut calendar = base.calendar.clone();
    if !matches!(selection, Selection::None) {
        let theme: String = if matches!(selection, Selection::Unmapped) {
            sqlx::query_scalar("SELECT o.theme_id FROM theme_observation o WHERE o.run_id=$1 AND o.source_kind='news' AND NOT EXISTS(SELECT 1 FROM theme_link l WHERE l.run_id=o.run_id AND l.observation_id=o.id) ORDER BY o.id LIMIT 1")
                .bind(evidence.id).fetch_one(pool).await.unwrap()
        } else if matches!(selection, Selection::MissingSecurity) {
            sqlx::query_scalar("SELECT theme_id FROM theme_link WHERE run_id=$1 AND link_kind='news_link' AND security_id='000999.SZ' ORDER BY id LIMIT 1")
                .bind(evidence.id).fetch_one(pool).await.unwrap()
        } else if matches!(
            selection,
            Selection::Core | Selection::CorePredecessor | Selection::PartialCore
        ) {
            sqlx::query_scalar("SELECT theme_id FROM theme_link WHERE run_id=$1 AND link_kind='news_link' AND security_id='000001.SZ' ORDER BY id LIMIT 1")
                .bind(evidence.id).fetch_one(pool).await.unwrap()
        } else {
            sqlx::query_scalar(
                "SELECT theme_id FROM theme_observation WHERE run_id=$1 AND source_kind='group'",
            )
            .bind(evidence.id)
            .fetch_one(pool)
            .await
            .unwrap()
        };
        let mut req:MemberRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"synthetic-research-members-root",
            "evidence_run_id":evidence.id,"theme_id":theme,"freeze_report_id":evidence.report_id,"evaluation_report_id":evidence.report_id,
            "evaluation_context":evidence.context,"rules":MemberRules::baseline(),"numeric_environment":env!("DX_NUMERIC_ENV")})).unwrap();
        if matches!(selection, Selection::DistinctFreezeReport) {
            let mut standalone = base.clone();
            standalone.intent_key = "synthetic-member-freeze-without-theme-or-history".into();
            let report = store.create_report_job(&standalone).await.unwrap();
            let sources = DirectSources {
                market: pool.clone(),
                news: pool.clone(),
            };
            finish(&store, &sources, report.id).await;
            req.freeze_report_id = report.id;
        }
        let old = store.create_member_job(&req).await.unwrap();
        finish(&store, &FrozenEvidenceOnly, old.id).await;
        let id = if matches!(
            selection,
            Selection::Predecessor | Selection::CorePredecessor
        ) {
            let sources = DirectSources {
                market: pool.clone(),
                news: pool.clone(),
            };
            let next = next_day(pool, &store, &sources, &base, 1, true).await;
            current = store.theme_run(next.evidence_run_id).await.unwrap();
            calendar = store
                .report_request(current.report_id)
                .await
                .unwrap()
                .calendar;
            req.intent_key = "synthetic-research-members-successor".into();
            req.previous_member_run_id = Some(old.id);
            req.freeze_report_id = current.report_id;
            req.evaluation_report_id = current.report_id;
            req.evaluation_context = current.context.clone();
            let new = store.create_member_job(&req).await.unwrap();
            finish(&store, &FrozenEvidenceOnly, new.id).await;
            new.id
        } else {
            old.id
        };
        if matches!(selection, Selection::OlderBuild) {
            older_build(pool, &store, id).await;
        }
        selected.push(id);
    }
    let history:HistoryRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"synthetic-research-members-history",
        "sources":[{"evidence_run_id":current.id,"as_of":current.context.as_of,"member_run_ids":selected}],"calendar":calendar})).unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let req = request(&[view(&store, parent, 0, current.context.as_of).await]);
    (store, req)
}

async fn older_build(pool: &PgPool, store: &PgStore, id: Uuid) {
    let req = store.member_request(id).await.unwrap();
    let run = store.member_run(id).await.unwrap();
    let build = "b".repeat(64);
    assert_ne!(build, dx::BUILD_FINGERPRINT);
    let business = content_hash(&(
        req.evidence_run_id,
        &req.theme_id,
        req.freeze_report_id,
        req.evaluation_report_id,
        &req.evaluation_context,
        req.previous_member_run_id,
        req.rules.content_hash().unwrap(),
        &req.numeric_environment,
        &build,
    ))
    .unwrap();
    let observations:Vec<(String,String)>=sqlx::query_as("SELECT o.id,o.content_hash FROM member_source_observation r JOIN theme_observation o ON o.run_id=r.evidence_run_id AND o.id=r.observation_id WHERE r.run_id=$1").bind(id).fetch_all(pool).await.unwrap();
    let links:Vec<(String,String)>=sqlx::query_as("SELECT l.id,l.content_hash FROM member_discovery_link r JOIN theme_link l ON l.run_id=r.evidence_run_id AND l.id=r.link_id WHERE r.run_id=$1").bind(id).fetch_all(pool).await.unwrap();
    let pools: Vec<(String, String)> = sqlx::query_as(
        "SELECT security_id,content_hash FROM member_frozen_security WHERE run_id=$1",
    )
    .bind(id)
    .fetch_all(pool)
    .await
    .unwrap();
    let members: Vec<(String, String)> =
        sqlx::query_as("SELECT security_id,content_hash FROM theme_member_result WHERE run_id=$1")
            .bind(id)
            .fetch_all(pool)
            .await
            .unwrap();
    let mut output = MemberOutputManifest {
        business_hash: business.clone(),
        observation_hashes: observations.into_iter().collect(),
        link_hashes: links.into_iter().collect(),
        pool_hashes: pools.into_iter().collect(),
        member_hashes: members.into_iter().collect(),
        frozen_context: run.frozen_context,
        summary: run.summary.unwrap(),
        content_hash: String::new(),
    };
    output.content_hash = content_hash(&(
        "m2-member-output-v1",
        &output.business_hash,
        &output.observation_hashes,
        &output.link_hashes,
        &output.pool_hashes,
        &output.member_hashes,
        &output.frozen_context,
        &output.summary,
    ))
    .unwrap();
    output.validate().unwrap();
    for statement in [
        "ALTER TABLE theme_member_intent DISABLE TRIGGER USER",
        "ALTER TABLE theme_member_run DISABLE TRIGGER USER",
        "ALTER TABLE m1_job DISABLE TRIGGER USER",
    ] {
        sqlx::query(statement).execute(pool).await.unwrap();
    }
    sqlx::query("UPDATE theme_member_intent SET business_hash=$2 WHERE job_id=$1")
        .bind(id)
        .bind(&business)
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET build_fingerprint=$2,request_hash=$3 WHERE id=$1")
        .bind(id)
        .bind(build)
        .bind(content_hash(&(&business, &req.retry)).unwrap())
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_member_run SET prepared_hash=$2,content_hash=$2 WHERE id=$1")
        .bind(id)
        .bind(output.content_hash)
        .execute(pool)
        .await
        .unwrap();
    for statement in [
        "ALTER TABLE theme_member_intent ENABLE TRIGGER USER",
        "ALTER TABLE theme_member_run ENABLE TRIGGER USER",
        "ALTER TABLE m1_job ENABLE TRIGGER USER",
    ] {
        sqlx::query(statement).execute(pool).await.unwrap();
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn research_members_complete_pool_crosses_pages_without_role_filtering_or_nested_connection(
    pool: PgPool,
) {
    let (_, req) = fixture(&pool, Selection::Group, true).await;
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
    let result = tokio::time::timeout(
        Duration::from_secs(30),
        reader.research_member_inventory(&req, 0),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(result.selected_runs.len(), 1);
    assert_eq!(result.runs.len(), 1);
    assert!(result.selected_pool_rows > 128);
    let run = &result.runs[0];
    assert_eq!(run.rows.frozen.len(), run.rows.members.len());
    assert_eq!(run.rows.frozen.len(), result.selected_pool_rows);
    assert!(
        run.rows
            .members
            .iter()
            .all(|r| r.membership == MemberRole::Candidate && r.confirmations.is_empty())
    );
    let actual:Vec<(String,String)>=sqlx::query_as("SELECT security_id,content_hash FROM theme_member_result WHERE run_id=$1 ORDER BY security_id COLLATE \"C\"")
        .bind(run.run.id).fetch_all(&pool).await.unwrap();
    assert_eq!(
        actual,
        run.rows
            .members
            .iter()
            .map(|r| (r.security_id.clone(), content_hash(r).unwrap()))
            .collect::<Vec<_>>()
    );
    let actual:Vec<(String,String)>=sqlx::query_as("SELECT security_id,content_hash FROM member_frozen_security WHERE run_id=$1 ORDER BY security_id COLLATE \"C\"")
        .bind(run.run.id).fetch_all(&pool).await.unwrap();
    assert_eq!(
        actual,
        run.rows
            .frozen
            .iter()
            .map(|r| (r.security_id.clone(), content_hash(r).unwrap()))
            .collect::<Vec<_>>()
    );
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
            .research_member_inventory(&req, 0)
            .await
            .unwrap()
            .content_hash
    );
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_members_empty_selection_is_not_a_verified_zero_member_pool(pool: PgPool) {
    let (store, req) = fixture(&pool, Selection::None, false).await;
    let result = store.research_member_inventory(&req, 0).await.unwrap();
    assert!(result.selected_runs.is_empty() && result.runs.is_empty());
    assert_eq!(result.selected_pool_rows, 0);
    assert!(
        result
            .limitations
            .iter()
            .any(|r| r.starts_with("no_selected_member_validation_runs"))
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_members_preserve_confirmed_core_and_its_actual_prior(pool: PgPool) {
    let (store, req) = fixture(&pool, Selection::CorePredecessor, false).await;
    let result = store.research_member_inventory(&req, 0).await.unwrap();
    assert_eq!(result.selected_runs.len(), 1);
    assert_eq!(result.runs.len(), 2);
    let child = result
        .runs
        .iter()
        .find(|r| r.run.id == result.selected_runs[0])
        .unwrap();
    let parent = result
        .runs
        .iter()
        .find(|r| Some(r.run.id) == child.run.previous_member_run_id)
        .unwrap();
    assert_eq!(child.rows.members.len(), 1);
    assert_eq!(child.rows.members[0].membership, MemberRole::Core);
    assert_eq!(parent.rows.members[0].membership, MemberRole::Core);
    assert!(!parent.rows.members[0].confirmations.is_empty());
    assert!(child.rows.frozen[0].prior.is_some());
    for confirmation in &parent.rows.members[0].confirmations {
        assert!(child.rows.members[0].confirmations.contains(confirmation));
    }
    assert_eq!(
        child.rows.members[0].valid_from,
        parent.rows.members[0].valid_from
    );
    // A preserved Core label is inventory, not an independently verified M4 capability.
    assert!(
        serde_json::to_value(&result)
            .unwrap()
            .get("capability")
            .is_none()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_members_explicit_unmapped_run_retains_its_empty_pool_and_observation(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Selection::Unmapped, false).await;
    let result = store.research_member_inventory(&req, 0).await.unwrap();
    assert_eq!(result.selected_runs.len(), 1);
    assert_eq!(result.runs.len(), 1);
    assert_eq!(result.selected_pool_rows, 0);
    assert!(!result.runs[0].rows.observations.is_empty());
    assert!(result.runs[0].rows.links.is_empty());
    assert!(
        !result
            .limitations
            .iter()
            .any(|r| r.starts_with("no_selected_member_validation_runs"))
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_members_verify_original_build_identity_without_rewriting_it_to_current_build(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Selection::OlderBuild, false).await;
    let result = store.research_member_inventory(&req, 0).await.unwrap();
    assert_eq!(result.runs[0].build_fingerprint, "b".repeat(64));
    assert_ne!(result.runs[0].build_fingerprint, dx::BUILD_FINGERPRINT);
    sqlx::query("ALTER TABLE m1_job DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE m1_job SET build_fingerprint=$2 WHERE id=$1")
        .bind(result.selected_runs[0])
        .bind(dx::BUILD_FINGERPRINT)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_member_inventory(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_member_request",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_members_reject_physical_result_columns_body_and_coherent_local_rehash(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Selection::Group, false).await;
    let result = store.research_member_inventory(&req, 0).await.unwrap();
    let run = &result.runs[0];
    let saved = &run.rows.members[0];
    sqlx::query("ALTER TABLE theme_member_result DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_member_result SET discovered=NOT discovered WHERE run_id=$1 AND security_id=$2").bind(run.run.id).bind(&saved.security_id).execute(&pool).await.unwrap();
    domain(
        store.research_member_inventory(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_member_result_body",
    );
    let mut changed: MemberState = saved.clone();
    changed.reasons.push("synthetic altered reason".into());
    sqlx::query("UPDATE theme_member_result SET discovered=$3,content=$4 WHERE run_id=$1 AND security_id=$2").bind(run.run.id).bind(&saved.security_id)
        .bind(saved.discovered).bind(serde_json::to_value(&changed).unwrap()).execute(&pool).await.unwrap();
    domain(
        store.research_member_inventory(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_member_result_body",
    );
    sqlx::query(
        "UPDATE theme_member_result SET content_hash=$3 WHERE run_id=$1 AND security_id=$2",
    )
    .bind(run.run.id)
    .bind(&saved.security_id)
    .bind(content_hash(&changed).unwrap())
    .execute(&pool)
    .await
    .unwrap();
    domain(
        store.research_member_inventory(&req, 0).await.unwrap_err(),
        "context_conflict",
        "member_output",
    );
    sqlx::query("UPDATE theme_member_result SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2").bind(run.run.id).bind(&saved.security_id)
        .bind(serde_json::to_value(saved).unwrap()).bind(content_hash(saved).unwrap()).execute(&pool).await.unwrap();
    sqlx::query("ALTER TABLE member_frozen_security DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    let mut pool_row: FrozenSecurity = run.rows.frozen[0].clone();
    pool_row.formal_exclusion = Some("synthetic forged pool".into());
    sqlx::query("UPDATE member_frozen_security SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2").bind(run.run.id).bind(&pool_row.security_id)
        .bind(serde_json::to_value(&pool_row).unwrap()).bind(content_hash(&pool_row).unwrap()).execute(&pool).await.unwrap();
    domain(
        store.research_member_inventory(&req, 0).await.unwrap_err(),
        "context_conflict",
        "member_output",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_members_reject_missing_discovery_reference_and_wrong_physical_source(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Selection::Group, false).await;
    let result = store.research_member_inventory(&req, 0).await.unwrap();
    let run = &result.runs[0];
    let link = &run.rows.links[0];
    sqlx::query("ALTER TABLE member_discovery_link DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    let old: serde_json::Value = sqlx::query_scalar(
        "DELETE FROM member_discovery_link r WHERE run_id=$1 AND link_id=$2 RETURNING to_jsonb(r)",
    )
    .bind(run.run.id)
    .bind(&link.link_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    domain(
        store.research_member_inventory(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_member_links",
    );
    sqlx::query("INSERT INTO member_discovery_link SELECT * FROM jsonb_populate_record(NULL::member_discovery_link,$1)").bind(old).execute(&pool).await.unwrap();
    let other = &run
        .rows
        .links
        .iter()
        .find(|l| l.security_id != link.security_id)
        .unwrap()
        .security_id;
    sqlx::query("UPDATE member_discovery_link SET security_id=$3 WHERE run_id=$1 AND link_id=$2")
        .bind(run.run.id)
        .bind(&link.link_id)
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_member_inventory(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_member_link_source",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_members_read_actual_predecessor_closure_and_reject_missing_parent_or_changed_time(
    pool: PgPool,
) {
    let (store, req) = fixture(&pool, Selection::Predecessor, false).await;
    let result = store.research_member_inventory(&req, 0).await.unwrap();
    assert_eq!(result.runs.len(), 2);
    assert_eq!(result.selected_runs.len(), 1);
    let by_id: BTreeMap<_, _> = result.runs.iter().map(|r| (r.run.id, r)).collect();
    let child = by_id[&result.selected_runs[0]];
    let previous = by_id[&child.run.previous_member_run_id.unwrap()];
    assert_eq!(
        child.run.frozen_context.previous_content_hash.as_deref(),
        Some(previous.run.prepared_hash.as_str())
    );
    assert!(previous.run.context.as_of < child.run.frozen_context.freeze_context.as_of);
    sqlx::query("ALTER TABLE theme_member_run DISABLE TRIGGER ALL")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_member_run SET as_of=as_of+interval '20 days' WHERE id=$1")
        .bind(previous.run.id)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_member_inventory(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_member_request",
    );
    sqlx::query("UPDATE theme_member_run SET as_of=$2 WHERE id=$1")
        .bind(previous.run.id)
        .bind(previous.run.context.as_of)
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM theme_member_run WHERE id=$1")
        .bind(previous.run.id)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_member_inventory(&req, 0).await.unwrap_err(),
        "context_conflict",
        "research_member_run",
    );
}
