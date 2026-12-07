//! Explicit immutable history prefixes, read within one bounded database snapshot.
use super::{facts::PgStore, history_query_view::view};
use crate::{
    application::{
        error::{AppError, Result},
        history_queries::{HistoryView, HistoryViewRequest},
        research_inputs::{ResearchHistoryIndex, ResearchSourceRepository},
    },
    domain::{
        error::DomainError, research_candidates::ResearchCandidateDay,
        research_request::ResearchRunRequest,
    },
};
use sqlx::{Postgres, Transaction};
use std::time::Duration;

/// Kept inside the caller's transaction so the later candidate/version steps can
/// share the same connection and MVCC snapshot without nested pool acquisition.
pub(super) async fn history_views(
    tx: &mut Transaction<'_, Postgres>,
    request: &ResearchRunRequest,
) -> Result<Vec<HistoryView>> {
    let mut views = Vec::with_capacity(request.histories.len());
    for selector in &request.histories {
        views.push(
            view(
                tx,
                &HistoryViewRequest {
                    parent_id: selector.parent_id,
                    through_day: Some(selector.through_day),
                    as_of: selector.as_of,
                },
            )
            .await?,
        );
    }
    Ok(views)
}

impl ResearchSourceRepository for PgStore {
    async fn research_source_index(
        &self,
        request: &ResearchRunRequest,
    ) -> Result<crate::application::research_source_index::ResearchSourceIndex> {
        request.validate()?;
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let mut remaining = request.rules.maximum_source_bytes;
            let mut retained = request.rules.maximum_frozen_bytes;
            let result = super::research_source_index::source_index(
                &mut tx,
                request,
                &mut remaining,
                &mut retained,
            )
            .await?;
            tx.commit().await?;
            Ok(result)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }

    async fn research_capabilities(
        &self,
        request: &ResearchRunRequest,
    ) -> Result<crate::application::research_capability_sources::ResearchCapabilityInventory> {
        request.validate()?;
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let mut remaining = request.rules.maximum_source_bytes;
            let mut retained = request.rules.maximum_frozen_bytes;
            let result = super::research_capability_sources::capability_inventory(
                &mut tx,
                request,
                &mut remaining,
                &mut retained,
            )
            .await?;
            tx.commit().await?;
            Ok(result)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }

