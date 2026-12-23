//! On-demand immutable fallback metadata loader for legacy `daily_brief` rows missing rotation fields.
use crate::{
    application::error::Result,
    infrastructure::store::{LegacyRotationBoardExtra, LegacyRotationExtras, PgStore},
};
use serde::Deserialize;
use sqlx::Row;
use std::collections::HashMap;
use uuid::Uuid;

impl PgStore {
    /// for immutable legacy `daily_brief` rows (`daily_brief_append_only` guarantees immutability).
    pub(super) async fn ensure_legacy_rotation_extras(&self, missing_ids: &[Uuid]) -> Result<()> {
        if missing_ids.is_empty() {
            return Ok(());
        }
        #[derive(Deserialize)]
        struct RawFallbackBoardExtra {
            board_code: String,
            #[serde(default)]
            broken_limit_up_count: Option<usize>,
            #[serde(default)]
            broken_board_rate: Option<f64>,
            #[serde(default)]
            max_streak: Option<usize>,
            #[serde(default)]
            up_count: Option<usize>,
            #[serde(default)]
            traded_members: Option<usize>,
        }

        // Fetch in bounded chunks of 30 rows to keep Postgres TOAST memory smooth.
        for chunk in missing_ids.chunks(30) {
            let rows = sqlx::query(
                "SELECT d.id,
                        (d.brief_json->'market_pulse'->>'limit_down_approx_count')::int AS limit_down_count,
                        (
                            SELECT jsonb_agg(jsonb_build_object(
                                'board_code', e->>'board_code',
                                'broken_limit_up_count', (e->'trap'->>'broken_limit_up_count')::int,
                                'broken_board_rate', (e->'trap'->>'broken_board_rate')::float8,
                                'max_streak', (e->'trap'->>'max_streak_in_board')::int,
                                'up_count', (e->>'up_count')::int,
                                'traded_members', (e->>'traded_members')::int
                            ))
                            FROM jsonb_array_elements(d.brief_json->'top_hot_concepts') e
                        ) AS fallback_board_extras
                 FROM daily_brief d
                 WHERE d.id = ANY($1)",
            )
            .bind(chunk)
            .fetch_all(&self.pool)
            .await?;

            let mut parsed_batch = Vec::with_capacity(rows.len());
            for row in rows {
                let id: Uuid = row.try_get("id")?;
                let limit_down_count = row
                    .try_get::<Option<i32>, _>("limit_down_count")?
                    .map(|v| v.max(0) as usize);
                let boards: HashMap<String, LegacyRotationBoardExtra> = row
                    .try_get::<Option<serde_json::Value>, _>("fallback_board_extras")?
                    .and_then(|v| serde_json::from_value::<Vec<RawFallbackBoardExtra>>(v).ok())
                    .unwrap_or_default()
                    .into_iter()
                    .map(|e| {
                        (
                            e.board_code,
                            LegacyRotationBoardExtra {
                                broken_limit_up_count: e.broken_limit_up_count,
                                broken_board_rate: e.broken_board_rate,
                                max_streak: e.max_streak,
                                up_count: e.up_count,
                                traded_members: e.traded_members,
                            },
                        )
                    })
                    .collect();
                parsed_batch.push((
                    id,
                    LegacyRotationExtras {
                        limit_down_count,
                        boards,
                    },
                ));
            }
            for (id, extras) in parsed_batch {
                self.legacy_rot_meta_cache.insert(id, extras);
            }
        }
        Ok(())
    }

    /// Background startup helper: pre-populate `legacy_rot_meta_cache` for the most recent `days`
    /// immutable legacy rows so even cold `rotation?days=60` queries finish in ~4ms.
    pub async fn warm_legacy_rotation_meta(&self, days: usize) -> Result<usize> {
        let cap = days.clamp(5, 250) as i64;
        let ids: Vec<Uuid> = sqlx::query_scalar(
            "WITH top_ids AS (
                SELECT DISTINCT ON (market_session_date) id, market_session_date
                FROM daily_brief
                WHERE is_trading_day = true
                ORDER BY market_session_date DESC, ingested_at DESC
                LIMIT $1
             )
             SELECT d.id
             FROM top_ids t
             JOIN daily_brief d ON d.id = t.id
             WHERE NOT (
                 (d.sentiment_summary ? 'limit_down_count')
                 AND (
                     jsonb_array_length(d.rotation_summary) = 0
                     OR (d.rotation_summary->0 ? 'broken_limit_up_count')
                 )
             )",
        )
        .bind(cap)
        .fetch_all(&self.pool)
        .await?;
        let missing: Vec<Uuid> = ids
            .into_iter()
            .filter(|id| self.legacy_rot_meta_cache.get(id).is_none())
            .collect();
        let count = missing.len();
        self.ensure_legacy_rotation_extras(&missing).await?;
        Ok(count)
    }
}
