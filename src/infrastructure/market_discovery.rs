use super::facts::PgStore;
use crate::{
    application::{
        direct_inputs::DirectInputRepository,
        error::{AppError, Result},
        market_discovery::MarketRepository,
    },
    domain::{
        error::DomainError,
        market_features::*,
        market_graph::*,
        market_result::*,
        market_rules::{MAX_GRAPH_CANDIDATES, MAX_GRAPH_EDGES, MarketCapabilities},
        policy::{Frozen, content_hash},
    },
};
use sqlx::{Row, postgres::PgRow};
use uuid::Uuid;

fn json<T: serde::Serialize>(v: &T) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(v)
        .map_err(|_| DomainError::invalid("json", "cannot encode market result"))?)
}
fn decode<T: serde::de::DeserializeOwned>(v: serde_json::Value) -> Result<T> {
    Ok(serde_json::from_value(v)
        .map_err(|_| DomainError::new("invariant_violation", "market", "invalid stored content"))?)
}
fn conflict(field: &str) -> AppError {
    DomainError::new("context_conflict", field, "market identity content differs").into()
}
fn run(r: &PgRow) -> Result<MarketRun> {
    Ok(MarketRun {
        id: r.try_get("id")?,
        input_manifest_id: r.try_get("input_manifest_id")?,
        session_date: r.try_get("session_date")?,
        as_of: r.try_get("as_of")?,
        sealed: r.try_get("sealed")?,
        security_count: r.try_get::<i32, _>("expected_securities")? as usize,
        content_hash: r.try_get("content_hash")?,
    })
}

