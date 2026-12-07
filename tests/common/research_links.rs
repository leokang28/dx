//! Synthetic PostgreSQL sources only; includes coherent M2 forgery before M3 freeze.
use super::{
    research_groups::{Case, fixture, source_fixture},
    research_sources::{domain, drive_to, request, view},
    *,
};
use dx::{
    application::{history_runs::HistoryRepository, research_inputs::ResearchSourceRepository},
    domain::{
        history_request::HistoryRunRequest,
        research_capabilities::ResearchCapabilityEvidence as Capability,
        theme_business::BusinessProjectionStatus,
        theme_evidence::{EvidenceQuality, EvidenceSupport, LinkKind, ThemeEvidenceRef},
        theme_result::{THEME_RULE_VERSION, ThemeLinkRow, ThemeObservationRow, ThemeSummary},
    },
};
use std::{collections::BTreeMap, time::Duration};

#[sqlx::test(migrations = "./migrations")]
async fn research_links_preserve_complete_cross_page_typed_evidence_in_one_readonly_snapshot(
    pool: PgPool,
) {
    let (_, request) = fixture(&pool, Case::Passed, true).await;
    let single_pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(single_pool.clone());
    let result = tokio::time::timeout(
        Duration::from_secs(30),
        reader.research_link_evidence(&request, 0),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(
        result.links.len() > 128
            && result.counts.news_links > 0
            && result.counts.trading_links > 128
    );
    let actual: Vec<(String, String)> =
        sqlx::query_as("SELECT id,content_hash FROM theme_link WHERE run_id=$1 ORDER BY id")
            .bind(result.evidence_run_id)
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        actual,
        result
            .links
            .iter()
            .map(|l| (l.id.clone(), content_hash(&l.evidence).unwrap()))
            .collect::<Vec<_>>()
    );
    assert_eq!(result.observed_news_links, Some(result.counts.news_links));
    assert_eq!(
        result.observed_trading_links,
        Some(result.counts.trading_links)
    );
    assert_eq!(result.observed_business_links, None);
    assert_eq!(
        result.business.status,
        BusinessProjectionStatus::Unavailable
    );
    assert!(
        result
            .business
            .limitations
            .iter()
            .any(|s| s == "no_business_source_dataset")
    );
    assert!(result.counts.unmapped_news > 0);
    for link in &result.links {
        assert!(
            link.evidence
                .visible_at(
                    request.partitions.calibration.start,
                    dx::domain::time::Mode::Exploratory
                )
                .unwrap()
        );
        assert!(link.evidence.observed_at > request.partitions.calibration.start);
        match link.evidence.link_kind {
            LinkKind::TradingLink => {
                assert_eq!(link.evidence.quality, EvidenceQuality::PassedRegisteredNull)
            }
            LinkKind::NewsLink => assert!(matches!(
                link.evidence.evidence,
                ThemeEvidenceRef::News { .. }
            )),
            LinkKind::FundamentalLink => panic!("business source is absent"),
        }
    }
    assert!(matches!(result.capability, Capability::Available { .. }));
    assert_eq!(
        result.content_hash,
        result.fingerprint(&request.rules).unwrap()
    );
    sqlx::query("DROP TABLE news_article")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DROP TABLE stock_daily")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        content_hash(&result).unwrap(),
        content_hash(&reader.research_link_evidence(&request, 0).await.unwrap()).unwrap()
    );
    single_pool.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_links_do_not_promote_unvalidated_groups_or_missing_business(pool: PgPool) {
    let (store, request) = fixture(&pool, Case::PartialGroup, false).await;
    let result = store.research_link_evidence(&request, 0).await.unwrap();
    assert!(result.counts.trading_links > 0);
    assert!(
        result
            .links
            .iter()
            .filter(|l| l.evidence.link_kind == LinkKind::TradingLink)
            .all(|l| l.evidence.quality == EvidenceQuality::UnvalidatedGroup)
    );
    assert_eq!(result.observed_business_links, None);
    let Capability::Available { limitations, .. } = &result.capability else {
        panic!("partial associations retained")
    };
    assert!(
        limitations
            .iter()
            .any(|l| l.contains("statistical_control_unavailable"))
    );
    assert!(
        limitations
            .iter()
            .any(|l| l.contains("not_independently_validated"))
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_links_keep_unavailable_trading_count_unknown(pool: PgPool) {
    let (store, request) = fixture(&pool, Case::Unavailable, false).await;
    let result = store.research_link_evidence(&request, 0).await.unwrap();
    assert_eq!(result.observed_trading_links, None);
    assert_eq!(result.observed_business_links, None);
    assert!(result.observed_news_links.unwrap() > 0);
    assert!(
        result
            .links
            .iter()
            .all(|l| l.evidence.link_kind == LinkKind::NewsLink)
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_links_reject_physical_columns_missing_links_and_changed_body(pool: PgPool) {
    let (store, request) = fixture(&pool, Case::Unvalidated, false).await;
    let before = store.research_link_evidence(&request, 0).await.unwrap();
    let link = before.links.first().unwrap();
    sqlx::query("ALTER TABLE theme_link DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    let original: serde_json::Value =
        sqlx::query_scalar("SELECT to_jsonb(l) FROM theme_link l WHERE run_id=$1 AND id=$2")
            .bind(before.evidence_run_id)
            .bind(&link.id)
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query(
        "UPDATE theme_link SET known_at=known_at+interval '1 day' WHERE run_id=$1 AND id=$2",
    )
    .bind(before.evidence_run_id)
    .bind(&link.id)
    .execute(&pool)
    .await
    .unwrap();
    domain(
        store.research_link_evidence(&request, 0).await.unwrap_err(),
        "context_conflict",
        "research_link_columns",
    );
    sqlx::query("UPDATE theme_link SET known_at=(content#>>'{known_at,at}')::timestamptz,content=jsonb_set(content,'{source_delay_seconds}','31536000'::jsonb) WHERE run_id=$1 AND id=$2")
        .bind(before.evidence_run_id).bind(&link.id).execute(&pool).await.unwrap();
    let error = store.research_link_evidence(&request, 0).await.unwrap_err();
    // The original link identity already rejects the changed visibility policy.
    domain(error, "context_conflict", "link");
    sqlx::query("DELETE FROM theme_link WHERE run_id=$1 AND id=$2")
        .bind(before.evidence_run_id)
        .bind(&link.id)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_link_evidence(&request, 0).await.unwrap_err(),
        "context_conflict",
        "research_raw_inventory",
    );
    sqlx::query("INSERT INTO theme_link SELECT * FROM jsonb_populate_record(NULL::theme_link,$1)")
        .bind(original)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        before.content_hash,
        store
            .research_link_evidence(&request, 0)
            .await
            .unwrap()
            .content_hash
    );
    // The original schema rejects this before any oversized body can be stored.
    let oversized = sqlx::query("UPDATE theme_link SET content=jsonb_set(content,'{synthetic_oversized}',to_jsonb(repeat('x',32768))) WHERE run_id=$1 AND id=$2")
        .bind(before.evidence_run_id).bind(&link.id).execute(&pool).await.unwrap_err();
    assert_eq!(
        oversized.as_database_error().unwrap().code().as_deref(),
        Some("23514")
    );
    assert_eq!(
        before.content_hash,
        store
            .research_link_evidence(&request, 0)
            .await
            .unwrap()
            .content_hash
    );
}

async fn coherent_link_forgery(pool: &PgPool, id: Uuid, kind: &str) {
    let row:(String,String,String,serde_json::Value,serde_json::Value)=sqlx::query_as("SELECT l.id,l.observation_id,l.theme_id,l.content,o.content FROM theme_link l JOIN theme_observation o ON o.run_id=l.run_id AND o.id=l.observation_id WHERE l.run_id=$1 AND l.link_kind=$2 ORDER BY l.id LIMIT 1")
        .bind(id).bind(kind).fetch_one(pool).await.unwrap();
    let mut link: dx::domain::theme_evidence::ThemeLinkEvidence =
        serde_json::from_value(row.3).unwrap();
    link.support = if link.support == EvidenceSupport::Refutes {
        EvidenceSupport::Supports
    } else {
        EvidenceSupport::Refutes
    };
    let observation = ThemeObservationRow {
        id: row.1,
        theme_id: row.2,
        content: serde_json::from_value(row.4).unwrap(),
    };
    let changed = ThemeLinkRow::new(&observation, link).unwrap();
    sqlx::query("ALTER TABLE theme_link DISABLE TRIGGER USER")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_link SET id=$3,content=$4,content_hash=$5,support=$6 WHERE run_id=$1 AND id=$2")
        .bind(id).bind(row.0).bind(&changed.id).bind(serde_json::to_value(&changed.evidence).unwrap()).bind(content_hash(&changed.evidence).unwrap())
        .bind(serde_json::to_value(changed.evidence.support).unwrap().as_str().unwrap()).execute(pool).await.unwrap();
    let summary: ThemeSummary = serde_json::from_value(
        sqlx::query_scalar("SELECT summary FROM theme_evidence_run WHERE id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap(),
    )
    .unwrap();
    let business: String =
        sqlx::query_scalar("SELECT business_hash FROM theme_evidence_intent WHERE job_id=$1")
            .bind(id)
            .fetch_one(pool)
            .await
            .unwrap();
    let observations: Vec<(String, String)> =
        sqlx::query_as("SELECT id,content_hash FROM theme_observation WHERE run_id=$1")
            .bind(id)
            .fetch_all(pool)
            .await
            .unwrap();
    let links: Vec<(String, String)> =
        sqlx::query_as("SELECT id,content_hash FROM theme_link WHERE run_id=$1")
            .bind(id)
            .fetch_all(pool)
            .await
            .unwrap();
    let hash = content_hash(&(
        THEME_RULE_VERSION,
        business,
        observations.into_iter().collect::<BTreeMap<_, _>>(),
        links.into_iter().collect::<BTreeMap<_, _>>(),
        summary,
    ))
    .unwrap();
    sqlx::query("ALTER TABLE theme_evidence_run DISABLE TRIGGER USER")
        .execute(pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_evidence_run SET content_hash=$2,prepared_hash=$2 WHERE id=$1")
        .bind(id)
        .bind(hash)
        .execute(pool)
        .await
        .unwrap();
}

async fn forged_source(pool: &PgPool, kind: &str) {
    let (store, base, episode) = source_fixture(pool, Case::Unvalidated, false).await;
    coherent_link_forgery(pool, episode.evidence_run_id, kind).await;
    let history:HistoryRunRequest=serde_json::from_value(serde_json::json!({"intent_key":"synthetic-coherent-link-history",
        "sources":[{"evidence_run_id":episode.evidence_run_id,"as_of":base.as_of}],"calendar":base.calendar})).unwrap();
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let request = request(&[view(&store, parent, 0, base.as_of).await]);
    store.research_candidate_day(&request, 0).await.unwrap();
    store.research_news_evidence(&request, 0).await.unwrap();
    store.research_group_evidence(&request, 0).await.unwrap();
    domain(
        store.research_link_evidence(&request, 0).await.unwrap_err(),
        "context_conflict",
        "research_link_projection",
    );
}
#[sqlx::test(migrations = "./migrations")]
async fn research_links_reject_coherent_news_link_root_forgery(pool: PgPool) {
    forged_source(&pool, "news_link").await;
}
#[sqlx::test(migrations = "./migrations")]
async fn research_links_reject_coherent_trading_link_root_forgery(pool: PgPool) {
    forged_source(&pool, "trading_link").await;
}

#[sqlx::test(migrations = "./migrations")]
async fn research_links_verify_actual_m0_membership_selection_and_fundamental_source(pool: PgPool) {
    let (store, request, _) = super::research_lineage::business_fixture(&pool).await;
    let result = store.research_link_evidence(&request, 0).await.unwrap();
    assert_eq!(result.observed_business_links, Some(1));
    assert_eq!(result.business.status, BusinessProjectionStatus::Complete);
    let link = result
        .links
        .iter()
        .find(|l| l.evidence.link_kind == LinkKind::FundamentalLink)
        .unwrap();
    assert_eq!(link.evidence.quality, EvidenceQuality::BusinessSourceFact);
    let ThemeEvidenceRef::BusinessFact {
        dataset_id,
        revision_id,
    } = link.evidence.evidence
    else {
        panic!("business fixture")
    };
    assert_eq!(result.business_dataset_id, Some(dataset_id));
    let saved: serde_json::Value =
        sqlx::query_scalar("SELECT normalized_evidence FROM fact_revision WHERE id=$1")
            .bind(revision_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    // Preserve the local revision hash too: the full frozen dataset root must reject it.
    let mut record: dx::domain::record::NormalizedRecord =
        serde_json::from_value(saved.clone()).unwrap();
    record.raw_payload.text.push_str(" coherent local forgery");
    sqlx::query("ALTER TABLE fact_revision DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE fact_revision SET normalized_evidence=$2,content_hash=$3 WHERE id=$1")
        .bind(revision_id)
        .bind(serde_json::to_value(&record).unwrap())
        .bind(content_hash(&record).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_link_evidence(&request, 0).await.unwrap_err(),
        "context_conflict",
        "research_business_manifest",
    );
    let restored: dx::domain::record::NormalizedRecord =
        serde_json::from_value(saved.clone()).unwrap();
    sqlx::query("UPDATE fact_revision SET normalized_evidence=$2,content_hash=$3 WHERE id=$1")
        .bind(revision_id)
        .bind(saved)
        .bind(content_hash(&restored).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    // Simulate missing referenced storage only inside this sqlx-owned disposable DB.
    // Prove both immutability and the FK before simulating storage corruption.
    let protected =
        sqlx::query("DELETE FROM dataset_member WHERE dataset_id=$1 AND revision_id=$2")
            .bind(dataset_id)
            .bind(revision_id)
            .execute(&pool)
            .await
            .unwrap_err();
    assert_eq!(
        protected.as_database_error().unwrap().code().as_deref(),
        Some("55000")
    );
    sqlx::query("ALTER TABLE dataset_member DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    let protected =
        sqlx::query("DELETE FROM dataset_member WHERE dataset_id=$1 AND revision_id=$2")
            .bind(dataset_id)
            .bind(revision_id)
            .execute(&pool)
            .await
            .unwrap_err();
    assert_eq!(
        protected.as_database_error().unwrap().code().as_deref(),
        Some("23503")
    );
    sqlx::query("ALTER TABLE dataset_member DISABLE TRIGGER ALL")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("DELETE FROM dataset_member WHERE dataset_id=$1 AND revision_id=$2")
        .bind(dataset_id)
        .bind(revision_id)
        .execute(&pool)
        .await
        .unwrap();
    domain(
        store.research_link_evidence(&request, 0).await.unwrap_err(),
        "context_conflict",
        "research_business_members",
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn research_links_do_not_use_later_business_revision_at_historical_cutoff(pool: PgPool) {
    use dx::{
        application::{
            datasets::{DatasetRepository, SealRequest},
            ingestion::ingest_one,
        },
        domain::{
            record::{NormalizedRecord, Payload, Provenance},
            time::TimeEvidence,
        },
    };
    let (store, previous, evidence_id) = super::research_lineage::business_fixture(&pool).await;
    let before = store.research_link_evidence(&previous, 0).await.unwrap();
    let link = before
        .links
        .iter()
        .find(|l| l.evidence.link_kind == LinkKind::FundamentalLink)
        .unwrap();
    let ThemeEvidenceRef::BusinessFact {
        dataset_id,
        revision_id,
    } = link.evidence.evidence
    else {
        panic!("business fixture")
    };
    let mut original = store.theme_request(evidence_id).await.unwrap();
    let mut revision: NormalizedRecord = serde_json::from_value(
        sqlx::query_scalar("SELECT normalized_evidence FROM fact_revision WHERE id=$1")
            .bind(revision_id)
            .fetch_one(&pool)
            .await
            .unwrap(),
    )
    .unwrap();
    revision.source_revision_key = "future-2".into();
    revision.source_order = Some(2);
    revision.times.version_published_at = TimeEvidence::Trusted {
        at: original.context.as_of + chrono::Duration::days(1),
        evidence: "synthetic future business publication".into(),
    };
    if let Payload::SecurityRelation(relation) = &mut revision.fact {
        relation.target = "synthetic future target must remain invisible".into();
    }
    let future = ingest_one(&store, revision).await.unwrap();
    let selected = store
        .seal(SealRequest {
            policies: store.dataset(dataset_id).await.unwrap().policies,
            provenance: Provenance::Source,
            expected_members: None,
        })
        .await
        .unwrap();
    assert_eq!(selected.member_count, 2);
    original.intent_key = "synthetic-future-business-evidence".into();
    original.business_context.as_mut().unwrap().data_version = selected.id;
    let evidence = store.create_theme_job(&original).await.unwrap();
    finish(&store, &FrozenEvidenceOnly, evidence.id).await;
    let mut history = store
        .history_request(previous.histories[0].parent_id)
        .await
        .unwrap();
    history.intent_key = "synthetic-future-business-history".into();
    history.sources[0].evidence_run_id = evidence.id;
    let parent = store.create_history_job(&history).await.unwrap().id;
    drive_to(&store, parent, 1).await;
    let selected = request(&[view(&store, parent, 0, original.context.as_of).await]);
    let result = store.research_link_evidence(&selected, 0).await.unwrap();
    assert_eq!(result.observed_business_links, Some(1));
    assert_eq!(result.business.excluded_relations, 1);
    for link in result
        .links
        .iter()
        .filter(|l| l.evidence.link_kind == LinkKind::FundamentalLink)
    {
        let ThemeEvidenceRef::BusinessFact {
            revision_id: actual,
            ..
        } = link.evidence.evidence
        else {
            unreachable!()
        };
        assert_eq!(actual, revision_id);
        assert_ne!(actual, future.revision_id);
    }
    // The comparison consumes the same original selection, not the newest revision.
    use dx::application::comparison_link_sources::ComparisonLinkRepository;
    let original = super::comparison_link_sources::register(&store, &selected).await;
    let day = store
        .comparison_link_day(&super::comparison_samples::request(&original), 0)
        .await
        .unwrap();
    assert_eq!(day.evidence().content_hash, result.content_hash);
    assert_eq!(day.evidence().business.excluded_relations, 1);
    for candidate in day.candidates() {
        let features = day.features(&candidate.sample_id).unwrap();
        assert_eq!(
            features.original_members,
            candidate.observation.members.len()
        );
    }
}
