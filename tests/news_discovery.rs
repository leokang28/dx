use dx::{
    application::{direct_inputs::*, news_discovery::*},
    domain::{
        direct_inputs::*, news_entities::EntityDictionary, news_input::*, news_result::*,
        news_rules::NewsRules, policy::content_hash, time::Mode,
    },
    infrastructure::facts::PgStore,
};
use sqlx::PgPool;
use uuid::Uuid;
struct Source(Vec<NewsInput>);
impl DirectSource for Source {
    async fn capture(&self, _: &InputScope) -> dx::application::error::Result<CapturedUnit> {
        unreachable!()
    }
    async fn reread(&self, _: &StoredUnit) -> dx::application::error::Result<SourceValues> {
        Ok(SourceValues::News(self.0.clone()))
    }
}
async fn fixture(
    store: &PgStore,
    intent: &str,
    articles: Vec<Article>,
) -> (NewsRunRequest, Source) {
    let at = "2026-11-18T00:00:00Z".parse().unwrap();
    let scope = InputScope::News(NewsReadRequest {
        from: "2026-11-16T00:00:00Z".parse().unwrap(),
        to: "2026-11-17T00:00:00Z".parse().unwrap(),
        as_of: at,
    });
    let plan = InputPlan {
        version: "direct-plan-v1".into(),
        as_of: at,
        mode: Mode::Exploratory,
        units: vec![scope.clone()],
    };
    let mut values = articles
        .into_iter()
        .map(|article| NewsInput {
            reference: NewsReference {
                key: article.key(),
                source_content_hash: article.fingerprint().unwrap(),
            },
            article,
        })
        .collect::<Vec<_>>();
    values.sort_by_key(|v| v.reference.key.clone());
    let members = values
        .iter()
        .map(|v| InputMember {
            key: InputKey::News(v.reference.key.clone()),
            source_content_hash: v.reference.source_content_hash.clone(),
            rejection: None,
        })
        .collect::<Vec<_>>();
    let capture = CapturedUnit {
        metadata: UnitMetadata {
            scope,
            projection_version: PROJECTION.into(),
            parser_version: PARSER.into(),
            started_at: at,
            first_read_at: at,
            scanned: members.len(),
            accepted: members.len(),
            rejected: 0,
            source_scan_hash: content_hash(&members).unwrap(),
        },
        members,
    };
    let manifest = store.create_manifest(intent, &plan).await.unwrap();
    persist_unit(store, manifest.id, 0, &capture).await.unwrap();
    store.seal_manifest(manifest.id).await.unwrap();
    (
        NewsRunRequest {
            intent_key: format!("news-{intent}"),
            input_manifest_id: manifest.id,
            as_of: at,
            mode: Mode::Exploratory,
            rules: NewsRules::baseline(),
            dictionary: EntityDictionary {
                version: "empty-explicit-v1".into(),
                observed_at: at,
                entries: vec![],
            },
        },
        Source(values),
    )
}
fn article(id: &str, text: &str) -> Article {
    Article {
        public_id: id.into(),
        source: "synthetic".into(),
        source_item_id: id.into(),
        published_at: "2026-11-16T02:00:00Z".parse().unwrap(),
        title: Some("测试终稿".into()),
        content: Some(text.into()),
        source_url: None,
    }
}
#[sqlx::test]
async fn repeated_sources_seal_without_raw_body_and_fixed_input_repeats(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let mut articles = (0..100)
        .map(|i| article(&format!("r{i:03}"), "000001.SZ 签订订单1亿元。"))
        .collect::<Vec<_>>();
    articles.push(article("changed", "000001.SZ 签订订单2亿元。"));
    articles.push(article("unknown", "天气晴朗。"));
    articles.push(Article {
        content: None,
        title: Some("只有标题".into()),
        ..article("title", "")
    });
    let (request, source) = fixture(&store, "repeat", articles).await;
    let result = discover_news(&store, &source, request.clone())
        .await
        .unwrap();
    assert_eq!(result.run.article_count, 103);
    assert_eq!(result.candidates.len(), 4);
    assert_eq!(
        result
            .candidates
            .iter()
            .map(|c| c.member_count)
            .sum::<usize>(),
        103
    );
    assert!(result.candidates.iter().any(|c| c.member_count == 100));
    assert!(result.candidates.iter().any(|c| c.content.kind.is_none()));
    assert!(result.candidates.iter().any(|c| c.content.title_only));
    assert_eq!(
        discover_news(&store, &source, request.clone())
            .await
            .unwrap()
            .run
            .content_hash,
        result.run.content_hash
    );
    let other = NewsRunRequest {
        intent_key: "repeat-independent-run".into(),
        ..request.clone()
    };
    assert_eq!(
        discover_news(&store, &source, other)
            .await
            .unwrap()
            .run
            .content_hash,
        result.run.content_hash
    );
    assert!(
        sqlx::query("UPDATE news_event SET kind='changed'")
            .execute(&pool)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("DELETE FROM news_candidate_evidence WHERE run_id=$1")
            .bind(result.run.id)
            .execute(&pool)
            .await
            .is_err()
    );
    let columns: Vec<String> = sqlx::query_scalar(
        "SELECT column_name FROM information_schema.columns WHERE table_name='article_evidence'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert!(!columns.contains(&"content".into()));
    let mut conflict = request.clone();
    conflict.rules.version = "different".into();
    assert_eq!(
        store.create_news_run(&conflict).await.unwrap_err().code(),
        "context_conflict"
    );
    // No candidate can silently omit the unclassified denominator.
    let pending = store
        .create_news_run(&NewsRunRequest {
            intent_key: "incomplete".into(),
            ..request
        })
        .await
        .unwrap();
    assert!(
        store
            .seal_news_run(pending.id, &result.similarities)
            .await
            .is_err()
    );
}
#[sqlx::test]
async fn late_earlier_article_preserves_id_and_relations_preserve_old_run(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let a = article("first", "000001.SZ 签订订单1亿元。");
    let (request, source) = fixture(
        &store,
        "first",
        vec![
            a.clone(),
            article("different", "000001.SZ 未签订订单2亿元。"),
        ],
    )
    .await;
    let result = discover_news(&store, &source, request).await.unwrap();
    let first = result
        .candidates
        .iter()
        .find(|c| c.content.facts.iter().any(|f| f.fact.status == "reported"))
        .unwrap()
        .event_id
        .clone();
    let different = result
        .candidates
        .iter()
        .find(|c| c.event_id != first)
        .unwrap()
        .event_id
        .clone();
    let mut earlier = article("earlier", a.content.as_ref().unwrap());
    earlier.published_at = "2026-11-16T01:00:00Z".parse().unwrap();
    let (next, source) = fixture(&store, "late", vec![a, earlier]).await;
    let late = discover_news(&store, &source, next).await.unwrap();
    assert_eq!(late.candidates[0].event_id, first);
    assert_eq!(late.candidates[0].member_count, 2);
    assert_eq!(
        store
            .news_result(result.run.id)
            .await
            .unwrap()
            .run
            .content_hash,
        result.run.content_hash
    );
    assert_eq!(
        store
            .news_result(result.run.id)
            .await
            .unwrap()
            .candidates
            .iter()
            .find(|c| c.event_id == first)
            .unwrap()
            .member_count,
        1
    );
    let evidence: Uuid =
        sqlx::query_scalar("SELECT id FROM article_evidence WHERE public_id='earlier'")
            .fetch_one(&pool)
            .await
            .unwrap();
    let mut relation = EventRelationRequest {
        from_event: first.clone(),
        to_event: different.clone(),
        kind: "merge".into(),
        evidence_id: evidence,
        effective_at: "2026-11-16T00:00:00Z".parse().unwrap(),
        known_at: "2026-11-18T01:00:00Z".parse().unwrap(),
        reason: "synthetic explicit relation evidence".into(),
    };
    let id = store.append_relation(&relation).await.unwrap();
    assert_eq!(store.append_relation(&relation).await.unwrap(), id);
    assert!(
        store
            .relations(&first, "2026-11-18T00:30:00Z".parse().unwrap())
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store
            .relations(&first, relation.known_at)
            .await
            .unwrap()
            .len(),
        1
    );
    relation.from_event = different;
    relation.to_event = first.clone();
    assert!(store.append_relation(&relation).await.is_err());
    relation.kind = "split".into();
    relation.effective_at = "2026-11-19T00:00:00Z".parse().unwrap();
    store.append_relation(&relation).await.unwrap();
    assert_eq!(
        store
            .relations(&first, relation.known_at)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        store
            .relations(&first, relation.effective_at)
            .await
            .unwrap()
            .len(),
        2
    );
    assert!(
        sqlx::query("DELETE FROM event_relation")
            .execute(&pool)
            .await
            .is_err()
    );
}
#[sqlx::test]
async fn empty_news_is_known_empty_and_invalid_reference_cannot_enter(pool: PgPool) {
    let store = PgStore::new(pool.clone());
    let (request, source) = fixture(&store, "empty", vec![]).await;
    let result = discover_news(&store, &source, request).await.unwrap();
    assert!(result.run.sealed);
    assert!(result.candidates.is_empty());
    let (request, source) = fixture(&store, "one", vec![article("one", "纯新闻。")]).await;
    let run = store.create_news_run(&request).await.unwrap();
    let mut input = read_news_input(&store, &source, &request).await.unwrap();
    input[0].article.content = Some("changed".into());
    assert!(store.stage_articles(run.id, &input).await.is_err());
    input[0].reference.source_content_hash = input[0].article.fingerprint().unwrap();
    assert!(store.stage_articles(run.id, &input).await.is_err());
}