    async fn research_state_evidence(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_state_evidence::ResearchStateEvidence> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let inventory = super::research_states::inventory(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &request.rules,
                &mut remaining,
            )
            .await?;
            let evidence = super::research_state_evidence::state_evidence(
                &mut tx,
                inventory,
                day.day.as_of,
                &request.rules,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(evidence)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }

    async fn research_state_member_inputs(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_state_members::ResearchStateMemberInputs> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let evidence = super::research_states::inventory(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &request.rules,
                &mut remaining,
            )
            .await?;
            let evidence = super::research_state_members::member_inputs(
                &mut tx,
                evidence,
                &request.rules,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(evidence)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_state_episode_inputs(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_state_episodes::ResearchStateEpisodeInputs> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let evidence = super::research_states::inventory(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &request.rules,
                &mut remaining,
            )
            .await?;
            let evidence = super::research_state_episodes::episode_inputs(
                &mut tx,
                evidence,
                &request.rules,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(evidence)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_state_market_inputs(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_state_market::ResearchStateMarketInputs> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let evidence = super::research_states::inventory(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &request.rules,
                &mut remaining,
            )
            .await?;
            let evidence = super::research_state_market::market_inputs(
                &mut tx,
                evidence,
                &request.rules,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(evidence)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_state_inventory(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_states::ResearchStateInventory> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let evidence = super::research_states::inventory(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &request.rules,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(evidence)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_member_evidence(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_member_evidence::ResearchMemberEvidence> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let detail = super::history_queries::day_detail(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &mut remaining,
            )
            .await?;
            let mut retained = request.rules.maximum_frozen_bytes;
            let evidence = super::research_members::member_evidence(
                &mut tx,
                &detail.source,
                &request.rules,
                &mut remaining,
                &mut retained,
            )
            .await?;
            tx.commit().await?;
            Ok(evidence)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_member_fact_inputs(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_member_facts::ResearchMemberFactInputs> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let detail = super::history_queries::day_detail(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &mut remaining,
            )
            .await?;
            let evidence = super::research_members::member_inventory(
                &mut tx,
                &detail.source,
                &request.rules,
                &mut remaining,
            )
            .await?;
            let evidence = super::research_member_facts::member_fact_inputs(
                &mut tx,
                evidence,
                detail.source.provenance,
                &request.rules,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(evidence)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_member_market_inputs(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_member_market::ResearchMemberMarketInputs> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let detail = super::history_queries::day_detail(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &mut remaining,
            )
            .await?;
            let evidence = super::research_members::member_inventory(
                &mut tx,
                &detail.source,
                &request.rules,
                &mut remaining,
            )
            .await?;
            let evidence = super::research_member_market::member_market_inputs(
                &mut tx,
                evidence,
                &request.rules,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(evidence)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_member_inventory(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_members::ResearchMemberInventory> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let detail = super::history_queries::day_detail(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &mut remaining,
            )
            .await?;
            let evidence = super::research_members::member_inventory(
                &mut tx,
                &detail.source,
                &request.rules,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(evidence)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_link_evidence(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_links::ResearchLinkEvidence> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let detail = super::history_queries::day_detail(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &mut remaining,
            )
            .await?;
            let market = super::research_market::market_evidence(
                &mut tx,
                &detail.source,
                &request.rules,
                &mut remaining,
            )
            .await?;
            let groups = super::research_groups::group_evidence_with_links(
                &mut tx,
                &detail.source,
                &market,
                &request.rules,
                &mut remaining,
            )
            .await?;
            let news = super::research_news::news_evidence_with_links(
                &mut tx,
                &detail.source,
                &request.rules,
                &mut remaining,
            )
            .await?;
            let evidence = super::research_links::link_evidence(
                &mut tx,
                &detail.source,
                news,
                groups,
                &request.rules,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(evidence)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_group_evidence(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_groups::ResearchGroupEvidence> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let detail = super::history_queries::day_detail(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &mut remaining,
            )
            .await?;
            let market = super::research_market::market_evidence(
                &mut tx,
                &detail.source,
                &request.rules,
                &mut remaining,
            )
            .await?;
            let evidence = super::research_groups::group_evidence(
                &mut tx,
                &detail.source,
                &market,
                &request.rules,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(evidence)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_news_evidence(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_news::ResearchNewsEvidence> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let detail = super::history_queries::day_detail(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &mut remaining,
            )
            .await?;
            let evidence = super::research_news::news_evidence(
                &mut tx,
                &detail.source,
                &request.rules,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(evidence)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_market_evidence(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_market::ResearchMarketEvidence> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let detail = super::history_queries::day_detail(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &mut remaining,
            )
            .await?;
            let evidence = super::research_market::market_evidence(
                &mut tx,
                &detail.source,
                &request.rules,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(evidence)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_outcome_inventory(
        &self,
        request: &ResearchRunRequest,
    ) -> Result<crate::application::research_outcomes::ResearchOutcomeInventory> {
        request.validate()?;
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let mut remaining = request.rules.maximum_source_bytes;
            let result = super::research_outcomes::inventory(
                &mut tx,
                request,
                &views,
                &index,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(result)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_history_index(
        &self,
        request: &ResearchRunRequest,
    ) -> Result<ResearchHistoryIndex> {
        request.validate()?;
        // Includes pool acquisition, all selected prefixes, validation and release.
        tokio::time::timeout(Duration::from_secs(60), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            tx.commit().await?;
            Ok(index)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_candidate_day(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<ResearchCandidateDay> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let candidates = super::research_candidates::candidate_day(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &request.rules,
                &mut remaining,
            )
            .await?;
            tx.commit().await?;
            Ok(candidates)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
    async fn research_day_sources(
        &self,
        request: &ResearchRunRequest,
        ordinal: usize,
    ) -> Result<crate::application::research_lineage::ResearchDaySources> {
        request.validate()?;
        if ordinal >= request.rules.maximum_sessions {
            return Err(DomainError::invalid(
                "research_day_ordinal",
                "selected day ordinal is outside the registered range",
            )
            .into());
        }
        tokio::time::timeout(Duration::from_secs(120), async {
            let mut tx = self.pool.begin().await?;
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL statement_timeout='5s'")
                .execute(&mut *tx)
                .await?;
            sqlx::query("SET LOCAL lock_timeout='3s'")
                .execute(&mut *tx)
                .await?;
            let views = history_views(&mut tx, request).await?;
            let index =
                ResearchHistoryIndex::from_views(request, &views, crate::BUILD_FINGERPRINT)?;
            let day = index.days.get(ordinal).ok_or_else(|| {
                DomainError::invalid(
                    "research_day_ordinal",
                    "day was not included in the selected history prefixes",
                )
            })?;
            let mut remaining = request.rules.maximum_source_bytes;
            let candidates = super::research_candidates::candidate_day(
                &mut tx,
                &views[day.history_ordinal],
                day.day.day_index,
                &request.rules,
                &mut remaining,
            )
            .await?;
            let lineage = super::research_lineage::lineage(
                &mut tx,
                &candidates,
                &request.rules,
                &mut remaining,
            )
            .await?;
            let result = crate::application::research_lineage::ResearchDaySources {
                candidates,
                lineage,
            };
            crate::domain::state_inputs::bounded_encoding(
                &result,
                request.rules.maximum_frozen_bytes,
            )?;
            tx.commit().await?;
            Ok(result)
        })
        .await
        .unwrap_or(Err(AppError::WorkTimeout))
    }
}
