//! Lean PostgreSQL store wrapper for DX post-close review terminal.
use crate::{
    application::error::Result,
    domain::{market_catalog::ConceptMemberInfo, policy::content_hash},
};
use chrono::{DateTime, Utc};
use sqlx::PgPool;

#[derive(Clone)]
pub struct PgStore {
    pub(crate) pool: PgPool,
}

impl PgStore {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    /// Idempotent upsert for a fine-grained CLS concept board & constituent list.
    pub async fn upsert_cls_concept_board(
        &self,
        board_code: &str,
        board_name: &str,
        is_thematic_concept: bool,
        members: &[ConceptMemberInfo],
        captured_at: DateTime<Utc>,
    ) -> Result<()> {
        let member_count = members.len() as i32;
        let core_count = members.iter().filter(|m| m.is_core).count() as i32;
        let members_json = serde_json::to_value(members).unwrap();
        let hash = content_hash(&serde_json::json!({
            "board_code": board_code,
            "board_name": board_name,
            "is_thematic_concept": is_thematic_concept,
            "members": members,
        }))?;
        sqlx::query(
            "INSERT INTO cls_concept_board (
                board_code, board_name, is_thematic_concept,
                member_count, core_count, members, content_hash, captured_at, updated_at
             ) VALUES ($1, $2, $3, $4, $5, $6, $7, $8, clock_timestamp())
             ON CONFLICT (board_code) DO UPDATE SET
                board_name = EXCLUDED.board_name,
                is_thematic_concept = EXCLUDED.is_thematic_concept,
                member_count = EXCLUDED.member_count,
                core_count = EXCLUDED.core_count,
                members = EXCLUDED.members,
                content_hash = EXCLUDED.content_hash,
                captured_at = EXCLUDED.captured_at,
                updated_at = clock_timestamp()",
        )
        .bind(board_code)
        .bind(board_name)
        .bind(is_thematic_concept)
        .bind(member_count)
        .bind(core_count)
        .bind(members_json)
        .bind(hash)
        .bind(captured_at)
        .execute(&self.pool)
        .await?;
        Ok(())
    }
}
