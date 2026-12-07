//! Pages select an immutable outcome version; a later read never matures that version.
use super::{error::Result, outcome_runs::OutcomeRun};
use crate::domain::{
    episode_contract::digest,
    error::DomainError,
    outcome_access::OutcomeWindowRead,
    outcome_plan::conflict,
    outcome_rules::OutcomeRules,
    outcome_version::OutcomeRevisionKind,
    time::{Mode, validate_timestamp},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const OUTCOME_PAGE_BYTES: usize = 128 * 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutcomePageRequest {
    pub run_id: Uuid,
    pub as_of: DateTime<Utc>,
    pub limit: usize,
    pub after: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OutcomePage {
    pub run_id: Uuid,
    pub episode_id: String,
    pub plan_hash: String,
    pub content_hash: String,
    pub as_of: DateTime<Utc>,
    pub evaluation_as_of: DateTime<Utc>,
    pub visible_from: DateTime<Utc>,
    pub items: Vec<OutcomeWindowRead>,
    pub next_cursor: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OutcomeCursor {
    run_id: Uuid,
    plan_hash: String,
    content_hash: String,
    as_of: DateTime<Utc>,
    limit: usize,
    ordinal: usize,
}

impl OutcomePageRequest {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.as_of, "as_of")?;
        if self.run_id.is_nil()
            || !(1..=4).contains(&self.limit)
            || self.after.as_ref().is_some_and(|value| value.len() > 4096)
        {
            return Err(DomainError::invalid(
                "outcome_page",
                "explicit run, limit 1..4 and bounded cursor required",
            )
            .into());
        }
        Ok(())
    }

    pub(crate) fn after_ordinal(&self, run: &OutcomeRun) -> Result<Option<usize>> {
        self.validate()?;
        if !run.sealed || run.content_hash.is_none() {
            return Err(
                DomainError::new("not_ready", "outcome_run", "outcome run is not sealed").into(),
            );
        }
        validate_timestamp(run.source_as_of, "source_as_of")?;
        validate_timestamp(run.evaluation_as_of, "evaluation_as_of")?;
        validate_timestamp(run.visible_from, "visible_from")?;
        if let Some(floor) = run.correction_floor {
            validate_timestamp(floor, "correction_floor")?;
        }
        let rules = OutcomeRules::baseline();
        if self.run_id != run.id
            || run.source_as_of > run.evaluation_as_of
            || run.visible_from != run.evaluation_as_of
            || run.correction_floor.is_some_and(|at| at > run.visible_from)
            || run.previous_run_id.is_some_and(|id| id.is_nil())
            || (run.revision_kind == OutcomeRevisionKind::Initial) != run.previous_run_id.is_none()
            || run.windows != rules.horizons.len()
            || run.mode != Mode::Exploratory
            || !digest(&run.episode_id)
            || !digest(&run.plan_hash)
            || !digest(&run.build_fingerprint)
            || !digest(&run.input_hash)
            || !digest(&run.frozen_input_hash)
            || !digest(&run.prepared_hash)
            || run.content_hash.as_deref() != Some(run.prepared_hash.as_str())
            || run.rule_version != rules.version
            || run.rule_hash != rules.content_hash()?
        {
            return Err(conflict("outcome_page_context").into());
        }
        if self.as_of < run.visible_from {
            return Err(DomainError::new(
                "version_not_visible",
                "outcome_run",
                "explicit outcome version is not visible at the requested clock",
            )
            .into());
        }
        self.after
            .as_ref()
            .map(|text| {
                let cursor: OutcomeCursor = hex::decode(text)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                    .ok_or_else(|| DomainError::invalid("cursor", "invalid outcome cursor"))?;
                if cursor.run_id != run.id
                    || cursor.plan_hash != run.plan_hash
                    || Some(cursor.content_hash.as_str()) != run.content_hash.as_deref()
                    || cursor.as_of != self.as_of
                    || cursor.limit != self.limit
                    || cursor.ordinal >= run.windows
                {
                    return Err(conflict("outcome_cursor_context").into());
                }
                Ok(cursor.ordinal)
            })
            .transpose()
    }
}

impl OutcomePage {
    pub(crate) fn new(
        request: &OutcomePageRequest,
        run: OutcomeRun,
        rows: Vec<(usize, OutcomeWindowRead)>,
        has_more: bool,
    ) -> Result<Self> {
        let start = request
            .after_ordinal(&run)?
            .map_or(0, |ordinal| ordinal + 1);
        let remaining = run.windows - start;
        let horizons = OutcomeRules::baseline().horizons;
        if rows.len() != remaining.min(request.limit)
            || has_more != (remaining > request.limit)
            || rows.iter().enumerate().any(|(index, (ordinal, item))| {
                *ordinal != start + index
                    || horizons.get(*ordinal) != Some(&item.window.clock.horizon)
                    || item.result_hash != run.prepared_hash
                    || item.plan_hash != run.plan_hash
                    || item.query_as_of != request.as_of
                    || item.window.clock.evaluation_as_of != run.evaluation_as_of
            })
        {
            return Err(conflict("outcome_page_order").into());
        }
        let hash = run
            .content_hash
            .ok_or_else(|| conflict("outcome_page_hash"))?;
        let next_cursor = if has_more {
            let ordinal = rows
                .last()
                .ok_or_else(|| conflict("outcome_page_cursor"))?
                .0;
            Some(hex::encode(
                serde_json::to_vec(&OutcomeCursor {
                    run_id: run.id,
                    plan_hash: run.plan_hash.clone(),
                    content_hash: hash.clone(),
                    as_of: request.as_of,
                    limit: request.limit,
                    ordinal,
                })
                .map_err(|_| DomainError::invalid("cursor", "cannot encode outcome cursor"))?,
            ))
        } else {
            None
        };
        Ok(Self {
            run_id: run.id,
            episode_id: run.episode_id,
            plan_hash: run.plan_hash,
            content_hash: hash,
            as_of: request.as_of,
            evaluation_as_of: run.evaluation_as_of,
            visible_from: run.visible_from,
            items: rows.into_iter().map(|(_, item)| item).collect(),
            next_cursor,
        })
    }
}

pub trait OutcomeQueryRepository {
    fn outcome_page(
        &self,
        request: &OutcomePageRequest,
    ) -> impl Future<Output = Result<OutcomePage>> + Send;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        outcome_clock::{OutcomeCensoring, OutcomeClockStatus, OutcomeWindowClock},
        outcome_measure::OutcomeMeasure,
        outcome_returns::{OutcomePathMeasures, OutcomeWindowReturns},
        record::Provenance,
    };
    use chrono::Duration;

    fn run() -> OutcomeRun {
        let at = "2026-11-16T07:00:00Z".parse().unwrap();
        let rules = OutcomeRules::baseline();
        OutcomeRun {
            id: Uuid::from_u128(1),
            plan_hash: "a".repeat(64),
            episode_id: "b".repeat(64),
            mode: Mode::Exploratory,
            provenance: Provenance::Synthetic,
            source_as_of: at,
            evaluation_as_of: at,
            visible_from: at,
            correction_floor: None,
            previous_run_id: None,
            revision_kind: OutcomeRevisionKind::Initial,
            build_fingerprint: "c".repeat(64),
            rule_version: rules.version.clone(),
            rule_hash: rules.content_hash().unwrap(),
            input_hash: "d".repeat(64),
            frozen_input_hash: "e".repeat(64),
            prepared_hash: "f".repeat(64),
            sealed: true,
            content_hash: Some("f".repeat(64)),
            windows: 4,
        }
    }
    fn request(run: &OutcomeRun) -> OutcomePageRequest {
        OutcomePageRequest {
            run_id: run.id,
            as_of: run.visible_from,
            limit: 1,
            after: None,
        }
    }
    fn pending(run: &OutcomeRun, as_of: DateTime<Utc>) -> OutcomeWindowRead {
        let clock = OutcomeWindowClock {
            horizon: 1,
            evaluation_as_of: run.evaluation_as_of,
            planned_anchor_at: Some(run.evaluation_as_of),
            window_end: Some(run.evaluation_as_of + Duration::days(1)),
            status: OutcomeClockStatus::Pending,
            censoring: OutcomeCensoring::RightCensored,
            reasons: vec!["synthetic pending window".into()],
        };
        let metric = OutcomeMeasure::missing(&clock, 0, 3, "window_not_finished");
        let path = OutcomePathMeasures {
            endpoint_return: metric.clone(),
            close_mfe: metric.clone(),
            close_mae: metric.clone(),
            close_max_drawdown: metric.clone(),
        };
        OutcomeWindowRead {
            result_hash: run.prepared_hash.clone(),
            plan_hash: run.plan_hash.clone(),
            query_as_of: as_of,
            window: OutcomeWindowReturns {
                clock,
                total_return: path.clone(),
                analysis_price: path,
                benchmark_return: metric.clone(),
                excess_return: metric,
            },
            eligibility: Default::default(),
        }
    }

    #[test]
    fn cursor_binds_version_query_clock_limit_and_position() {
        let run = run();
        let mut request = request(&run);
        let page = OutcomePage::new(
            &request,
            run.clone(),
            vec![(0, pending(&run, request.as_of))],
            true,
        )
        .unwrap();
        request.after = page.next_cursor;
        assert_eq!(request.after_ordinal(&run).unwrap(), Some(0));
        let cursor: serde_json::Value =
            serde_json::from_slice(&hex::decode(request.after.as_ref().unwrap()).unwrap()).unwrap();
        for (key, value) in [
            ("run_id", serde_json::json!(Uuid::from_u128(2))),
            ("plan_hash", serde_json::json!("0".repeat(64))),
            ("content_hash", serde_json::json!("0".repeat(64))),
            (
                "as_of",
                serde_json::json!(request.as_of + Duration::seconds(1)),
            ),
            ("limit", serde_json::json!(2)),
            ("ordinal", serde_json::json!(4)),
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
        assert_eq!(
            request.after_ordinal(&run).unwrap_err().code(),
            "invalid_schema"
        );
    }

    #[test]
    fn later_read_preserves_pending_clock_and_rejects_missing_or_reordered_rows() {
        let run = run();
        let mut request = request(&run);
        request.as_of += Duration::days(30);
        let row = pending(&run, request.as_of);
        let page = OutcomePage::new(&request, run.clone(), vec![(0, row.clone())], true).unwrap();
        assert_eq!(page.evaluation_as_of, run.evaluation_as_of);
        assert_eq!(
            page.items[0].window.clock.status,
            OutcomeClockStatus::Pending
        );
        assert!(
            page.items[0]
                .window
                .analysis_price
                .endpoint_return
                .value
                .is_none()
        );
        assert!(OutcomePage::new(&request, run.clone(), vec![], true).is_err());
        assert!(OutcomePage::new(&request, run.clone(), vec![(1, row.clone())], true).is_err());
        assert!(OutcomePage::new(&request, run.clone(), vec![(0, row)], false).is_err());
        request.as_of = run.visible_from - Duration::microseconds(1);
        assert_eq!(
            request.after_ordinal(&run).unwrap_err().code(),
            "version_not_visible"
        );
        let mut unsealed = run.clone();
        unsealed.sealed = false;
        assert_eq!(
            request.after_ordinal(&unsealed).unwrap_err().code(),
            "not_ready"
        );
        for limit in [0, 5] {
            request.limit = limit;
            assert!(request.validate().is_err());
        }
    }
}
