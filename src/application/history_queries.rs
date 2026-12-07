//! Fixed immutable prefixes; operational job progress is deliberately separate.
use super::{
    error::Result,
    history_inputs::{HistoryDaySource, conflict},
    history_runs::{HistoryChildReference, HistoryDayPlan, HistoryDayResult},
};
use crate::domain::{
    episode_contract::{EpisodeRules, digest},
    error::DomainError,
    history_rules::HistoryRules,
    outcome_access::{OutcomeTarget, OutcomeWindowRead},
    policy::content_hash,
    state_inputs::bounded_encoding,
    time::{Mode, validate_timestamp},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const HISTORY_PAGE_BYTES: usize = 128 * 1024 * 1024;
pub const HISTORY_DETAIL_BYTES: usize = 160 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryRuleHashes {
    pub history: String,
    pub episode: String,
    pub state: String,
    pub outcome: String,
}
impl HistoryRuleHashes {
    pub fn validate(&self) -> Result<()> {
        if [&self.history, &self.episode, &self.state, &self.outcome]
            .iter()
            .any(|hash| !digest(hash))
        {
            return Err(conflict("history_rule_hashes").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryViewRequest {
    pub parent_id: Uuid,
    /// None selects the currently completed prefix once; pages use its fixed context.
    pub through_day: Option<usize>,
    pub as_of: DateTime<Utc>,
}
impl HistoryViewRequest {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.as_of, "as_of")?;
        if self.parent_id.is_nil() || self.through_day.is_some_and(|day| day >= 63) {
            return Err(DomainError::invalid(
                "history_view",
                "explicit parent and day 0..62 required",
            )
            .into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryReadContext {
    pub parent_id: Uuid,
    pub through_day: usize,
    pub as_of: DateTime<Utc>,
    pub mode: Mode,
    pub input_hash: String,
    pub rule_hashes: HistoryRuleHashes,
    pub prefix_hash: String,
}
impl HistoryReadContext {
    fn validate_identity(&self) -> Result<()> {
        validate_timestamp(self.as_of, "as_of")?;
        self.rule_hashes.validate()?;
        if self.parent_id.is_nil()
            || self.through_day >= 63
            || self.mode != Mode::Exploratory
            || !digest(&self.input_hash)
        {
            return Err(conflict("history_read_context").into());
        }
        Ok(())
    }
    pub fn validate(&self) -> Result<()> {
        self.validate_identity()?;
        if !digest(&self.prefix_hash) {
            return Err(conflict("history_read_context").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryDayIndex {
    pub day_index: usize,
    pub as_of: DateTime<Utc>,
    pub source_hash: String,
    pub day_plan_hash: String,
    pub content_hash: String,
    pub states: usize,
    pub outcomes: usize,
    pub retirements: usize,
}
impl HistoryDayIndex {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.as_of, "history_day_as_of")?;
        let episode = EpisodeRules::baseline();
        if self.day_index >= 63
            || [&self.source_hash, &self.day_plan_hash, &self.content_hash]
                .iter()
                .any(|hash| !digest(hash))
            || self.states > episode.max_observations + episode.max_previous
            || self.outcomes > HistoryRules::baseline().maximum_triggers
            || self.retirements > episode.max_previous
        {
            return Err(conflict("history_day_index").into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryView {
    pub context: HistoryReadContext,
    pub build_fingerprint: String,
    pub requested_first_as_of: DateTime<Utc>,
    pub requested_last_as_of: DateTime<Utc>,
    pub expected_days: usize,
    pub partial: bool,
    pub days: Vec<HistoryDayIndex>,
    pub limitations: Vec<String>,
}
impl HistoryView {
    fn validate_shape(&self) -> Result<()> {
        bounded_encoding(self, HISTORY_PAGE_BYTES)?;
        self.context.validate_identity()?;
        validate_timestamp(self.requested_first_as_of, "history_first_as_of")?;
        validate_timestamp(self.requested_last_as_of, "history_last_as_of")?;
        if !digest(&self.build_fingerprint)
            || !(1..=63).contains(&self.expected_days)
            || self.days.len() != self.context.through_day + 1
            || self.days.len() > self.expected_days
            || self.partial != (self.days.len() < self.expected_days)
            || self.requested_first_as_of > self.requested_last_as_of
            || (self.expected_days == 1)
                != (self.requested_first_as_of == self.requested_last_as_of)
        {
            return Err(conflict("history_view_range").into());
        }
        for (index, day) in self.days.iter().enumerate() {
            day.validate()?;
            if day.day_index != index || (index > 0 && self.days[index - 1].as_of >= day.as_of) {
                return Err(conflict("history_view_days").into());
            }
        }
        let last = &self.days[self.context.through_day];
        if self.days[0].as_of != self.requested_first_as_of
            || last.as_of > self.context.as_of
            || last.as_of > self.requested_last_as_of
            || (!self.partial && last.as_of != self.requested_last_as_of)
            || (self.partial && last.as_of == self.requested_last_as_of)
        {
            return Err(conflict("history_view_clock").into());
        }
        Ok(())
    }
    /// Repository proves complete publication; this hash proves only the fixed inventory.
    pub fn fingerprint_prefix(&self) -> Result<String> {
        self.validate_shape()?;
        Ok(content_hash(&(
            "history-prefix-v1",
            self.context.parent_id,
            &self.context.input_hash,
            &self.build_fingerprint,
            &self.context.rule_hashes,
            self.requested_first_as_of,
            self.requested_last_as_of,
            self.expected_days,
            self.context.through_day,
            &self.days,
        ))?)
    }
    pub fn validate(&self) -> Result<()> {
        self.context.validate()?;
        if self.context.prefix_hash != self.fingerprint_prefix()? {
            return Err(conflict("history_prefix_hash").into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryCollection {
    Days,
    States,
    Outcomes,
}
impl HistoryCollection {
    fn maximum(self) -> usize {
        match self {
            Self::Days => 63,
            Self::States => {
                let r = EpisodeRules::baseline();
                r.max_observations + r.max_previous
            }
            Self::Outcomes => HistoryRules::baseline().maximum_triggers,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryPageRequest {
    pub context: HistoryReadContext,
    pub collection: HistoryCollection,
    pub day_index: Option<usize>,
    pub limit: usize,
    pub after: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HistoryCursor {
    context: HistoryReadContext,
    collection: HistoryCollection,
    day_index: Option<usize>,
    limit: usize,
    ordinal: usize,
}
impl HistoryPageRequest {
    pub fn validate(&self) -> Result<()> {
        self.context.validate()?;
        let day_valid = match self.collection {
            HistoryCollection::Days => self.day_index.is_none(),
            _ => self
                .day_index
                .is_some_and(|day| day <= self.context.through_day),
        };
        let limit = if self.collection == HistoryCollection::Days {
            63
        } else {
            128
        };
        if !day_valid
            || !(1..=limit).contains(&self.limit)
            || self.after.as_ref().is_some_and(|s| s.len() > 4096)
        {
            return Err(DomainError::invalid(
                "history_page",
                "bounded page with explicit collection and day required",
            )
            .into());
        }
        Ok(())
    }
    pub fn after_ordinal(&self, total: usize) -> Result<Option<usize>> {
        self.validate()?;
        if total > self.collection.maximum()
            || (self.collection == HistoryCollection::Days && total != self.context.through_day + 1)
        {
            return Err(conflict("history_page_total").into());
        }
        self.after
            .as_ref()
            .map(|text| {
                let cursor: HistoryCursor = serde_json::from_str(text)
                    .map_err(|_| DomainError::invalid("cursor", "invalid history cursor"))?;
                if cursor.context != self.context
                    || cursor.collection != self.collection
                    || cursor.day_index != self.day_index
                    || cursor.limit != self.limit
                    || cursor.ordinal >= total
                {
                    return Err(conflict("history_cursor_context").into());
                }
                Ok(cursor.ordinal)
            })
            .transpose()
    }
    pub fn next_cursor(&self, ordinal: usize) -> Result<String> {
        self.validate()?;
        if ordinal >= self.collection.maximum()
            || (self.collection == HistoryCollection::Days && ordinal > self.context.through_day)
        {
            return Err(conflict("history_cursor_ordinal").into());
        }
        let value = serde_json::to_string(&HistoryCursor {
            context: self.context.clone(),
            collection: self.collection,
            day_index: self.day_index,
            limit: self.limit,
            ordinal,
        })
        .map_err(|_| DomainError::invalid("cursor", "cannot encode history cursor"))?;
        if value.len() > 4096 {
            return Err(conflict("history_cursor_size").into());
        }
        Ok(value)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum HistoryPageItem {
    Day {
        index: HistoryDayIndex,
    },
    State {
        reference: Box<HistoryChildReference>,
    },
    Outcome {
        reference: Box<HistoryChildReference>,
        windows: Vec<OutcomeWindowRead>,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryPage {
    pub context: HistoryReadContext,
    pub collection: HistoryCollection,
    pub day_index: Option<usize>,
    pub total: usize,
    pub items: Vec<HistoryPageItem>,
    pub next_cursor: Option<String>,
}
impl HistoryPage {
    pub fn new(
        request: &HistoryPageRequest,
        total: usize,
        items: Vec<HistoryPageItem>,
    ) -> Result<Self> {
        let start = request
            .after_ordinal(total)?
            .map_or(0, |ordinal| ordinal + 1);
        let next_cursor = if total - start > request.limit {
            Some(request.next_cursor(start + request.limit - 1)?)
        } else {
            None
        };
        let page = Self {
            context: request.context.clone(),
            collection: request.collection,
            day_index: request.day_index,
            total,
            items,
            next_cursor,
        };
        page.validate(request)?;
        Ok(page)
    }
    pub fn validate(&self, request: &HistoryPageRequest) -> Result<()> {
        bounded_encoding(self, HISTORY_PAGE_BYTES)?;
        let start = request
            .after_ordinal(self.total)?
            .map_or(0, |ordinal| ordinal + 1);
        let expected_cursor = if self.total - start > request.limit {
            Some(request.next_cursor(start + request.limit - 1)?)
        } else {
            None
        };
        if self.context != request.context
            || self.collection != request.collection
            || self.day_index != request.day_index
            || self.items.len() != (self.total - start).min(request.limit)
            || self.next_cursor != expected_cursor
        {
            return Err(conflict("history_page_inventory").into());
        }
        let mut last_key = None;
        let mut last_day_as_of = None;
        for (offset, item) in self.items.iter().enumerate() {
            let key = match (self.collection, item) {
                (HistoryCollection::Days, HistoryPageItem::Day { index }) => {
                    index.validate()?;
                    if index.day_index != start + offset
                        || index.as_of > self.context.as_of
                        || last_day_as_of.is_some_and(|previous| previous >= index.as_of)
                    {
                        return Err(conflict("history_page_day").into());
                    }
                    last_day_as_of = Some(index.as_of);
                    (index.day_index, "")
                }
                (HistoryCollection::States, HistoryPageItem::State { reference }) => {
                    reference.validate(
                        "theme_states",
                        self.context.parent_id,
                        self.day_index.ok_or_else(|| conflict("history_page_day"))?,
                    )?;
                    (0, reference.episode_id.as_deref().unwrap_or_default())
                }
                (HistoryCollection::Outcomes, HistoryPageItem::Outcome { reference, windows }) => {
                    reference.validate(
                        "theme_outcomes",
                        self.context.parent_id,
                        self.day_index.ok_or_else(|| conflict("history_page_day"))?,
                    )?;
                    validate_windows(&self.context, reference, windows)?;
                    (
                        reference.trigger_day.unwrap_or_default(),
                        reference.episode_id.as_deref().unwrap_or_default(),
                    )
                }
                _ => return Err(conflict("history_page_kind").into()),
            };
            if last_key.is_some_and(|last| last >= key) {
                return Err(conflict("history_page_order").into());
            }
            last_key = Some(key);
        }
        Ok(())
    }
}
fn validate_windows(
    context: &HistoryReadContext,
    reference: &HistoryChildReference,
    windows: &[OutcomeWindowRead],
) -> Result<()> {
    if windows.len() != 4 {
        return Err(conflict("history_outcome_windows").into());
    }
    for (item, horizon) in windows.iter().zip([1, 3, 5, 10]) {
        validate_timestamp(
            item.window.clock.evaluation_as_of,
            "outcome_evaluation_as_of",
        )?;
        if item.window.clock.horizon != horizon
            || item.result_hash != reference.receipt.result_hash
            || Some(&item.plan_hash) != reference.receipt.plan_hash.as_ref()
            || item.query_as_of != context.as_of
            || item.window.clock.evaluation_as_of > context.as_of
            || item.window.clock.evaluation_as_of != windows[0].window.clock.evaluation_as_of
            || item.eligibility.len() != OutcomeTarget::ALL.len()
            || OutcomeTarget::ALL
                .iter()
                .any(|target| !item.eligibility.contains_key(target))
        {
            return Err(conflict("history_outcome_windows").into());
        }
        for at in [
            item.window.clock.planned_anchor_at,
            item.window.clock.window_end,
        ]
        .into_iter()
        .flatten()
        {
            validate_timestamp(at, "outcome_window_time")?;
        }
        for target in OutcomeTarget::ALL {
            target.measure(&item.window).validate(&item.window.clock)?;
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HistoryDayDetail {
    pub context: HistoryReadContext,
    pub source: HistoryDaySource,
    pub plan: HistoryDayPlan,
    pub result: HistoryDayResult,
}
impl HistoryDayDetail {
    pub fn validate(&self) -> Result<()> {
        self.context.validate()?;
        bounded_encoding(
            &self.source,
            HistoryRules::baseline().maximum_metadata_bytes,
        )?;
        self.plan.validate()?;
        self.result.validate()?;
        validate_timestamp(self.source.as_of, "history_source_as_of")?;
        if self.result.parent_id != self.context.parent_id
            || self.result.day_index > self.context.through_day
            || self.result.day_index != self.plan.day_index
            || self.source.as_of > self.context.as_of
            || self.source.mode != self.context.mode
            || self.source.session_date
                != self
                    .source
                    .as_of
                    .with_timezone(&chrono_tz::Asia::Shanghai)
                    .date_naive()
            || self.result.source_hash != content_hash(&self.source)?
            || self.result.day_plan_hash != self.plan.content_hash
            || self.result.episode.receipt.child_id != self.plan.episode_run_id
            || self.result.episode.receipt.result_hash != self.plan.episode_hash
            || self
                .result
                .states
                .iter()
                .map(|s| s.episode_id.as_deref())
                .ne(self
                    .plan
                    .targets
                    .targets
                    .iter()
                    .map(|t| Some(t.episode_id.as_str())))
        {
            return Err(conflict("history_day_detail").into());
        }
        Ok(())
    }
}

pub trait HistoryQueryRepository {
    fn history_view(
        &self,
        request: &HistoryViewRequest,
    ) -> impl Future<Output = Result<HistoryView>> + Send;
    fn history_page(
        &self,
        request: &HistoryPageRequest,
    ) -> impl Future<Output = Result<HistoryPage>> + Send;
    fn history_day_detail(
        &self,
        context: &HistoryReadContext,
        day: usize,
    ) -> impl Future<Output = Result<HistoryDayDetail>> + Send;
}

#[cfg(test)]
#[path = "history_query_tests.rs"]
mod tests;
