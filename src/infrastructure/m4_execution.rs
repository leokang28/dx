//! PostgreSQL persistence for Simplified M4-D Conservative Daily Execution Simulations.
use super::facts::PgStore;
use crate::{
    application::error::{AppError, Result},
    domain::{
        error::DomainError,
        m4_execution::{
            CapabilityStatus, ExecutionSimulationArtifact, SimulationRequest,
            run_execution_simulation,
        },
    },
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sqlx::{Row, postgres::PgRow};
use uuid::Uuid;

fn decode_json<T: DeserializeOwned>(value: serde_json::Value, field: &str) -> Result<T> {
    serde_json::from_value(value).map_err(|_| {
        DomainError::new(
            "invariant_violation",
            field,
            "stored M4-D JSON decode failed",
        )
        .into()
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SimulationListItem {
    pub id: Uuid,
    pub experiment_id: Option<Uuid>,
    pub intent_key: String,
    pub capability_status: CapabilityStatus,
    pub capability_gaps: Vec<String>,
    pub summary: serde_json::Value,
    pub content_hash: String,
    pub created_at: DateTime<Utc>,
}

fn decode_sim_row(row: &PgRow) -> Result<ExecutionSimulationArtifact> {
    let artifact = ExecutionSimulationArtifact {
        id: row.try_get("id")?,
        experiment_id: row.try_get("experiment_id")?,
        intent_key: row.try_get("intent_key")?,
        config: decode_json(row.try_get("config")?, "config")?,
        capability_status: CapabilityStatus::parse(
            &row.try_get::<String, _>("capability_status")?,
        )?,
        capability_gaps: decode_json(row.try_get("capability_gaps")?, "capability_gaps")?,
        equity_curve: decode_json(row.try_get("equity_curve")?, "equity_curve")?,
        trades: decode_json(row.try_get("trades")?, "trades")?,
        summary: decode_json(row.try_get("summary")?, "summary")?,
        content_hash: row.try_get("content_hash")?,
        sealed: row.try_get("sealed")?,
        created_at: row.try_get("created_at")?,
    };
    artifact.verify_hash()?;
    Ok(artifact)
}

pub trait M4ExecutionRepository {
    fn run_simulation(
        &self,
        req: &SimulationRequest,
    ) -> impl Future<Output = Result<ExecutionSimulationArtifact>> + Send;

    fn list_simulations(
        &self,
        limit: usize,
    ) -> impl Future<Output = Result<Vec<SimulationListItem>>> + Send;

    fn get_simulation(
        &self,
        id: Uuid,
    ) -> impl Future<Output = Result<ExecutionSimulationArtifact>> + Send;
}

impl M4ExecutionRepository for PgStore {
    async fn run_simulation(&self, req: &SimulationRequest) -> Result<ExecutionSimulationArtifact> {
        if let Some(existing_id) =
            sqlx::query_scalar::<_, Uuid>("SELECT id FROM execution_simulation WHERE intent_key=$1")
                .bind(&req.intent_key)
                .fetch_optional(&self.pool)
                .await?
        {
            return self.get_simulation(existing_id).await;
        }
        let now: DateTime<Utc> = sqlx::query_scalar("SELECT clock_timestamp()")
            .fetch_one(&self.pool)
            .await?;
        let artifact = run_execution_simulation(req, now)?;
        sqlx::query(
            "INSERT INTO execution_simulation(
                id, job_id, experiment_id, intent_key, config, capability_status,
                capability_gaps, equity_curve, trades, summary, content_hash, sealed, created_at
             ) VALUES($1,NULL,$2,$3,$4,$5,$6,$7,$8,$9,$10,true,$11)",
        )
        .bind(artifact.id)
        .bind(artifact.experiment_id)
        .bind(&artifact.intent_key)
        .bind(serde_json::to_value(&artifact.config).unwrap())
        .bind(artifact.capability_status.as_str())
        .bind(serde_json::to_value(&artifact.capability_gaps).unwrap())
        .bind(serde_json::to_value(&artifact.equity_curve).unwrap())
        .bind(serde_json::to_value(&artifact.trades).unwrap())
        .bind(serde_json::to_value(&artifact.summary).unwrap())
        .bind(&artifact.content_hash)
        .bind(artifact.created_at)
        .execute(&self.pool)
        .await?;
        Ok(artifact)
    }

    async fn list_simulations(&self, limit: usize) -> Result<Vec<SimulationListItem>> {
        let cap = limit.clamp(1, 200) as i64;
        let rows = sqlx::query(
            "SELECT id, experiment_id, intent_key, capability_status, capability_gaps,
                    summary, content_hash, created_at
             FROM execution_simulation
             ORDER BY created_at DESC, id
             LIMIT $1",
        )
        .bind(cap)
        .fetch_all(&self.pool)
        .await?;
        let mut items = Vec::with_capacity(rows.len());
        for row in rows {
            items.push(SimulationListItem {
                id: row.try_get("id")?,
                experiment_id: row.try_get("experiment_id")?,
                intent_key: row.try_get("intent_key")?,
                capability_status: CapabilityStatus::parse(
                    &row.try_get::<String, _>("capability_status")?,
                )?,
                capability_gaps: decode_json(row.try_get("capability_gaps")?, "capability_gaps")?,
                summary: row.try_get("summary")?,
                content_hash: row.try_get("content_hash")?,
                created_at: row.try_get("created_at")?,
            });
        }
        Ok(items)
    }

    async fn get_simulation(&self, id: Uuid) -> Result<ExecutionSimulationArtifact> {
        let row = sqlx::query("SELECT * FROM execution_simulation WHERE id=$1")
            .bind(id)
            .fetch_optional(&self.pool)
            .await?
            .ok_or(AppError::NotFound)?;
        decode_sim_row(&row)
    }
}
