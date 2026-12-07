//! Immutable task intent, resumable bounded staging, and fenced publication.
use super::{episode_history, episode_inputs::decode, facts::PgStore};
use crate::{
    application::{
        episode_runs::{EpisodeRepository, EpisodeRun},
        error::{AppError, Result},
        m1_worker::M1JobRepository,
    },
    domain::{
        episode_contract::*, episode_inputs::EpisodeInputs, episode_request::EpisodeRunRequest,
        episode_tracking::EpisodeStep, m1_job::M1Job, policy::content_hash,
    },
};
use serde::{Serialize, de::DeserializeOwned};
use sqlx::{Postgres, Row, Transaction};
use std::collections::BTreeMap;
use uuid::Uuid;

fn json<T: Serialize>(value: &T) -> Result<serde_json::Value> {
    serde_json::to_value(value).map_err(|_| conflict("episode_encoding").into())
}
fn typed<T: DeserializeOwned>(value: serde_json::Value) -> Result<T> {
    decode(value, &mut 0)
}

impl PgStore {
    /// Create a history child from exactly the parent's frozen relation hashes.
    pub async fn create_history_episode_job(
        &self,
        request: &EpisodeRunRequest,
        relation_hashes: &[String],
    ) -> Result<M1Job> {
        self.create_episode_with_relations(request, Some(relation_hashes))
            .await
    }

    async fn create_episode_with_relations(
        &self,
        request: &EpisodeRunRequest,
        relation_hashes: Option<&[String]>,
    ) -> Result<M1Job> {
        request.validate()?;
        episode_history::validate_relation_selection(&request.rules, relation_hashes)?;
        let business_hash = match relation_hashes {
            Some(selected) => content_hash(&(
                "history-episode-request-v1",
                request.evidence_run_id,
                &request.context,
                request.previous_run_id,
                &request.rules,
                crate::BUILD_FINGERPRINT,
                selected,
            ))?,
            // Preserve the original request identity for ordinary episode jobs.
            None => content_hash(&(
                "episode-request-v1",
                request.evidence_run_id,
                &request.context,
                request.previous_run_id,
                &request.rules,
                crate::BUILD_FINGERPRINT,
            ))?,
        };
        let request_hash = content_hash(&(&business_hash, &request.retry))?;
        // First honor an existing immutable intent: late relations cannot alter retries.
        if let Some(row) =
            sqlx::query("SELECT id,kind,request_hash FROM m1_job WHERE intent_key=$1")
                .bind(&request.intent_key)
                .fetch_optional(&self.pool)
                .await?
        {
            if row.try_get::<String, _>("kind")? != "theme_episodes"
                || row.try_get::<String, _>("request_hash")? != request_hash
            {
                return Err(conflict("intent_key").into());
            }
            return self.m1_job(row.try_get("id")?).await;
        }
        let input = tokio::time::timeout(
            std::time::Duration::from_secs(300),
            episode_history::freeze_input(self, request, relation_hashes),
        )
        .await
        .map_err(|_| AppError::WorkTimeout)??;
        let input_hash = input.content_hash()?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("INSERT INTO m1_job(id,kind,intent_key,request_hash,manifest_id,retry,build_fingerprint,total_units,deadline_at) VALUES($1,'theme_episodes',$2,$3,$4,$5,$6,1,clock_timestamp()+$7::int*interval '1 second') ON CONFLICT(intent_key) DO NOTHING")
            .bind(Uuid::new_v4()).bind(&request.intent_key).bind(&request_hash).bind(request.context.input_manifest_id).bind(json(&request.retry)?).bind(crate::BUILD_FINGERPRINT).bind(request.retry.total_timeout_seconds as i32).execute(&mut *tx).await?;
        let row =
            sqlx::query("SELECT id,kind,request_hash FROM m1_job WHERE intent_key=$1 FOR UPDATE")
                .bind(&request.intent_key)
                .fetch_one(&mut *tx)
                .await?;
        if row.try_get::<String, _>("kind")? != "theme_episodes"
            || row.try_get::<String, _>("request_hash")? != request_hash
        {
            return Err(conflict("intent_key").into());
        }
        let id = row.try_get("id")?;
        // A concurrent creator's first committed input is authoritative for this intent.
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM episode_intent WHERE job_id=$1)")
                .bind(id)
                .fetch_one(&mut *tx)
                .await?;
        if !exists {
            sqlx::query("INSERT INTO episode_intent(job_id,source_run_id,previous_run_id,business_hash,payload,frozen_input,input_hash) VALUES($1,$2,$3,$4,$5,$6,$7)")
                .bind(id).bind(request.evidence_run_id).bind(request.previous_run_id).bind(&business_hash).bind(json(request)?).bind(json(&input)?).bind(&input_hash).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        self.m1_job(id).await
    }
}