impl MarketRepository for PgStore {
    async fn seal_prepared_market(
        &self,
        id: Uuid,
        output: &MarketOutputManifest,
    ) -> Result<MarketRunResult> {
        let mut tx = self.pool.begin().await?;
        seal_market_run_tx(&mut tx, id, output).await?;
        tx.commit().await?;
        self.market_result(id).await
    }
    async fn create_market_run(&self, r: &MarketRunRequest) -> Result<MarketRun> {
        let hash = r.identity_hash()?;
        let input = self.manifest(r.input_manifest_id).await?;
        if !input.sealed || input.plan.as_of != r.as_of || input.plan.mode != r.mode {
            return Err(conflict("input"));
        }
        let mut tx = self.pool.begin().await?;
        let rules = Frozen::new(r.rules.version.clone(), r.rules.clone())?;
        let returns = Frozen::new(r.return_policy.version.clone(), r.return_policy.clone())?;
        let calendar = Frozen::new(r.calendar.version.clone(), r.calendar.clone())?;
        let count: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT m.source_key->'key'->>'code')
             FROM direct_input_member m
             JOIN direct_input_unit u ON u.id=m.unit_id
             WHERE u.manifest_id=$1 AND u.state='sealed' AND m.source_key->>'kind'='market'",
        )
        .bind(input.id)
        .fetch_one(&mut *tx)
        .await?;
        if count > 10000 {
            return Err(
                DomainError::new("capacity_exceeded", "market", "too many securities").into(),
            );
        }
        let mode_val = json(&r.mode)?;
        sqlx::query(
            "INSERT INTO market_discovery_run(
                id,intent_key,request_hash,input_manifest_id,session_date,as_of,mode,
                rule_version,rule_hash,return_version,return_hash,calendar_version,calendar_hash,
                numeric_environment,build_fingerprint,expected_securities
             ) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15,$16)
             ON CONFLICT(intent_key) DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(&r.intent_key)
        .bind(&hash)
        .bind(input.id)
        .bind(r.session_date)
        .bind(r.as_of)
        .bind(mode_val.as_str().unwrap())
        .bind(&rules.version)
        .bind(&rules.hash)
        .bind(&returns.version)
        .bind(&returns.hash)
        .bind(&calendar.version)
        .bind(&calendar.hash)
        .bind(&r.numeric_environment)
        .bind(env!("DX_BUILD_FINGERPRINT"))
        .bind(count as i32)
        .execute(&mut *tx)
        .await?;
        let row = sqlx::query("SELECT * FROM market_discovery_run WHERE intent_key=$1")
            .bind(&r.intent_key)
            .fetch_one(&mut *tx)
            .await?;
        if row.try_get::<String, _>("request_hash")? != hash {
            return Err(conflict("intent_key"));
        }
        let result = run(&row)?;
        tx.commit().await?;
        Ok(result)
    }
    async fn stage_features(&self, id: Uuid, features: &[SecurityFeature]) -> Result<()> {
        if features.is_empty() || features.len() > 128 {
            return Err(
                DomainError::invalid("features", "1..128 features per page required").into(),
            );
        }
        let mut tx = self.pool.begin().await?;
        let session: chrono::NaiveDate = sqlx::query_scalar(
            "SELECT session_date FROM market_discovery_run WHERE id=$1 AND NOT sealed FOR UPDATE",
        )
        .bind(id)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(|| conflict("sealed"))?;
        let values = features
            .iter()
            .map(|f| Ok((f, json(f)?, content_hash(f)?)))
            .collect::<Result<Vec<_>>>()?;
        for (f, v, _) in &values {
            if f.session_date != session || v.to_string().len() > 1024 * 1024 {
                return Err(conflict("feature"));
            }
        }
        let mut q = sqlx::QueryBuilder::new(
            "INSERT INTO daily_security_feature(run_id,security_id,activity_status,return_status,residual_status,current_input_unit,current_member_ordinal,content,content_hash) ",
        );
        q.push_values(&values, |mut b, (f, v, h)| {
            let reference = f.price_return.current_reference.as_ref();
            b.push_bind(id)
                .push_bind(&f.security_id)
                .push_bind(&f.activity.status)
                .push_bind(&f.price_return.status)
                .push_bind(
                    f.residuals
                        .last()
                        .map_or("not_evaluated", |p| p.status.as_str()),
                )
                .push_bind(reference.map(|r| r.input_unit_id))
                .push_bind(reference.map(|r| r.member_ordinal as i32))
                .push_bind(v)
                .push_bind(h);
        });
        q.push(" ON CONFLICT DO NOTHING")
            .build()
            .execute(&mut *tx)
            .await?;
        let codes = features
            .iter()
            .map(|f| f.security_id.clone())
            .collect::<Vec<_>>();
        let rows = sqlx::query(
            "SELECT security_id,content_hash FROM daily_security_feature WHERE run_id=$1 AND security_id=ANY($2)",
        )
        .bind(id)
        .bind(codes)
        .fetch_all(&mut *tx)
        .await?;
        let hashes = rows
            .iter()
            .map(|r| {
                Ok((
                    r.try_get::<String, _>("security_id")?,
                    r.try_get::<String, _>("content_hash")?,
                ))
            })
            .collect::<std::result::Result<std::collections::BTreeMap<_, _>, sqlx::Error>>()?;
        if values
            .iter()
            .any(|(f, _, h)| hashes.get(&f.security_id) != Some(h))
        {
            return Err(conflict("feature"));
        }
        tx.commit().await?;
        Ok(())
    }
    async fn stage_graph(&self, id: Uuid, graph: &GraphResult) -> Result<()> {
        if graph.edges.len() > MAX_GRAPH_EDGES
            || graph.groups.len() > MAX_GRAPH_CANDIDATES
            || graph
                .groups
                .iter()
                .any(|g| g.members.len() > MAX_GRAPH_CANDIDATES)
        {
            return Err(DomainError::new(
                "capacity_exceeded",
                "graph",
                "graph storage bound exceeded",
            )
            .into());
        }
        for page in graph.edges.chunks(256) {
            let mut tx = self.pool.begin().await?;
            let values = page
                .iter()
                .map(|e| Ok((e, json(e)?, content_hash(e)?)))
                .collect::<Result<Vec<_>>>()?;
            let mut q = sqlx::QueryBuilder::new(
                "INSERT INTO candidate_edge(run_id,left_security,right_security,status,content,content_hash) ",
            );
            q.push_values(&values, |mut b, (e, v, h)| {
                b.push_bind(id)
                    .push_bind(&e.left)
                    .push_bind(&e.right)
                    .push_bind(&e.status)
                    .push_bind(v)
                    .push_bind(h);
            });
            q.push(" ON CONFLICT DO NOTHING")
                .build()
                .execute(&mut *tx)
                .await?;
            let left = page.iter().map(|e| e.left.clone()).collect::<Vec<_>>();
            let right = page.iter().map(|e| e.right.clone()).collect::<Vec<_>>();
            let hashes: Vec<String> = sqlx::query_scalar(
                "SELECT e.content_hash FROM unnest($2::text[],$3::text[]) WITH ORDINALITY k(l,r,n)
                 JOIN candidate_edge e ON e.run_id=$1 AND e.left_security=k.l AND e.right_security=k.r
                 ORDER BY k.n",
            )
            .bind(id)
            .bind(left)
            .bind(right)
            .fetch_all(&mut *tx)
            .await?;
            if hashes != values.iter().map(|(_, _, h)| h.clone()).collect::<Vec<_>>() {
                return Err(conflict("edge"));
            }
            tx.commit().await?;
        }
        for g in &graph.groups {
            let mut tx = self.pool.begin().await?;
            let hash = content_hash(g)?;
            sqlx::query(
                "INSERT INTO candidate_group(run_id,id,status,expected_members,members,content,content_hash)
                 VALUES($1,$2,$3,$4,$5,$6,$7) ON CONFLICT DO NOTHING",
            )
            .bind(id)
            .bind(&g.id)
            .bind(&g.status)
            .bind(g.members.len() as i32)
            .bind(&g.members)
            .bind(json(g)?)
            .bind(&hash)
            .execute(&mut *tx)
            .await?;
            let old: String = sqlx::query_scalar(
                "SELECT content_hash FROM candidate_group WHERE run_id=$1 AND id=$2",
            )
            .bind(id)
            .bind(&g.id)
            .fetch_one(&mut *tx)
            .await?;
            if old != hash {
                return Err(conflict("group"));
            }
            tx.commit().await?;
        }
        Ok(())
    }
    async fn seal_market_run(
        &self,
        id: Uuid,
        features: &FeatureSet,
        graph: &GraphResult,
        capabilities: &MarketCapabilities,
    ) -> Result<MarketRunResult> {
        let output = MarketOutputManifest::new(features, graph, capabilities)?;
        let mut tx = self.pool.begin().await?;
        seal_market_run_tx(&mut tx, id, &output).await?;
        tx.commit().await?;
        self.market_result(id).await
    }
    async fn market_result(&self, id: Uuid) -> Result<MarketRunResult> {
        let row = sqlx::query("SELECT * FROM market_discovery_run WHERE id=$1 AND sealed")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?;
        let values: Vec<serde_json::Value> = sqlx::query_scalar(
            "SELECT content FROM daily_security_feature WHERE run_id=$1 ORDER BY security_id COLLATE \"C\"",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        let mut features: serde_json::Value = row.try_get("feature_summary")?;
        features["features"] = json(&values)?;
        let edges: Vec<serde_json::Value> = sqlx::query_scalar(
            "SELECT content FROM candidate_edge WHERE run_id=$1 ORDER BY left_security COLLATE \"C\",right_security COLLATE \"C\"",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?;
        let mut groups: Vec<CandidateGroup> = sqlx::query_scalar::<_, serde_json::Value>(
            "SELECT content FROM candidate_group WHERE run_id=$1",
        )
        .bind(id)
        .fetch_all(&self.pool)
        .await?
        .into_iter()
        .map(decode)
        .collect::<Result<_>>()?;
        groups.sort_by(|a, b| a.members.cmp(&b.members));
        let mut graph: serde_json::Value = row.try_get("graph_summary")?;
        graph["edges"] = json(&edges)?;
        graph["groups"] = json(&groups)?;
        Ok(MarketRunResult {
            run: run(&row)?,
            capabilities: decode(row.try_get("capabilities")?)?,
            features: decode(features)?,
            graph: decode(graph)?,
        })
    }
}

pub(crate) async fn seal_market_run_tx(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    id: Uuid,
    output: &MarketOutputManifest,
) -> Result<()> {
    output.validate()?;
    let row = sqlx::query("SELECT * FROM market_discovery_run WHERE id=$1 FOR UPDATE")
        .bind(id)
        .fetch_optional(&mut **tx)
        .await?
        .ok_or(AppError::NotFound)?;
    let hash = content_hash(&(
        row.try_get::<String, _>("request_hash")?,
        &output.material_hash,
    ))?;
    if row.try_get::<bool, _>("sealed")? {
        if row.try_get::<String, _>("content_hash")? != hash {
            return Err(conflict("run"));
        }
        return Ok(());
    }
    let features: Vec<String> = sqlx::query_scalar(
        "SELECT content_hash FROM daily_security_feature WHERE run_id=$1 ORDER BY security_id COLLATE \"C\"",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    let edges: Vec<String> = sqlx::query_scalar(
        "SELECT content_hash FROM candidate_edge WHERE run_id=$1 ORDER BY left_security COLLATE \"C\",right_security COLLATE \"C\"",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    let groups: Vec<String> = sqlx::query_scalar(
        "SELECT content_hash FROM candidate_group WHERE run_id=$1 ORDER BY id COLLATE \"C\"",
    )
    .bind(id)
    .fetch_all(&mut **tx)
    .await?;
    if features != output.feature_hashes
        || edges != output.edge_hashes
        || groups != output.group_hashes
    {
        return Err(conflict("market_output"));
    }
    sqlx::query(
        "UPDATE market_discovery_run
         SET edge_count=$2,group_count=$3,feature_summary=$4,graph_summary=$5,
             capabilities=$6,content_hash=$7,sealed=true
         WHERE id=$1",
    )
    .bind(id)
    .bind(edges.len() as i32)
    .bind(groups.len() as i32)
    .bind(json(&output.feature_summary)?)
    .bind(json(&output.graph_summary)?)
    .bind(json(&output.capabilities)?)
    .bind(hash)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
