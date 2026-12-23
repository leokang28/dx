//! Immutable `daily_brief` persistence and CLS concept catalog loader.
use crate::{
    application::error::Result,
    domain::{
        daily_brief::{DAILY_BRIEF_VERSION, DailyLinkageBrief, NormalizedBriefEnvelope},
        error::DomainError,
        market_catalog::{
            ConceptBoardDef, SectorTrack, StoredConceptMember, filter_active_members,
        },
    },
    infrastructure::{
        daily_brief::{build_rotation_summary, build_sentiment_summary},
        store::PgStore,
    },
};
use chrono::{DateTime, Utc};
use sqlx::Row;
use uuid::Uuid;

impl PgStore {
    /// Persist an immutable sealed `DailyLinkageBrief` revision into `dx_v2.daily_brief`.
    /// Honors `DX_NORMALIZED_BRIEF_STORAGE=1` to store deduplicated `boards_by_code` envelopes
    /// (RFC-0009 §3.1) while keeping `content_hash` 100% compatible with legacy readers.
    pub async fn persist_daily_brief(&self, brief: &DailyLinkageBrief) -> Result<()> {
        let normalized = self.deploy_config().storage.normalized_brief_storage;
        self.persist_daily_brief_with_mode(brief, normalized).await
    }

    pub async fn persist_daily_brief_with_mode(
        &self,
        brief: &DailyLinkageBrief,
        normalized: bool,
    ) -> Result<()> {
        let json_val = if normalized {
            serde_json::to_value(NormalizedBriefEnvelope::from_brief(brief)).unwrap()
        } else {
            serde_json::to_value(brief).unwrap()
        };
        let rotation_summary = build_rotation_summary(brief);
        let sentiment_summary = build_sentiment_summary(brief);
        let hash_prefix: String = brief.content_hash.chars().take(12).collect();
        let rev_key = format!("asof-{}-{hash_prefix}", brief.as_of.format("%Y%m%dT%H%M%S"));
        let top_concept = brief
            .top_hot_concepts
            .first()
            .or_else(|| brief.top_strong_concepts.first())
            .map(|c| c.board_name.as_str());

        sqlx::query(
            "INSERT INTO daily_brief(
                id, report_date, market_session_date, is_trading_day, as_of, as_of_shanghai,
                revision_key, brief_version, up_count, down_count, limit_up_approx_count,
                total_amount_billion_cny, equal_weight_mean_ret, top_concept, evening_news_total,
                rotation_summary, sentiment_summary, brief_json, content_hash, ingested_at
             ) VALUES(
                $1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16, $17, $18, $19, clock_timestamp()
             )
             ON CONFLICT (report_date, revision_key, brief_version) DO NOTHING",
        )
        .bind(Uuid::new_v4())
        .bind(brief.report_date)
        .bind(brief.market_session_date)
        .bind(brief.is_trading_day)
        .bind(brief.as_of)
        .bind(&brief.as_of_shanghai)
        .bind(&rev_key)
        .bind(DAILY_BRIEF_VERSION)
        .bind(brief.market_pulse.up_count as i32)
        .bind(brief.market_pulse.down_count as i32)
        .bind(brief.market_pulse.limit_up_approx_count as i32)
        .bind(brief.market_pulse.total_amount_billion_cny)
        .bind(brief.market_pulse.equal_weight_mean_ret)
        .bind(top_concept)
        .bind(brief.evening_news_total as i32)
        .bind(&rotation_summary)
        .bind(&sentiment_summary)
        .bind(&json_val)
        .bind(&brief.content_hash)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub(super) async fn load_cls_concept_boards(
        &self,
        as_of: Option<DateTime<Utc>>,
    ) -> Result<(Vec<ConceptBoardDef>, Option<DateTime<Utc>>)> {
        let cls_rows = sqlx::query(
            "SELECT board_code, board_name, members, updated_at
             FROM cls_concept_board
             WHERE is_thematic_concept AND member_count BETWEEN 3 AND 400
             ORDER BY board_code",
        )
        .fetch_all(&self.pool)
        .await?;
        let mut cls_boards = Vec::with_capacity(cls_rows.len());
        let mut concept_catalog_updated_at: Option<DateTime<Utc>> = None;
        for row in cls_rows {
            let upd: DateTime<Utc> = row.try_get("updated_at")?;
            concept_catalog_updated_at = Some(match concept_catalog_updated_at {
                Some(prev) => prev.max(upd),
                None => upd,
            });
            let stored_members: Vec<StoredConceptMember> =
                serde_json::from_value(row.try_get("members")?).map_err(|_| {
                    DomainError::new(
                        "invariant_violation",
                        "cls_concept_board",
                        "invalid stored CLS concept members JSON",
                    )
                })?;
            let effective_as_of = as_of.and_then(|ts| {
                let earliest_seen = stored_members.iter().filter_map(|m| m.first_seen_at).min();
                match earliest_seen {
                    Some(earliest) if earliest > ts => None,
                    _ => Some(ts),
                }
            });
            let members = filter_active_members(stored_members, effective_as_of);
            if members.is_empty() {
                continue;
            }
            cls_boards.push(ConceptBoardDef {
                board_code: row.try_get("board_code")?,
                board_name: row.try_get("board_name")?,
                track: SectorTrack::ClsConcept,
                members,
                official_index_code: None,
            });
        }
        Ok((cls_boards, concept_catalog_updated_at))
    }
}
