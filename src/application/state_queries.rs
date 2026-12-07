//! Historical state pages bind their cursor to one sealed run and explicit cutoff.
use super::{error::Result, state_runs::StateRun};
use crate::domain::{
    episode_contract::digest,
    error::DomainError,
    state_inputs::conflict,
    state_rules::StateRules,
    state_tracking::StateSnapshot,
    time::{Mode, validate_timestamp},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const STATE_PAGE_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatePageRequest {
    pub run_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub limit: usize,
    pub after: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StatePage {
    pub run_id: Uuid,
    pub episode_id: String,
    pub content_hash: String,
    pub as_of: DateTime<Utc>,
    pub items: Vec<StateSnapshot>,
    pub next_cursor: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StateCursor {
    run_id: Uuid,
    episode_id: String,
    content_hash: String,
    as_of: DateTime<Utc>,
    limit: usize,
    ordinal: usize,
}

impl StatePageRequest {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.as_of, "as_of")?;
        if self.run_id.is_nil()
            || !(1..=21).contains(&self.limit)
            || self.after.as_ref().is_some_and(|value| value.len() > 4096)
        {
            return Err(DomainError::invalid(
                "state_page",
                "explicit run, limit 1..21 and bounded cursor required",
            )
            .into());
        }
        Ok(())
    }

    pub(crate) fn after_ordinal(&self, run: &StateRun) -> Result<Option<usize>> {
        self.validate()?;
        if !run.sealed || run.content_hash.is_none() {
            return Err(
                DomainError::new("not_ready", "state_run", "state run is not sealed").into(),
            );
        }
        validate_timestamp(run.first_as_of, "first_as_of")?;
        validate_timestamp(run.last_as_of, "last_as_of")?;
        let rules = StateRules::registered(&run.rule_version)?;
        if self.run_id != run.id
            || self.as_of != run.last_as_of
            || run.first_as_of > run.last_as_of
            || !(1..=rules.maximum_sessions).contains(&run.snapshots)
            || run.mode != Mode::Exploratory
            || !digest(&run.episode_id)
            || !digest(&run.policy_hash)
            || !digest(&run.build_fingerprint)
            || !digest(&run.input_hash)
            || !digest(&run.frozen_input_hash)
            || !digest(&run.prepared_hash)
            || run.content_hash.as_deref() != Some(run.prepared_hash.as_str())
            || run.rule_version != rules.version
            || run.rule_hash != rules.content_hash()?
        {
            return Err(conflict("state_page_context").into());
        }
        self.after
            .as_ref()
            .map(|text| {
                let cursor: StateCursor = hex::decode(text)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .ok_or_else(|| DomainError::invalid("cursor", "invalid state cursor"))?;
                if cursor.run_id != run.id
                    || cursor.episode_id != run.episode_id
                    || Some(cursor.content_hash.as_str()) != run.content_hash.as_deref()
                    || cursor.as_of != self.as_of
                    || cursor.limit != self.limit
                    || cursor.ordinal >= run.snapshots
                {
                    return Err(conflict("state_cursor_context").into());
                }
                Ok(cursor.ordinal)
            })
            .transpose()
    }
}

impl StatePage {
    pub(crate) fn new(
        request: &StatePageRequest,
        run: StateRun,
        rows: Vec<(usize, StateSnapshot)>,
        has_more: bool,
    ) -> Result<Self> {
        let start = request
            .after_ordinal(&run)?
            .map_or(0, |ordinal| ordinal + 1);
        let remaining = run.snapshots - start;
        if rows.len() != remaining.min(request.limit)
            || has_more != (remaining > request.limit)
            || rows.iter().enumerate().any(|(i, row)| row.0 != start + i)
            || rows.windows(2).any(|pair| {
                pair[0].1.frame.as_of >= pair[1].1.frame.as_of
                    || pair[1].1.previous_hash.as_deref() != Some(pair[0].1.content_hash.as_str())
            })
        {
            return Err(conflict("state_page_order").into());
        }
        let hash = run
            .content_hash
            .ok_or_else(|| conflict("state_page_hash"))?;
        let next_cursor = if has_more {
            let ordinal = rows.last().ok_or_else(|| conflict("state_page_cursor"))?.0;
            Some(hex::encode(
                serde_json::to_vec(&StateCursor {
                    run_id: run.id,
                    episode_id: run.episode_id.clone(),
                    content_hash: hash.clone(),
                    as_of: request.as_of,
                    limit: request.limit,
                    ordinal,
                })
                .map_err(|_| DomainError::invalid("cursor", "cannot encode state cursor"))?,
            ))
        } else {
            None
        };
        Ok(Self {
            run_id: run.id,
            episode_id: run.episode_id,
            content_hash: hash,
            as_of: request.as_of,
            items: rows.into_iter().map(|(_, snapshot)| snapshot).collect(),
            next_cursor,
        })
    }
}

pub trait StateQueryRepository {
    fn state_page(
        &self,
        request: &StatePageRequest,
    ) -> impl Future<Output = Result<StatePage>> + Send;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::record::Provenance;

    fn run() -> StateRun {
        let at = "2026-11-16T07:00:00Z".parse().unwrap();
        let rules = StateRules::baseline();
        StateRun {
            id: Uuid::from_u128(1),
            episode_id: "a".repeat(64),
            mode: Mode::Exploratory,
            provenance: Provenance::Synthetic,
            first_as_of: at,
            last_as_of: at,
            policy_hash: "b".repeat(64),
            build_fingerprint: "c".repeat(64),
            rule_version: rules.version.clone(),
            rule_hash: rules.content_hash().unwrap(),
            input_hash: "d".repeat(64),
            frozen_input_hash: "e".repeat(64),
            prepared_hash: "f".repeat(64),
            sealed: true,
            content_hash: Some("f".repeat(64)),
            snapshots: 2,
            limitations: vec![],
        }
    }

    #[test]
    fn cursor_binds_every_coordinate_and_rejects_unsealed_or_wrong_cutoff() {
        let mut run = run();
        let mut request = StatePageRequest {
            run_id: run.id,
            as_of: run.last_as_of,
            limit: 1,
            after: None,
        };
        assert_eq!(request.after_ordinal(&run).unwrap(), None);
        let cursor = serde_json::json!({
            "run_id": run.id, "episode_id": run.episode_id,
            "content_hash": run.content_hash, "as_of": request.as_of,
            "limit": 1, "ordinal": 0
        });
        request.after = Some(hex::encode(serde_json::to_vec(&cursor).unwrap()));
        assert_eq!(request.after_ordinal(&run).unwrap(), Some(0));
        for (key, value) in [
            ("run_id", serde_json::json!(Uuid::from_u128(2))),
            ("episode_id", serde_json::json!("0".repeat(64))),
            ("content_hash", serde_json::json!("0".repeat(64))),
            ("as_of", serde_json::json!("2026-11-17T07:00:00Z")),
            ("limit", serde_json::json!(2)),
            ("ordinal", serde_json::json!(2)),
        ] {
            let mut changed = cursor.clone();
            changed[key] = value;
            request.after = Some(hex::encode(serde_json::to_vec(&changed).unwrap()));
            assert_eq!(
                request.after_ordinal(&run).unwrap_err().code(),
                "context_conflict"
            );
        }
        request.after = Some("invalid".into());
        assert!(request.after_ordinal(&run).is_err());
        request.after = None;
        request.as_of += chrono::Duration::seconds(1);
        assert_eq!(
            request.after_ordinal(&run).unwrap_err().code(),
            "context_conflict"
        );
        request.as_of = run.last_as_of;
        run.sealed = false;
        assert_eq!(request.after_ordinal(&run).unwrap_err().code(), "not_ready");
        for limit in [0, 22] {
            request.limit = limit;
            assert!(request.validate().is_err());
        }
    }
}
