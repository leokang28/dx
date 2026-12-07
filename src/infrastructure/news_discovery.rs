use super::{datasets::freeze, facts::PgStore};
use crate::{
    application::{
        direct_inputs::DirectInputRepository,
        error::{AppError, Result},
        news_discovery::NewsRepository,
    },
    domain::{
        direct_inputs::InputScope,
        error::DomainError,
        news_result::*,
        news_similarity::SimilarityResult,
        news_text::ArticleObservation,
        policy::{Frozen, content_hash},
    },
};
use chrono::{DateTime, Utc};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::{Row, postgres::PgRow};
use uuid::Uuid;
fn json<T: Serialize>(v: &T) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(v).map_err(|_| DomainError::invalid("json", "encoding failed"))?)
}
fn decode<T: DeserializeOwned>(v: serde_json::Value) -> Result<T> {
    Ok(serde_json::from_value(v).map_err(|_| {
        DomainError::new("invariant_violation", "json", "invalid persisted content")
    })?)
}
fn run_row(row: &PgRow) -> Result<NewsRun> {
    Ok(NewsRun {
        id: row.try_get("id")?,
        input_manifest_id: row.try_get("input_manifest_id")?,
        as_of: row.try_get("as_of")?,
        mode: decode(serde_json::Value::String(row.try_get("mode")?))?,
        sealed: row.try_get("sealed")?,
        article_count: row.try_get::<i32, _>("expected_articles")? as usize,
        candidate_count: row
            .try_get::<Option<i32>, _>("candidate_count")?
            .unwrap_or(0) as usize,
        content_hash: row.try_get("content_hash")?,
    })
}
fn conflict(field: &str) -> AppError {
    DomainError::new(
        "context_conflict",
        field,
        "stored identity has different content",
    )
    .into()
}
impl NewsRepository for PgStore {
    async fn create_news_run(&self, r: &NewsRunRequest) -> Result<NewsRun> {
        let hash = r.identity_hash()?;
        let input = self.manifest(r.input_manifest_id).await?;
        if !input.sealed || input.plan.as_of != r.as_of || input.plan.mode != r.mode {
            return Err(conflict("input"));
        }
        let mut count = 0usize;
        let mut windows = Vec::new();
        for (i, s) in input.plan.units.iter().enumerate() {
            if let InputScope::News(w) = s {
                windows.push((w.from, w.to));
                count += self
                    .sealed_unit(input.id, i)
                    .await?
                    .ok_or(AppError::NotFound)?
                    .capture
                    .metadata
                    .accepted;
            }
        }
        windows.sort();
        if windows.is_empty()
            || count > 700000
            || windows.windows(2).any(|w| w[0].1 > w[1].0)
            || windows.last().unwrap().1 - windows[0].0 > chrono::Duration::days(7)
        {
            return Err(DomainError::invalid(
                "news_window",
                "nonoverlapping news windows spanning at most seven days required",
            )
            .into());
        }
        let mut tx = self.pool.begin().await?;
        let rules = Frozen::new(r.rules.version.clone(), r.rules.clone())?;
        let dictionary = Frozen::new(r.dictionary.version.clone(), r.dictionary.clone())?;
        freeze(&mut tx, "m1_news_rules", &rules).await?;
        freeze(&mut tx, "m1_entity_dictionary", &dictionary).await?;
        sqlx::query("INSERT INTO news_discovery_run(id,intent_key,request_hash,input_manifest_id,as_of,mode,rule_version,rule_hash,dictionary_version,dictionary_hash,expected_articles) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) ON CONFLICT(intent_key) DO NOTHING")
            .bind(Uuid::new_v4()).bind(&r.intent_key).bind(&hash).bind(input.id).bind(r.as_of).bind(json(&r.mode)?.as_str().unwrap())
            .bind(&rules.version).bind(&rules.hash).bind(&dictionary.version).bind(&dictionary.hash).bind(count as i32).execute(&mut *tx).await?;
        let row = sqlx::query("SELECT * FROM news_discovery_run WHERE intent_key=$1")
            .bind(&r.intent_key)
            .fetch_one(&mut *tx)
            .await?;
        if row.try_get::<String, _>("request_hash")? != hash {
            return Err(conflict("intent_key"));
        }
        let out = run_row(&row)?;
        tx.commit().await?;
        Ok(out)
    }
    async fn stage_articles(&self, run: Uuid, articles: &[ArticleObservation]) -> Result<()> {
        if articles.is_empty() || articles.len() > 1024 {
            return Err(DomainError::invalid("page", "1..1024 articles required").into());
        }
        let mut tx = self.pool.begin().await?;
        let context=sqlx::query("SELECT input_manifest_id,as_of,mode,sealed FROM news_discovery_run WHERE id=$1 FOR UPDATE").bind(run).fetch_optional(&mut *tx).await?.ok_or(AppError::NotFound)?;
        if context.try_get::<bool, _>("sealed")? {
            return Err(conflict("sealed"));
        }
        let manifest: Uuid = context.try_get("input_manifest_id")?;
        let as_of: DateTime<Utc> = context.try_get("as_of")?;
        let strict = context.try_get::<String, _>("mode")? == "strict_live";
        // Verify source projections before retaining only small evidence excerpts.
        for a in articles {
            if a.reference.key != a.article.key()
                || a.reference.source_content_hash != a.article.fingerprint()?
                || a.article.published_at > as_of
                || strict && a.first_read_at > as_of
            {
                return Err(conflict("article"));
            }
        }
        let units = articles
            .iter()
            .map(|a| a.input_unit_id)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let valid:i64=sqlx::query_scalar("SELECT count(*) FROM direct_input_unit WHERE id=ANY($1) AND manifest_id=$2 AND state='sealed'").bind(&units).bind(manifest).fetch_one(&mut *tx).await?;
        if valid != units.len() as i64 {
            return Err(conflict("input_unit"));
        }
        let mut q = sqlx::QueryBuilder::new(
            "INSERT INTO article_evidence(id,input_unit_id,member_ordinal,source,public_id,source_content_hash,published_at,first_read_at,title_only,title_excerpt,source_url) ",
        );
        q.push_values(articles, |mut b, a| {
            b.push_bind(Uuid::new_v4())
                .push_bind(a.input_unit_id)
                .push_bind(a.member_ordinal as i32)
                .push_bind(&a.article.source)
                .push_bind(&a.article.public_id)
                .push_bind(&a.reference.source_content_hash)
                .push_bind(a.article.published_at)
                .push_bind(a.first_read_at)
                .push_bind(a.article.title_only())
                .push_bind(
                    a.article
                        .title
                        .as_deref()
                        .unwrap_or("")
                        .chars()
                        .take(512)
                        .collect::<String>(),
                )
                .push_bind(&a.article.source_url);
        });
        q.push(" ON CONFLICT(input_unit_id,member_ordinal) DO NOTHING")
            .build()
            .execute(&mut *tx)
            .await?;
        let ord = articles
            .iter()
            .map(|a| a.member_ordinal as i32)
            .collect::<Vec<_>>();
        let unit = articles.iter().map(|a| a.input_unit_id).collect::<Vec<_>>();
        sqlx::query("INSERT INTO news_run_article(run_id,evidence_id) SELECT $1,e.id FROM unnest($2::uuid[],$3::int[]) k(unit,ord) JOIN article_evidence e ON e.input_unit_id=k.unit AND e.member_ordinal=k.ord ON CONFLICT DO NOTHING").bind(run).bind(&unit).bind(&ord).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }
    async fn stage_candidate(&self, run: Uuid, stage: CandidateStage<'_>) -> Result<String> {
        let c = stage.candidate;
        if c.members.is_empty() || c.members.len() > 700000 || stage.ordinal >= 3500000 {
            return Err(DomainError::invalid("candidate", "invalid candidate bound").into());
        }
        let articles = c
            .members
            .iter()
            .map(|&i| {
                stage
                    .observations
                    .get(i)
                    .ok_or_else(|| DomainError::invalid("member", "unknown article"))
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let first = articles
            .iter()
            .map(|a| a.article.published_at)
            .min()
            .unwrap();
        let last = articles
            .iter()
            .map(|a| a.article.published_at)
            .max()
            .unwrap();
        let anchor = stage
            .observations
            .get(c.anchor)
            .ok_or_else(|| DomainError::invalid("anchor", "missing anchor"))?;
        let value = json(stage.content)?;
        let hash = content_hash(&value)?;
        let mut member_keys = articles
            .iter()
            .map(|a| {
                (
                    a.input_unit_id,
                    a.member_ordinal,
                    &a.reference.source_content_hash,
                )
            })
            .collect::<Vec<_>>();
        member_keys.sort();
        if member_keys.windows(2).any(|p| p[0] == p[1]) {
            return Err(conflict("duplicate_member"));
        }
        let members_hash = content_hash(&member_keys)?;
        let mut tx = self.pool.begin().await?;
        let context = sqlx::query(
            "SELECT rule_hash,sealed,rule_version FROM news_discovery_run WHERE id=$1 FOR UPDATE",
        )
        .bind(run)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
        if context.try_get::<String, _>("rule_hash")? != c.rule_hash
            || context.try_get::<bool, _>("sealed")?
        {
            return Err(conflict("rule_or_sealed"));
        }
        let rule: serde_json::Value = sqlx::query_scalar(
            "SELECT content FROM frozen_policy WHERE kind='m1_news_rules' AND version=$1",
        )
        .bind(context.try_get::<String, _>("rule_version")?)
        .fetch_one(&mut *tx)
        .await?;
        let seconds = rule["dedup_window_seconds"]
            .as_i64()
            .ok_or_else(|| DomainError::invalid("rules", "missing dedup window"))?;
        if (last - first).num_seconds() >= seconds {
            return Err(conflict("dedup_window"));
        }
        let lock = content_hash(&(&c.rule_hash, kind_key(c.kind), &c.group_fingerprint))?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
            .bind(lock)
            .execute(&mut *tx)
            .await?;
        let anchor_id:Uuid=sqlx::query_scalar("SELECT a.id FROM article_evidence a JOIN news_run_article r ON r.evidence_id=a.id WHERE r.run_id=$1 AND a.input_unit_id=$2 AND a.member_ordinal=$3").bind(run).bind(anchor.input_unit_id).bind(anchor.member_ordinal as i32).fetch_optional(&mut *tx).await?.ok_or(AppError::NotFound)?;
        let existing:Option<String>=sqlx::query_scalar("SELECT e.id FROM news_event e JOIN news_event_extent x ON x.event_id=e.id WHERE e.rule_hash=$1 AND e.kind=$2 AND e.group_fingerprint=$3 GROUP BY e.id HAVING greatest(max(x.last_publication),$4)-least(min(x.first_publication),$5)<make_interval(secs=>$6) ORDER BY e.created_at,e.id LIMIT 1")
            .bind(&c.rule_hash).bind(kind_key(c.kind)).bind(&c.group_fingerprint).bind(last).bind(first).bind(seconds as f64).fetch_optional(&mut *tx).await?;
        let event_id = existing.unwrap_or_else(|| c.proposed_event_id.clone());
        sqlx::query("INSERT INTO news_event(id,kind,rule_hash,group_fingerprint,anchor_evidence_id,first_known_at) VALUES($1,$2,$3,$4,$5,$6) ON CONFLICT DO NOTHING").bind(&event_id).bind(kind_key(c.kind)).bind(&c.rule_hash).bind(&c.group_fingerprint).bind(anchor_id).bind(anchor.first_read_at).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO news_event_extent(event_id,run_id,first_publication,last_publication) VALUES($1,$2,$3,$4) ON CONFLICT DO NOTHING").bind(&event_id).bind(run).bind(first).bind(last).execute(&mut *tx).await?;
        sqlx::query("INSERT INTO news_run_candidate(run_id,ordinal,event_id,anchor_evidence_id,expected_members,content,content_hash,members_hash) VALUES($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT DO NOTHING")
            .bind(run).bind(stage.ordinal as i32).bind(&event_id).bind(anchor_id).bind(articles.len() as i32).bind(value).bind(&hash).bind(&members_hash).execute(&mut *tx).await?;
        let saved=sqlx::query("SELECT event_id,content_hash,expected_members,members_hash FROM news_run_candidate WHERE run_id=$1 AND ordinal=$2").bind(run).bind(stage.ordinal as i32).fetch_one(&mut *tx).await?;
        if saved.try_get::<String, _>("members_hash")? != members_hash
            || saved.try_get::<String, _>("event_id")? != event_id
            || saved.try_get::<String, _>("content_hash")? != hash
            || saved.try_get::<i32, _>("expected_members")? != articles.len() as i32
        {
            return Err(conflict("candidate"));
        }
        tx.commit().await?;
        for page in articles.chunks(1024) {
            let mut tx = self.pool.begin().await?;
            let units = page.iter().map(|a| a.input_unit_id).collect::<Vec<_>>();
            let ords = page
                .iter()
                .map(|a| a.member_ordinal as i32)
                .collect::<Vec<_>>();
            let ids:Vec<Uuid>=sqlx::query_scalar("SELECT a.id FROM unnest($1::uuid[],$2::int[]) k(unit,ord) JOIN article_evidence a ON a.input_unit_id=k.unit AND a.member_ordinal=k.ord JOIN news_run_article r ON r.evidence_id=a.id WHERE r.run_id=$3").bind(units).bind(ords).bind(run).fetch_all(&mut *tx).await?;
            if ids.len() != page.len() {
                return Err(conflict("members"));
            }
            sqlx::query("INSERT INTO news_candidate_evidence(run_id,ordinal,evidence_id) SELECT $1,$2,unnest($3::uuid[]) ON CONFLICT DO NOTHING").bind(run).bind(stage.ordinal as i32).bind(&ids).execute(&mut *tx).await?;
            sqlx::query("INSERT INTO event_evidence(event_id,evidence_id,known_at) SELECT $1,id,first_read_at FROM article_evidence WHERE id=ANY($2) ON CONFLICT DO NOTHING").bind(&event_id).bind(ids).execute(&mut *tx).await?;
            tx.commit().await?;
        }
        Ok(event_id)
    }
    async fn seal_news_run(
        &self,
        id: Uuid,
        similarity: &SimilarityResult,
    ) -> Result<NewsRunResult> {
        let mut tx = self.pool.begin().await?;
        seal_news_run_tx(&mut tx, id, similarity).await?;
        tx.commit().await?;
        self.news_result(id).await
    }
    async fn news_result(&self, id: Uuid) -> Result<NewsRunResult> {
        let row = sqlx::query("SELECT * FROM news_discovery_run WHERE id=$1 AND sealed")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?;
        let rows=sqlx::query("SELECT c.ordinal,c.event_id,c.expected_members,c.content,a.* FROM news_run_candidate c JOIN article_evidence a ON a.id=c.anchor_evidence_id WHERE c.run_id=$1 ORDER BY c.ordinal").bind(id).fetch_all(&self.pool).await?;
        let candidates = rows
            .iter()
            .map(|r| {
                Ok(StoredCandidate {
                    ordinal: r.try_get::<i32, _>("ordinal")? as usize,
                    event_id: r.try_get("event_id")?,
                    member_count: r.try_get::<i32, _>("expected_members")? as usize,
                    content: decode(r.try_get("content")?)?,
                    anchor: ArticleEvidence {
                        id: r.try_get("id")?,
                        input_unit_id: r.try_get("input_unit_id")?,
                        member_ordinal: r.try_get::<i32, _>("member_ordinal")? as usize,
                        source: r.try_get("source")?,
                        public_id: r.try_get("public_id")?,
                        source_content_hash: r.try_get("source_content_hash")?,
                        published_at: r.try_get("published_at")?,
                        first_read_at: r.try_get("first_read_at")?,
                        title_only: r.try_get("title_only")?,
                        title_excerpt: r.try_get("title_excerpt")?,
                        source_url: r.try_get("source_url")?,
                    },
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(NewsRunResult {
            run: run_row(&row)?,
            candidates,
            similarities: decode(row.try_get("similarities")?)?,
        })
    }
    async fn append_relation(&self, r: &EventRelationRequest) -> Result<Uuid> {
        r.validate()?;
        let hash = content_hash(r)?;
        let mut tx = self.pool.begin().await?;
        // One short graph-write lock serializes cycle checks; reads remain concurrent.
        sqlx::query("SELECT pg_advisory_xact_lock(7142501)")
            .execute(&mut *tx)
            .await?;
        let known: DateTime<Utc> =
            sqlx::query_scalar("SELECT first_read_at FROM article_evidence WHERE id=$1")
                .bind(r.evidence_id)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(AppError::NotFound)?;
        if r.known_at < known {
            return Err(DomainError::invalid("known_at", "cannot predate evidence receipt").into());
        }
        if r.kind == "merge" {
            let cyclic:bool=sqlx::query_scalar("WITH RECURSIVE reachable(id) AS (SELECT $1::text UNION SELECT e.to_event FROM event_relation e JOIN reachable r ON r.id=e.from_event WHERE e.kind='merge') SELECT EXISTS(SELECT 1 FROM reachable WHERE id=$2)").bind(&r.to_event).bind(&r.from_event).fetch_one(&mut *tx).await?;
            if cyclic {
                return Err(DomainError::invalid("relation", "merge cycle").into());
            }
        }
        sqlx::query("INSERT INTO event_relation(id,content_hash,from_event,to_event,kind,evidence_id,effective_at,known_at,reason) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT(content_hash) DO NOTHING")
            .bind(Uuid::new_v4()).bind(&hash).bind(&r.from_event).bind(&r.to_event).bind(&r.kind).bind(r.evidence_id).bind(r.effective_at).bind(r.known_at).bind(&r.reason).execute(&mut *tx).await?;
        let id = sqlx::query_scalar("SELECT id FROM event_relation WHERE content_hash=$1")
            .bind(hash)
            .fetch_one(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(id)
    }
    async fn relations(
        &self,
        event: &str,
        as_of: DateTime<Utc>,
    ) -> Result<Vec<EventRelationRequest>> {
        crate::domain::time::validate_timestamp(as_of, "as_of")?;
        let rows=sqlx::query("SELECT * FROM event_relation WHERE (from_event=$1 OR to_event=$1) AND effective_at<=$2 AND known_at<=$2 ORDER BY known_at,effective_at,id LIMIT 1001").bind(event).bind(as_of).fetch_all(&self.pool).await?;
        if rows.len() > 1000 {
            return Err(DomainError::new(
                "capacity_exceeded",
                "relations",
                "more than 1000 relationships",
            )
            .into());
        }
        rows.iter()
            .map(|r| {
                Ok(EventRelationRequest {
                    from_event: r.try_get("from_event")?,
                    to_event: r.try_get("to_event")?,
                    kind: r.try_get("kind")?,
                    evidence_id: r.try_get("evidence_id")?,
                    effective_at: r.try_get("effective_at")?,
                    known_at: r.try_get("known_at")?,
                    reason: r.try_get("reason")?,
                })
            })
            .collect()
    }
}

pub(crate) async fn seal_news_run_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    similarity: &SimilarityResult,
) -> Result<()> {
    let row = sqlx::query("SELECT * FROM news_discovery_run WHERE id=$1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(AppError::NotFound)?;
    if !row.try_get::<bool, _>("sealed")? {
        let rows=sqlx::query("SELECT ordinal,event_id,content_hash,expected_members,members_hash FROM news_run_candidate WHERE run_id=$1 ORDER BY ordinal").bind(id).fetch_all(&mut **tx).await?;
        let candidates = rows
            .iter()
            .map(|r| {
                Ok((
                    r.try_get::<i32, _>("ordinal")?,
                    r.try_get::<String, _>("event_id")?,
                    r.try_get::<String, _>("content_hash")?,
                    r.try_get::<i32, _>("expected_members")?,
                    r.try_get::<String, _>("members_hash")?,
                ))
            })
            .collect::<std::result::Result<Vec<_>, sqlx::Error>>()?;
        let hash = content_hash(&(
            row.try_get::<String, _>("request_hash")?,
            &candidates,
            similarity,
        ))?;
        sqlx::query("UPDATE news_discovery_run SET candidate_count=$2,similarities=$3,content_hash=$4,sealed=true WHERE id=$1").bind(id).bind(candidates.len() as i32).bind(json(similarity)?).bind(hash).execute(&mut **tx).await?;
    } else if content_hash(&row.try_get::<serde_json::Value, _>("similarities")?)?
        != content_hash(similarity)?
    {
        return Err(conflict("similarities"));
    }

    Ok(())
}