impl EpisodeRepository for PgStore {
    async fn create_episode_job(&self, request: &EpisodeRunRequest) -> Result<M1Job> {
        self.create_episode_with_relations(request, None).await
    }

    async fn episode_request(&self, id: Uuid) -> Result<EpisodeRunRequest> {
        typed(
            sqlx::query_scalar("SELECT payload FROM episode_intent WHERE job_id=$1")
                .bind(id)
                .fetch_optional(&self.pool)
                .await?
                .ok_or(AppError::NotFound)?,
        )
    }
    async fn episode_input(&self, id: Uuid) -> Result<EpisodeInputs> {
        let row = sqlx::query("SELECT frozen_input,input_hash FROM episode_intent WHERE job_id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?;
        let input: EpisodeInputs = typed(row.try_get("frozen_input")?)?;
        if input.content_hash()? != row.try_get::<String, _>("input_hash")? {
            return Err(conflict("episode_frozen_input").into());
        }
        Ok(input)
    }
    async fn episode_run(&self, id: Uuid) -> Result<EpisodeRun> {
        let r = sqlx::query("SELECT r.previous_run_id,r.input_hash,r.prepared_hash,r.sealed,r.content_hash,r.expected_snapshots,r.expected_relations,r.expected_frontier,r.expected_expiries,i.frozen_input->'context' AS context,i.frozen_input->'coverage' AS coverage FROM episode_run r JOIN episode_intent i ON i.job_id=r.id WHERE r.id=$1").bind(id).fetch_optional(&self.pool).await?.ok_or(AppError::NotFound)?;
        Ok(EpisodeRun {
            id,
            previous_run_id: r.try_get("previous_run_id")?,
            context: typed(r.try_get("context")?)?,
            input_hash: r.try_get("input_hash")?,
            prepared_hash: r.try_get("prepared_hash")?,
            sealed: r.try_get("sealed")?,
            content_hash: r.try_get("content_hash")?,
            snapshots: r.try_get::<i32, _>("expected_snapshots")? as usize,
            relations: r.try_get::<i32, _>("expected_relations")? as usize,
            frontier: r.try_get::<i32, _>("expected_frontier")? as usize,
            expiries: r.try_get::<i32, _>("expected_expiries")? as usize,
            coverage: typed(r.try_get("coverage")?)?,
            limitations: vec![
                "exploratory_only".into(),
                "episode_identity_not_verified_theme_or_prediction".into(),
                "discovery_members_not_independently_validated".into(),
                "coverage_unknown_not_market_inactive".into(),
            ],
        })
    }
    async fn episode_step(&self, id: Uuid) -> Result<EpisodeStep> {
        let row = sqlx::query("SELECT step,content_hash FROM episode_run WHERE id=$1 AND sealed")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?;
        let step: EpisodeStep = typed(row.try_get("step")?)?;
        if step.fingerprint()? != step.content_hash
            || step.content_hash != row.try_get::<String, _>("content_hash")?
        {
            return Err(conflict("episode_sealed_step").into());
        }
        Ok(step)
    }
    async fn stage_episode(
        &self,
        id: Uuid,
        input: &EpisodeInputs,
        step: &EpisodeStep,
    ) -> Result<()> {
        if input.content_hash()? != step.input_hash
            || step.fingerprint()? != step.content_hash
            || content_hash(&input.context)? != content_hash(&step.context)?
            || step.rule_hash != input.rules.content_hash()?
        {
            return Err(conflict("episode_output").into());
        }
        let request = self.episode_request(id).await?;
        let stored = self.episode_input(id).await?;
        if stored.content_hash()? != step.input_hash {
            return Err(conflict("episode_input").into());
        }
        let rows = output_rows(self, id, request.previous_run_id, input, step).await?;
        let c = &step.context;
        sqlx::query("INSERT INTO episode_run(id,chain_id,previous_run_id,source_run_id,input_manifest_id,as_of,session_date,sequence,policy_hash,build_fingerprint,rule_hash,input_hash,prepared_hash,expected_snapshots,expected_relations,expected_frontier,expected_expiries) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16,$17) ON CONFLICT DO NOTHING")
            .bind(id).bind(&c.chain_id).bind(request.previous_run_id).bind(c.source_run_id).bind(c.input_manifest_id).bind(c.as_of).bind(c.session_date).bind(c.sequence as i32).bind(&c.policy_hash).bind(&c.build_fingerprint).bind(&step.rule_hash).bind(&step.input_hash).bind(&step.content_hash)
            .bind(rows.snapshots.len() as i32).bind(rows.relations.len() as i32).bind(rows.frontier.len() as i32).bind(rows.expiries.len() as i32).execute(&self.pool).await?;
        let run = self.episode_run(id).await?;
        if run.prepared_hash != step.content_hash {
            return Err(conflict("episode_prepared_output").into());
        }
        if run.sealed {
            return Ok(());
        }
        for (table, values) in rows.tables() {
            for page in values.chunks(128) {
                stage_page(self, id, table, page).await?;
            }
        }
        Ok(())
    }
}

struct OutputRows {
    snapshots: Vec<serde_json::Value>,
    sources: Vec<serde_json::Value>,
    relations: Vec<serde_json::Value>,
    frontier: Vec<serde_json::Value>,
    expiries: Vec<serde_json::Value>,
}
impl OutputRows {
    fn tables(&self) -> [(&'static str, &[serde_json::Value]); 5] {
        [
            ("episode_snapshot", &self.snapshots),
            ("episode_source_observation", &self.sources),
            ("episode_relation", &self.relations),
            ("episode_frontier", &self.frontier),
            ("episode_expiry", &self.expiries),
        ]
    }
}

async fn output_rows(
    store: &PgStore,
    id: Uuid,
    previous: Option<Uuid>,
    input: &EpisodeInputs,
    step: &EpisodeStep,
) -> Result<OutputRows> {
    let ancestors = episode_history::ancestors(store, previous).await?;
    let snapshot_ids = input
        .previous
        .iter()
        .chain(&input.restart_candidates)
        .map(|p| &p.snapshot.snapshot_id)
        .collect::<Vec<_>>();
    let mut locations = BTreeMap::<String, Uuid>::new();
    for page in snapshot_ids.chunks(128) {
        let rows = sqlx::query("SELECT snapshot_id,run_id FROM episode_snapshot WHERE run_id=ANY($1) AND snapshot_id=ANY($2)").bind(&ancestors).bind(page).fetch_all(&store.pool).await?;
        for r in rows {
            if locations
                .insert(r.try_get("snapshot_id")?, r.try_get("run_id")?)
                .is_some()
            {
                return Err(conflict("episode_parent_identity").into());
            }
        }
    }
    if locations.len() != snapshot_ids.len() {
        return Err(conflict("episode_parent_missing").into());
    }
    build_rows(id, &locations, input, step)
}

fn build_rows(
    id: Uuid,
    locations: &BTreeMap<String, Uuid>,
    input: &EpisodeInputs,
    step: &EpisodeStep,
) -> Result<OutputRows> {
    let mut rows = OutputRows {
        snapshots: vec![],
        sources: vec![],
        relations: vec![],
        frontier: vec![],
        expiries: vec![],
    };
    for s in &step.snapshots {
        s.validate(&input.rules)?;
        rows.snapshots.push(serde_json::json!({"snapshot_id":s.snapshot_id,"episode_id":s.episode_id,"theme_id":s.observation.theme_id()?,"source_run_id":s.context.source_run_id,"members":s.observation.members,"origin":s.observation.origin,"content":s,"content_hash":content_hash(s)?}));
        for observation in &s.observation.source_observation_ids {
            rows.sources.push(serde_json::json!({"snapshot_id":s.snapshot_id,"source_run_id":s.context.source_run_id,"observation_id":observation}));
        }
        for parent in &s.parents {
            rows.relations.push(serde_json::json!({"child_snapshot_id":s.snapshot_id,"parent_run_id":locations.get(&parent.snapshot_id).ok_or_else(|| conflict("episode_parent_location"))?,"parent_snapshot_id":parent.snapshot_id,"transition":s.transition,"evidence":parent.evidence,"content_hash":content_hash(&(s.snapshot_id.as_str(),parent))?}));
        }
        rows.frontier
            .push(frontier(&s.episode_id, id, &s.snapshot_id, 0, 0)?);
    }
    for a in &step.absences {
        let location = *locations
            .get(&a.last_snapshot_id)
            .ok_or_else(|| conflict("episode_absence_location"))?;
        let row = frontier(
            &a.episode_id,
            location,
            &a.last_snapshot_id,
            a.missing_sessions,
            a.unknown_sessions,
        )?;
        if a.continuation_expired {
            rows.expiries.push(row);
        } else {
            rows.frontier.push(row);
        }
    }
    if rows.frontier.len() > input.rules.max_previous {
        return Err(capacity("episode_frontier").into());
    }
    Ok(rows)
}
fn frontier(
    episode: &str,
    run: Uuid,
    snapshot: &str,
    missing: u32,
    unknown: u32,
) -> Result<serde_json::Value> {
    Ok(
        serde_json::json!({"episode_id":episode,"snapshot_run_id":run,"snapshot_id":snapshot,"missing_sessions":missing,"unknown_sessions":unknown,"content_hash":content_hash(&(episode,snapshot,missing,unknown))?}),
    )
}

async fn stage_page(
    store: &PgStore,
    id: Uuid,
    table: &str,
    page: &[serde_json::Value],
) -> Result<()> {
    let columns = match table {
        "episode_snapshot" => {
            "snapshot_id text,episode_id text,theme_id text,source_run_id uuid,members text[],origin jsonb,content jsonb,content_hash text"
        }
        "episode_source_observation" => "snapshot_id text,source_run_id uuid,observation_id text",
        "episode_relation" => {
            "child_snapshot_id text,parent_run_id uuid,parent_snapshot_id text,transition text,evidence jsonb,content_hash text"
        }
        "episode_frontier" | "episode_expiry" => {
            "episode_id text,snapshot_run_id uuid,snapshot_id text,missing_sessions integer,unknown_sessions integer,content_hash text"
        }
        _ => return Err(conflict("episode_table").into()),
    };
    let names = columns
        .split(',')
        .map(|c| c.split_whitespace().next().expect("static column"))
        .collect::<Vec<_>>()
        .join(",");
    let mut tx = store.pool.begin().await?;
    sqlx::query("SELECT id FROM episode_run WHERE id=$1 AND NOT sealed FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| conflict("episode_sealed"))?;
    let query = format!(
        "INSERT INTO {table}(run_id,{names}) SELECT $1,x.* FROM jsonb_to_recordset($2) AS x({columns}) ON CONFLICT DO NOTHING"
    );
    // Table and column identifiers above come exclusively from this static allowlist.
    sqlx::query(sqlx::AssertSqlSafe(query))
        .bind(id)
        .bind(json(&page)?)
        .execute(&mut *tx)
        .await?;
    // Check page content too: ON CONFLICT must not silently accept a different result.
    let keys = match table {
        "episode_snapshot" => "t.snapshot_id=p.snapshot_id",
        "episode_source_observation" => "t.observation_id=p.observation_id",
        "episode_relation" => {
            "t.child_snapshot_id=p.child_snapshot_id AND t.parent_run_id=p.parent_run_id AND t.parent_snapshot_id=p.parent_snapshot_id"
        }
        _ => "t.episode_id=p.episode_id",
    };
    let query = format!(
        "SELECT to_jsonb(t)-'recorded_at'-'run_id' FROM {table} t JOIN jsonb_to_recordset($2) AS p({columns}) ON {keys} WHERE t.run_id=$1"
    );
    let actual = sqlx::query_scalar::<_, serde_json::Value>(sqlx::AssertSqlSafe(query))
        .bind(id)
        .bind(json(&page)?)
        .fetch_all(&mut *tx)
        .await?;
    let expected = page
        .iter()
        .map(content_hash)
        .collect::<crate::domain::error::Result<std::collections::BTreeSet<_>>>()?;
    let actual = actual
        .iter()
        .map(content_hash)
        .collect::<crate::domain::error::Result<std::collections::BTreeSet<_>>>()?;
    if !expected.is_subset(&actual) {
        return Err(conflict("episode_staged_page").into());
    }
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn seal_episode_tx(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    step: &EpisodeStep,
) -> Result<()> {
    if step.fingerprint()? != step.content_hash {
        return Err(conflict("episode_output_hash").into());
    }
    let row = sqlx::query("SELECT r.prepared_hash,r.input_hash,r.sealed,i.frozen_input FROM episode_run r JOIN episode_intent i ON i.job_id=r.id WHERE r.id=$1 FOR UPDATE OF r").bind(id).fetch_optional(&mut **tx).await?.ok_or(AppError::NotFound)?;
    let input: EpisodeInputs = typed(row.try_get("frozen_input")?)?;
    if input.content_hash()? != step.input_hash
        || row.try_get::<String, _>("input_hash")? != step.input_hash
        || row.try_get::<String, _>("prepared_hash")? != step.content_hash
    {
        return Err(conflict("episode_prepared_output").into());
    }
    let mut locations = BTreeMap::<String, Uuid>::new();
    // Locations are already constrained by ancestry during staging. Verify all row content
    // including these references below before making any result publicly visible.
    let rows = sqlx::query("SELECT parent_snapshot_id AS snapshot_id,parent_run_id AS run_id FROM episode_relation WHERE run_id=$1 UNION SELECT snapshot_id,snapshot_run_id FROM episode_frontier WHERE run_id=$1 AND snapshot_run_id<>$1 UNION SELECT snapshot_id,snapshot_run_id FROM episode_expiry WHERE run_id=$1").bind(id).fetch_all(&mut **tx).await?;
    for row in rows {
        if locations
            .insert(row.try_get("snapshot_id")?, row.try_get("run_id")?)
            .is_some()
        {
            return Err(conflict("episode_parent_duplicate").into());
        }
    }
    let expected = build_rows(id, &locations, &input, step)?;
    for (table, values) in expected.tables() {
        let query =
            format!("SELECT to_jsonb(t)-'recorded_at'-'run_id' FROM {table} t WHERE run_id=$1");
        // `table` is one of OutputRows::tables()'s five static internal identifiers.
        let actual = sqlx::query_scalar::<_, serde_json::Value>(sqlx::AssertSqlSafe(query))
            .bind(id)
            .fetch_all(&mut **tx)
            .await?;
        let hashes = |v: &[serde_json::Value]| -> Result<std::collections::BTreeSet<String>> {
            Ok(v.iter()
                .map(content_hash)
                .collect::<crate::domain::error::Result<_>>()?)
        };
        if values.len() != actual.len() || hashes(values)? != hashes(&actual)? {
            return Err(conflict("episode_incomplete_output").into());
        }
    }
    if !row.try_get::<bool, _>("sealed")? {
        sqlx::query("UPDATE episode_run SET step=$2,content_hash=$3,sealed=true WHERE id=$1")
            .bind(id)
            .bind(json(step)?)
            .bind(&step.content_hash)
            .execute(&mut **tx)
            .await?;
    }
    Ok(())
}
