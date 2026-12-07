//! Historical episode pages bind every cursor to one sealed branch and cutoff.
use super::{episode_runs::EpisodeRun, error::Result};
use crate::domain::{
    episode_contract::{
        EpisodeMatchEvidence, EpisodeSnapshot, EpisodeTransition, conflict, digest,
    },
    episode_tracking::EpisodeAbsence,
    error::DomainError,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const EPISODE_PAGE_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpisodeCollection {
    Snapshots,
    Relations,
    Absences,
    Timeline,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EpisodePageRequest {
    pub run_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub collection: EpisodeCollection,
    pub limit: usize,
    pub after: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EpisodeRelationView {
    pub child_snapshot_id: String,
    pub parent_run_id: Uuid,
    pub parent_snapshot_id: String,
    pub parent_episode_id: String,
    pub transition: EpisodeTransition,
    pub evidence: EpisodeMatchEvidence,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum EpisodeItem {
    Snapshot(Box<EpisodeSnapshot>),
    Relation(Box<EpisodeRelationView>),
    Absence(EpisodeAbsence),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EpisodePage {
    pub run_id: Uuid,
    pub chain_id: String,
    pub content_hash: String,
    pub as_of: DateTime<Utc>,
    pub collection: EpisodeCollection,
    pub items: Vec<EpisodeItem>,
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum EpisodePageKey {
    Snapshot {
        snapshot_id: String,
    },
    Relation {
        child_snapshot_id: String,
        parent_run_id: Uuid,
        parent_snapshot_id: String,
    },
    Absence {
        episode_id: String,
    },
    Timeline {
        sequence: u32,
        snapshot_id: String,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EpisodeCursor {
    run_id: Uuid,
    content_hash: String,
    chain_id: String,
    as_of: DateTime<Utc>,
    collection: EpisodeCollection,
    limit: usize,
    key: EpisodePageKey,
}

impl EpisodePageRequest {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.as_of, "as_of")?;
        if self.run_id.is_nil()
            || !(1..=128).contains(&self.limit)
            || self.after.as_ref().is_some_and(|value| value.len() > 4096)
        {
            return Err(DomainError::invalid(
                "episode_page",
                "explicit run, limit 1..128 and bounded cursor required",
            )
            .into());
        }
        Ok(())
    }

    pub(crate) fn after_key(&self, run: &EpisodeRun) -> Result<Option<EpisodePageKey>> {
        self.validate()?;
        if !run.sealed || run.content_hash.is_none() {
            return Err(
                DomainError::new("not_ready", "episode_run", "episode run is not sealed").into(),
            );
        }
        run.context.validate()?;
        if self.run_id != run.id
            || run.content_hash.as_deref() != Some(run.prepared_hash.as_str())
            || self.as_of > run.context.as_of
            || (self.collection != EpisodeCollection::Timeline && self.as_of != run.context.as_of)
        {
            return Err(conflict("episode_page_context").into());
        }
        self.after
            .as_ref()
            .map(|text| {
                let cursor: EpisodeCursor = hex::decode(text)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .ok_or_else(|| DomainError::invalid("cursor", "invalid episode cursor"))?;
                if cursor.run_id != run.id
                    || Some(cursor.content_hash.as_str()) != run.content_hash.as_deref()
                    || cursor.chain_id != run.context.chain_id
                    || cursor.as_of != self.as_of
                    || cursor.collection != self.collection
                    || cursor.limit != self.limit
                {
                    return Err(conflict("episode_cursor_context").into());
                }
                let valid_key = match (&cursor.key, self.collection) {
                    (EpisodePageKey::Snapshot { snapshot_id }, EpisodeCollection::Snapshots) => {
                        digest(snapshot_id)
                    }
                    (
                        EpisodePageKey::Relation {
                            child_snapshot_id,
                            parent_run_id,
                            parent_snapshot_id,
                        },
                        EpisodeCollection::Relations,
                    ) => {
                        digest(child_snapshot_id)
                            && !parent_run_id.is_nil()
                            && digest(parent_snapshot_id)
                    }
                    (EpisodePageKey::Absence { episode_id }, EpisodeCollection::Absences) => {
                        digest(episode_id)
                    }
                    (
                        EpisodePageKey::Timeline {
                            sequence,
                            snapshot_id,
                        },
                        EpisodeCollection::Timeline,
                    ) => *sequence <= run.context.sequence && digest(snapshot_id),
                    _ => false,
                };
                if !valid_key {
                    return Err(DomainError::invalid(
                        "cursor",
                        "episode cursor key does not match collection",
                    )
                    .into());
                }
                Ok(cursor.key)
            })
            .transpose()
    }
}

impl EpisodePage {
    pub(crate) fn new(
        request: &EpisodePageRequest,
        run: EpisodeRun,
        rows: Vec<(EpisodePageKey, EpisodeItem)>,
        has_more: bool,
    ) -> Result<Self> {
        if rows.len() > request.limit
            || (has_more && rows.is_empty())
            || rows.windows(2).any(|pair| pair[0].0 >= pair[1].0)
        {
            return Err(conflict("episode_page_order").into());
        }
        let hash = run
            .content_hash
            .ok_or_else(|| conflict("episode_page_hash"))?;
        let next_cursor = if has_more {
            let key = rows
                .last()
                .ok_or_else(|| conflict("episode_page_cursor"))?
                .0
                .clone();
            Some(hex::encode(
                serde_json::to_vec(&EpisodeCursor {
                    run_id: run.id,
                    content_hash: hash.clone(),
                    chain_id: run.context.chain_id.clone(),
                    as_of: request.as_of,
                    collection: request.collection,
                    limit: request.limit,
                    key,
                })
                .map_err(|_| DomainError::invalid("cursor", "cannot encode episode cursor"))?,
            ))
        } else {
            None
        };
        Ok(Self {
            run_id: run.id,
            chain_id: run.context.chain_id,
            content_hash: hash,
            as_of: request.as_of,
            collection: request.collection,
            items: rows.into_iter().map(|(_, item)| item).collect(),
            next_cursor,
        })
    }
}

pub trait EpisodeQueryRepository {
    fn episode_page(
        &self,
        request: &EpisodePageRequest,
    ) -> impl Future<Output = Result<EpisodePage>> + Send;
}
