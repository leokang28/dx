use super::facts::PgStore;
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
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sqlx::{Row, postgres::PgRow};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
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

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct StoredRelation {
    pub id: Uuid,
    pub content_hash: String,
    pub from_event: String,
    pub to_event: String,
    pub kind: String,
    pub evidence_id: Uuid,
    pub effective_at: DateTime<Utc>,
    pub known_at: DateTime<Utc>,
    pub reason: String,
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
        let mode_str = json(&r.mode)?;
        sqlx::query(
            "INSERT INTO news_discovery_run(
                id,intent_key,request_hash,input_manifest_id,as_of,mode,
                rule_version,rule_hash,dedup_window_seconds,
                dictionary_version,dictionary_hash,expected_articles
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
             ON CONFLICT(intent_key) DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(&r.intent_key)
        .bind(&hash)
        .bind(input.id)
        .bind(r.as_of)
        .bind(mode_str.as_str().unwrap())
        .bind(&rules.version)
        .bind(&rules.hash)
        .bind(r.rules.dedup_window_seconds)
        .bind(&dictionary.version)
        .bind(&dictionary.hash)
        .bind(count as i32)
        .execute(&mut *tx)
        .await?;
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
        let context = sqlx::query(
            "SELECT input_manifest_id,as_of,mode,sealed FROM news_discovery_run WHERE id=$1 FOR UPDATE",
        )
        .bind(run)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
        if context.try_get::<bool, _>("sealed")? {
            return Err(conflict("sealed"));
        }
        let manifest: Uuid = context.try_get("input_manifest_id")?;
        let as_of: DateTime<Utc> = context.try_get("as_of")?;
        let strict = context.try_get::<String, _>("mode")? == "strict_live";
        for a in articles {
            if a.reference.key != a.article.key()
                || a.reference.source_content_hash != a.article.fingerprint()?
                || a.article.published_at > as_of
                || strict && a.first_read_at > as_of
            {
                return Err(conflict("article"));
            }
        }
        let member_units: Vec<Uuid> = articles.iter().map(|a| a.input_unit_id).collect();
        let member_ords: Vec<i32> = articles.iter().map(|a| a.member_ordinal as i32).collect();
        let member_hashes: Vec<&str> = articles
            .iter()
            .map(|a| a.reference.source_content_hash.as_str())
            .collect();
        let valid: i64 = sqlx::query_scalar(
            "SELECT count(*)
             FROM unnest($1::uuid[],$2::int[],$3::text[]) AS k(unit_id,ordinal,hash)
             JOIN direct_input_member m
               ON m.unit_id=k.unit_id AND m.ordinal=k.ordinal AND m.source_content_hash=k.hash
             JOIN direct_input_unit u
               ON u.id=m.unit_id AND u.manifest_id=$4 AND u.state='sealed'",
        )
        .bind(&member_units)
        .bind(&member_ords)
        .bind(&member_hashes)
        .bind(manifest)
        .fetch_one(&mut *tx)
        .await?;
        if valid != articles.len() as i64 {
            return Err(conflict("input_unit"));
        }
        let mut q = sqlx::QueryBuilder::new(
            "INSERT INTO article_evidence(id,run_id,input_unit_id,member_ordinal,source,public_id,source_content_hash,published_at,first_read_at,title_only,title_excerpt,source_url) ",
        );
        q.push_values(articles, |mut b, a| {
            b.push_bind(Uuid::new_v4())
                .push_bind(run)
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
        q.push(" ON CONFLICT(run_id,input_unit_id,member_ordinal) DO NOTHING")
            .build()
            .execute(&mut *tx)
            .await?;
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
            "SELECT rule_hash,sealed,dedup_window_seconds,as_of,mode
             FROM news_discovery_run WHERE id=$1 FOR UPDATE",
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
        let seconds: i64 = context.try_get("dedup_window_seconds")?;
        let run_as_of: DateTime<Utc> = context.try_get("as_of")?;
        let run_mode: String = context.try_get("mode")?;
        if (last - first).num_seconds() >= seconds {
            return Err(conflict("dedup_window"));
        }
        let lock = content_hash(&(&c.rule_hash, kind_key(c.kind), &c.group_fingerprint))?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended($1,0))")
            .bind(lock)
            .execute(&mut *tx)
            .await?;
        let anchor_id: Uuid = sqlx::query_scalar(
            "SELECT id FROM article_evidence
             WHERE run_id=$1 AND input_unit_id=$2 AND member_ordinal=$3",
        )
        .bind(run)
        .bind(anchor.input_unit_id)
        .bind(anchor.member_ordinal as i32)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;

        // PIT-safe, mode-isolated, sealed-only cross-run event deduplication:
        // prevents future leakage, unsealed run pollution, and wall-clock non-determinism.
        let existing: Option<String> = sqlx::query_scalar(
            "SELECT event_id FROM news_event
             WHERE rule_hash=$1 AND kind=$2 AND group_fingerprint=$3
               AND mode=$4 AND sealed=true
               AND as_of<=$5 AND last_publication<=$5
               AND ($4<>'strict_live' OR first_known_at<=$5)
             GROUP BY event_id
             HAVING greatest(max(last_publication),$6) - least(min(first_publication),$7)
                    < make_interval(secs=>$8)
             ORDER BY min(first_publication), event_id
             LIMIT 1",
        )
        .bind(&c.rule_hash)
        .bind(kind_key(c.kind))
        .bind(&c.group_fingerprint)
        .bind(&run_mode)
        .bind(run_as_of)
        .bind(last)
        .bind(first)
        .bind(seconds as f64)
        .fetch_optional(&mut *tx)
        .await?;
        let event_id = existing.unwrap_or_else(|| c.proposed_event_id.clone());

        let mut evidence_ids = Vec::with_capacity(articles.len());
        for page in articles.chunks(1024) {
            let units = page.iter().map(|a| a.input_unit_id).collect::<Vec<_>>();
            let ords = page
                .iter()
                .map(|a| a.member_ordinal as i32)
                .collect::<Vec<_>>();
            let ids: Vec<Uuid> = sqlx::query_scalar(
                "SELECT a.id FROM unnest($1::uuid[],$2::int[]) k(unit,ord)
                 JOIN article_evidence a
                   ON a.run_id=$3 AND a.input_unit_id=k.unit AND a.member_ordinal=k.ord",
            )
            .bind(units)
            .bind(ords)
            .bind(run)
            .fetch_all(&mut *tx)
            .await?;
            if ids.len() != page.len() {
                return Err(conflict("members"));
            }
            evidence_ids.extend(ids);
        }
        evidence_ids.sort();
        evidence_ids.dedup();

        sqlx::query(
            "INSERT INTO news_event(
                run_id,ordinal,event_id,kind,rule_hash,group_fingerprint,
                as_of,mode,first_known_at,first_publication,last_publication,
                anchor_evidence_id,expected_members,evidence_ids,content,content_hash,members_hash,sealed
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17,false)
             ON CONFLICT(run_id,ordinal) DO NOTHING",
        )
        .bind(run)
        .bind(stage.ordinal as i32)
        .bind(&event_id)
        .bind(kind_key(c.kind))
        .bind(&c.rule_hash)
        .bind(&c.group_fingerprint)
        .bind(run_as_of)
        .bind(&run_mode)
        .bind(anchor.first_read_at)
        .bind(first)
        .bind(last)
        .bind(anchor_id)
        .bind(articles.len() as i32)
        .bind(&evidence_ids)
        .bind(&value)
        .bind(&hash)
        .bind(&members_hash)
        .execute(&mut *tx)
        .await?;

        let saved = sqlx::query(
            "SELECT event_id,content_hash,expected_members,members_hash
             FROM news_event WHERE run_id=$1 AND ordinal=$2",
        )
        .bind(run)
        .bind(stage.ordinal as i32)
        .fetch_one(&mut *tx)
        .await?;
        if saved.try_get::<String, _>("members_hash")? != members_hash
            || saved.try_get::<String, _>("event_id")? != event_id
            || saved.try_get::<String, _>("content_hash")? != hash
            || saved.try_get::<i32, _>("expected_members")? != articles.len() as i32
        {
            return Err(conflict("candidate"));
        }
        tx.commit().await?;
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
        let rows = sqlx::query(
            "SELECT c.ordinal,c.event_id,c.expected_members,c.content,a.*
             FROM news_event c
             JOIN article_evidence a ON a.id=c.anchor_evidence_id
             WHERE c.run_id=$1 ORDER BY c.ordinal",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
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
        // Verify both referenced events exist.
        let from_row = sqlx::query(
            "SELECT run_id,ordinal,relations FROM news_event
             WHERE event_id=$1 ORDER BY as_of,run_id,ordinal LIMIT 1 FOR UPDATE",
        )
        .bind(&r.from_event)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AppError::NotFound)?;
        let to_exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM news_event WHERE event_id=$1)")
                .bind(&r.to_event)
                .fetch_one(&mut *tx)
                .await?;
        if !to_exists {
            return Err(AppError::NotFound);
        }

        let mut from_rels: Vec<StoredRelation> = decode(from_row.try_get("relations")?)?;
        if let Some(existing) = from_rels.iter().find(|x| x.content_hash == hash) {
            let id = existing.id;
            tx.commit().await?;
            return Ok(id);
        }

        if r.kind == "merge" {
            let all_rels: Vec<serde_json::Value> = sqlx::query_scalar(
                "SELECT relations FROM news_event WHERE jsonb_array_length(relations) > 0",
            )
            .fetch_all(&mut *tx)
            .await?;
            let mut adj: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for val in all_rels {
                for rel in decode::<Vec<StoredRelation>>(val)? {
                    if rel.kind == "merge" {
                        adj.entry(rel.from_event).or_default().push(rel.to_event);
                    }
                }
            }
            let mut queue = VecDeque::from([r.to_event.clone()]);
            let mut seen = BTreeSet::from([r.to_event.clone()]);
            while let Some(cur) = queue.pop_front() {
                if cur == r.from_event {
                    return Err(DomainError::invalid("relation", "merge cycle").into());
                }
                if let Some(nexts) = adj.get(&cur) {
                    for n in nexts {
                        if seen.insert(n.clone()) {
                            queue.push_back(n.clone());
                        }
                    }
                }
            }
        }

        let id = Uuid::new_v4();
        from_rels.push(StoredRelation {
            id,
            content_hash: hash,
            from_event: r.from_event.clone(),
            to_event: r.to_event.clone(),
            kind: r.kind.clone(),
            evidence_id: r.evidence_id,
            effective_at: r.effective_at,
            known_at: r.known_at,
            reason: r.reason.clone(),
        });
        sqlx::query("UPDATE news_event SET relations=$3 WHERE run_id=$1 AND ordinal=$2")
            .bind(from_row.try_get::<Uuid, _>("run_id")?)
            .bind(from_row.try_get::<i32, _>("ordinal")?)
            .bind(json(&from_rels)?)
            .execute(&mut *tx)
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
        let all_rels: Vec<serde_json::Value> = sqlx::query_scalar(
            "SELECT relations FROM news_event WHERE jsonb_array_length(relations) > 0",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut matched = Vec::new();
        for val in all_rels {
            for rel in decode::<Vec<StoredRelation>>(val)? {
                if (rel.from_event == event || rel.to_event == event)
                    && rel.effective_at <= as_of
                    && rel.known_at <= as_of
                {
                    matched.push(rel);
                }
            }
        }
        matched.sort_by(|a, b| {
            (a.known_at, a.effective_at, a.id).cmp(&(b.known_at, b.effective_at, b.id))
        });
        if matched.len() > 1000 {
            return Err(DomainError::new(
                "capacity_exceeded",
                "relations",
                "more than 1000 relationships",
            )
            .into());
        }
        Ok(matched
            .into_iter()
            .map(|r| EventRelationRequest {
                from_event: r.from_event,
                to_event: r.to_event,
                kind: r.kind,
                evidence_id: r.evidence_id,
                effective_at: r.effective_at,
                known_at: r.known_at,
                reason: r.reason,
            })
            .collect())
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
        let expected_articles = row.try_get::<i32, _>("expected_articles")?;
        let staged_articles: i64 =
            sqlx::query_scalar("SELECT count(*) FROM article_evidence WHERE run_id=$1")
                .bind(id)
                .fetch_one(&mut **tx)
                .await?;
        let covered_articles: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT eid) FROM news_event, unnest(evidence_ids) AS eid WHERE run_id=$1",
        )
        .bind(id)
        .fetch_one(&mut **tx)
        .await?;
        if staged_articles != i64::from(expected_articles)
            || covered_articles != i64::from(expected_articles)
        {
            return Err(conflict("incomplete_articles"));
        }
        let rows = sqlx::query(
            "SELECT ordinal,event_id,content_hash,expected_members,members_hash
             FROM news_event WHERE run_id=$1 ORDER BY ordinal",
        )
        .bind(id)
        .fetch_all(&mut **tx)
        .await?;
        for (idx, r) in rows.iter().enumerate() {
            if r.try_get::<i32, _>("ordinal")? != idx as i32 {
                return Err(conflict("candidate_ordinal"));
            }
        }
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
        sqlx::query("UPDATE news_event SET sealed=true WHERE run_id=$1")
            .bind(id)
            .execute(&mut **tx)
            .await?;
        sqlx::query(
            "UPDATE news_discovery_run
             SET candidate_count=$2,similarities=$3,content_hash=$4,sealed=true
             WHERE id=$1",
        )
        .bind(id)
        .bind(candidates.len() as i32)
        .bind(json(similarity)?)
        .bind(hash)
        .execute(&mut **tx)
        .await?;
    } else if content_hash(&row.try_get::<serde_json::Value, _>("similarities")?)?
        != content_hash(similarity)?
    {
        return Err(conflict("similarities"));
    }
    Ok(())
}
