//! One snapshot and cumulative allowances for every explicitly selected capability day.
use super::{research_market::retain, research_sources::history_views};
use crate::{
    application::{
        error::Result,
        research_capability_sources::{
            CapabilityDayInputs, ResearchCapabilityInventory, assemble_capability_day,
        },
        research_inputs::ResearchHistoryIndex,
    },
    domain::{
        policy::content_hash, research_capabilities::derive_capabilities,
        research_request::ResearchRunRequest, state_inputs::conflict,
    },
};
use sqlx::{Postgres, Transaction};

pub(super) async fn capability_inventory(
    tx: &mut Transaction<'_, Postgres>,
    request: &ResearchRunRequest,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<ResearchCapabilityInventory> {
    capability_inventory_at_build(tx, request, crate::BUILD_FINGERPRINT, remaining, retained).await
}

pub(super) async fn capability_inventory_at_build(
    tx: &mut Transaction<'_, Postgres>,
    request: &ResearchRunRequest,
    build: &str,
    remaining: &mut usize,
    retained: &mut usize,
) -> Result<ResearchCapabilityInventory> {
    let views = history_views(tx, request).await?;
    let history = ResearchHistoryIndex::from_views(request, &views, build)?;
    retain(&history, retained)?;
    let mut days = Vec::with_capacity(history.days.len());
    for day in &history.days {
        // The growing index stays reserved across days. This scope owns transient source
        // material, bounded by the space still free beside that index, and drops it before
        // the next day. Source transfers always spend the same cumulative allowance.
        let mut working = *retained;
        let view = &views[day.history_ordinal];
        let detail =
            super::history_queries::day_detail(tx, view, day.day.day_index, remaining).await?;
        let source = &detail.source;
        retain(source, &mut working)?;
        let market =
            super::research_market::market_evidence(tx, source, &request.rules, remaining).await?;
        retain(&market, &mut working)?;
        let (groups, group_links) = super::research_groups::group_evidence_with_links(
            tx,
            source,
            &market,
            &request.rules,
            remaining,
        )
        .await?;
        retain(&groups, &mut working)?;
        retain(&group_links, &mut working)?;
        let (news, news_links) =
            super::research_news::news_evidence_with_links(tx, source, &request.rules, remaining)
                .await?;
        retain(&news, &mut working)?;
        retain(&news_links, &mut working)?;
        let links = super::research_links::link_evidence_borrowed(
            tx,
            source,
            (&news, news_links),
            (&groups, group_links),
            &request.rules,
            remaining,
        )
        .await?;
        retain(&links, &mut working)?;
        let members = super::research_members::member_evidence(
            tx,
            source,
            &request.rules,
            remaining,
            &mut working,
        )
        .await?;
        let state_inventory = super::research_states::inventory(
            tx,
            view,
            day.day.day_index,
            &request.rules,
            remaining,
        )
        .await?;
        let states = super::research_state_evidence::state_evidence_with_budget(
            tx,
            state_inventory,
            source.as_of,
            &request.rules,
            remaining,
            &mut working,
        )
        .await?;
        let assembled = assemble_capability_day(
            day.ordinal,
            CapabilityDayInputs {
                source,
                market: &market,
                news: &news,
                groups: &groups,
                links: &links,
                members: &members,
                states: &states,
            },
            &request.rules,
        )?;
        if assembled.day.source_day_hash != content_hash(source)?
            || assembled.day.as_of != day.day.as_of
        {
            return Err(conflict("research_capability_history_day").into());
        }
        // The assembled record coexists with this day's sources until this scope ends.
        retain(&assembled, &mut working)?;
        retain(&assembled, retained)?;
        days.push(assembled);
        tokio::task::yield_now().await;
    }
    let matrix = derive_capabilities(
        days.iter().map(|d| d.day.clone()).collect(),
        &request.target.response,
        &request.random_seed,
        &request.rules,
    )?;
    retain(&matrix, retained)?;
    let mut result = ResearchCapabilityInventory {
        history,
        days,
        matrix,
        content_hash: "0".repeat(64),
    };
    result.content_hash = result.fingerprint(&request.rules)?;
    Ok(result)
}
