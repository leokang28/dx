//! Regression: an empty phase-change used to skip unplanned targets permanently.
//! Real immutable children in disposable PostgreSQL; no fabricated receipts or cursors.
use super::*;
use dx::{
    application::{
        error::AppError,
        history_runs::{HistoryDayPlan, HistoryMutation, HistoryRepository},
    },
    domain::{
        history_outcome_plan::{HistoryOutcomeSelection, plan_outcome_version},
        history_request::HistoryRunRequest,
        history_state_plan::{HistoryStateCoordinate, plan_state_prefix, state_targets},
        history_work::{
            HistoryChildReceipt, HistoryChildRequest, HistoryCursor, HistoryPhase, HistoryWork,
        },
        outcome_request::OutcomeSourceRequest,
    },
};

struct Fixture {
    store: PgStore,
    request: HistoryRunRequest,
    owner: M1Lease,
    cursor: HistoryCursor,
    plan: HistoryDayPlan,
    output: EpisodeStep,
    report_id: Uuid,
}

impl Fixture {
    async fn commit(&mut self, after: HistoryCursor, mutation: HistoryMutation) {
        self.owner.job = self
            .store
            .commit_history(&self.owner, &self.cursor, &after, &mutation)
            .await
            .unwrap();
        self.cursor = after;
    }

    fn next(&self) -> HistoryCursor {
        let mut next = self.cursor.clone();
        next.micro_steps += 1;
        next
    }

    fn state_work(&self, index: usize) -> HistoryWork {
        let target = self.plan.targets.targets[index].clone();
        let snapshot = self
            .output
            .snapshots
            .iter()
            .find(|snapshot| snapshot.snapshot_id == target.snapshot_id)
            .unwrap();
        let plan = plan_state_prefix(
            &self.request,
            HistoryStateCoordinate {
                parent_id: self.owner.job.id,
                episode_id: &target.episode_id,
                day_index: 0,
            },
            &[StateSourceRequest {
                episode_run_id: self.plan.episode_run_id,
                as_of: self.request.sources[0].as_of,
                member_run_id: None,
            }],
            None,
            None,
        )
        .unwrap();
        HistoryWork::new(
            self.owner.job.id,
            0,
            HistoryChildRequest::State {
                plan: Box::new(plan),
                target,
                origin: snapshot.observation.origin.clone(),
            },
        )
        .unwrap()
    }

    async fn rejected(
        &self,
        pool: &PgPool,
        after: &HistoryCursor,
        works: Vec<HistoryWork>,
        field: &str,
    ) {
        let inventory = counts(pool, self.owner.job.id).await;
        let error = self
            .store
            .commit_history(
                &self.owner,
                &self.cursor,
                after,
                &HistoryMutation::Plan { works },
            )
            .await
            .unwrap_err();
        match error {
            AppError::Domain(error) => {
                assert_eq!(error.code, "context_conflict");
                assert_eq!(error.field, field);
            }
            other => panic!("expected context_conflict/{field}, got {other:?}"),
        }
        assert_eq!(
            self.store.history_cursor(self.owner.job.id).await.unwrap(),
            self.cursor
        );
        assert_eq!(counts(pool, self.owner.job.id).await, inventory);
        assert_eq!(
            self.store
                .m1_job(self.owner.job.id)
                .await
                .unwrap()
                .checkpoint,
            0
        );
    }
}

async fn counts(pool: &PgPool, parent: Uuid) -> (i64, i64, i64) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_work'),
                (SELECT (progress_state#>>'{cursor,micro_steps}')::bigint FROM job WHERE id=$1),
                (SELECT count(*) FROM job_unit_receipt WHERE job_id=$1 AND unit_kind='history_day')",
    )
    .bind(parent)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn fixture(pool: &PgPool) -> Fixture {
    let (store, state, mut request) = super::history_sources::fixture(pool).await;
    request.retry.lease_seconds = 300;
    let parent = store.create_history_job(&request).await.unwrap();
    let mut owner = claim_released(&store, parent.id).await;
    let frozen = store.history_input(parent.id).await.unwrap();
    let mut child_request = store
        .episode_request(state.sources[0].episode_run_id)
        .await
        .unwrap();
    child_request.intent_key = format!("history-plan-guard:{parent}:episode", parent = parent.id);
    child_request.retry = request.retry.clone();
    let work = HistoryWork::new(
        parent.id,
        0,
        HistoryChildRequest::Episode {
            request: Box::new(child_request.clone()),
            relation_hashes: frozen.days[0].relation_hashes.clone(),
        },
    )
    .unwrap();
    let initial = HistoryCursor::initial();
    let mut cursor = HistoryCursor {
        phase: HistoryPhase::States,
        micro_steps: 1,
        ..initial.clone()
    };
    owner.job = store
        .commit_history(
            &owner,
            &initial,
            &cursor,
            &HistoryMutation::Plan {
                works: vec![work.clone()],
            },
        )
        .await
        .unwrap();
    let child = store
        .create_history_episode_job(&child_request, &frozen.days[0].relation_hashes)
        .await
        .unwrap();
    let mut next = cursor.clone();
    next.micro_steps += 1;
    owner.job = store
        .commit_history(
            &owner,
            &cursor,
            &next,
            &HistoryMutation::Register {
                work_key: work.work_key.clone(),
                child_id: child.id,
            },
        )
        .await
        .unwrap();
    cursor = next;
    finish(&store, &FrozenEvidenceOnly, child.id).await;
    let output = store.episode_step(child.id).await.unwrap();
    let targets =
        state_targets(&output, frozen.days[0].observations, &request.episode_rules).unwrap();
    assert!(
        targets.targets.len() >= 2,
        "real synthetic source must expose a skipped-target interval"
    );
    let plan = HistoryDayPlan::new(0, child.id, output.content_hash.clone(), targets).unwrap();
    let mut next = cursor.clone();
    next.micro_steps += 1;
    owner.job = store
        .commit_history(
            &owner,
            &cursor,
            &next,
            &HistoryMutation::Confirm {
                work_key: work.work_key,
                receipt: HistoryChildReceipt {
                    child_id: child.id,
                    result_hash: output.content_hash.clone(),
                    snapshot_hash: None,
                    plan_hash: None,
                },
                day_plan: Some(Box::new(plan.clone())),
            },
        )
        .await
        .unwrap();
    Fixture {
        store,
        request,
        owner,
        cursor: next,
        plan,
        output,
        report_id: frozen.days[0].report_id,
    }
}

#[sqlx::test]
async fn history_state_plan_cannot_skip_targets_or_advance_before_confirmed_inventory(
    pool: PgPool,
) {
    let mut fixture = fixture(&pool).await;
    let first = fixture.state_work(0);
    let second = fixture.state_work(1);
    let mut skip_phase = fixture.next();
    skip_phase.phase = HistoryPhase::Outcomes;
    fixture
        .rejected(&pool, &skip_phase, vec![], "history_state_plan_complete")
        .await;

    let mut after_second = fixture.next();
    after_second.after_key = second.episode_id().map(str::to_owned);
    after_second.trigger_count += 1;
    fixture
        .rejected(
            &pool,
            &after_second,
            vec![second.clone()],
            "history_state_plan_page",
        )
        .await;
    fixture
        .rejected(
            &pool,
            &after_second,
            vec![first.clone()],
            "history_state_plan_page",
        )
        .await;

    let mut reverse = fixture.next();
    reverse.after_key = first.episode_id().map(str::to_owned);
    reverse.trigger_count += 2;
    fixture
        .rejected(
            &pool,
            &reverse,
            vec![second, first.clone()],
            "history_state_plan_page",
        )
        .await;

    let mut valid = fixture.next();
    valid.after_key = first.episode_id().map(str::to_owned);
    valid.trigger_count += 1;
    fixture
        .commit(valid, HistoryMutation::Plan { works: vec![first] })
        .await;
    assert_eq!(counts(&pool, fixture.owner.job.id).await, (2, 4, 0));
    let mut unconfirmed = fixture.next();
    unconfirmed.phase = HistoryPhase::Outcomes;
    unconfirmed.after_key = None;
    fixture
        .rejected(&pool, &unconfirmed, vec![], "history_state_plan_complete")
        .await;
}

#[sqlx::test]
async fn history_outcome_scan_requires_exact_due_prefix_and_confirmed_results_before_seal(
    pool: PgPool,
) {
    let mut fixture = fixture(&pool).await;
    let states: Vec<_> = (0..fixture.plan.targets.targets.len())
        .map(|i| fixture.state_work(i))
        .collect();
    assert!(states.len() <= fixture.request.rules.plan_page_size);
    let mut planned = fixture.next();
    planned.after_key = states.last().unwrap().episode_id().map(str::to_owned);
    planned.trigger_count += states.len();
    fixture
        .commit(
            planned,
            HistoryMutation::Plan {
                works: states.clone(),
            },
        )
        .await;
    let mut outcomes = Vec::new();
    for work in &states {
        let HistoryChildRequest::State { plan, target, .. } = &work.child else {
            unreachable!()
        };
        assert_eq!(target.candidate, Some(true));
        let child = fixture.store.create_state_job(&plan.request).await.unwrap();
        fixture
            .commit(
                fixture.next(),
                HistoryMutation::Register {
                    work_key: work.work_key.clone(),
                    child_id: child.id,
                },
            )
            .await;
        finish(&fixture.store, &FrozenEvidenceOnly, child.id).await;
        let output = fixture.store.state_result(child.id).await.unwrap();
        fixture
            .commit(
                fixture.next(),
                HistoryMutation::Confirm {
                    work_key: work.work_key.clone(),
                    receipt: HistoryChildReceipt {
                        child_id: child.id,
                        result_hash: output.content_hash.clone(),
                        snapshot_hash: Some(output.snapshots.last().unwrap().content_hash.clone()),
                        plan_hash: None,
                    },
                    day_plan: None,
                },
            )
            .await;
        let selected = [OutcomeSourceRequest {
            report_id: fixture.report_id,
            as_of: fixture.request.sources[0].as_of,
            episode_run_id: Some(fixture.plan.episode_run_id),
            member_run_id: None,
            state_run_id: Some(child.id),
        }];
        let plan = plan_outcome_version(
            &fixture.request,
            HistoryOutcomeSelection {
                parent_id: fixture.owner.job.id,
                trigger_day: 0,
                day_index: 0,
                episode_id: &target.episode_id,
                source_prefix: &selected,
                core_member_run_id: None,
                predecessor: None,
            },
        )
        .unwrap();
        outcomes.push(
            HistoryWork::new(
                fixture.owner.job.id,
                0,
                HistoryChildRequest::Outcome {
                    plan: Box::new(plan),
                },
            )
            .unwrap(),
        );
    }
    let mut phase = fixture.next();
    phase.phase = HistoryPhase::Outcomes;
    phase.after_key = None;
    fixture
        .commit(phase, HistoryMutation::Plan { works: vec![] })
        .await;
    let mut early_seal = fixture.next();
    early_seal.phase = HistoryPhase::Seal;
    fixture
        .rejected(&pool, &early_seal, vec![], "history_outcome_plan_complete")
        .await;

    let mut complete_scan = fixture.next();
    complete_scan.after_key = Some(format!(
        "00:{}",
        outcomes.last().unwrap().episode_id().unwrap()
    ));
    fixture
        .rejected(&pool, &complete_scan, vec![], "history_outcome_plan_page")
        .await;
    fixture
        .rejected(
            &pool,
            &complete_scan,
            vec![outcomes.last().unwrap().clone()],
            "history_outcome_plan_page",
        )
        .await;
    let mut false_end = fixture.next();
    false_end.after_key = Some(format!("00:{}", "f".repeat(64)));
    fixture
        .rejected(
            &pool,
            &false_end,
            outcomes.clone(),
            "history_outcome_plan_page",
        )
        .await;

    fixture
        .commit(complete_scan, HistoryMutation::Plan { works: outcomes })
        .await;
    let mut unconfirmed = fixture.next();
    unconfirmed.phase = HistoryPhase::Seal;
    unconfirmed.after_key = None;
    fixture
        .rejected(&pool, &unconfirmed, vec![], "history_outcome_plan_complete")
        .await;
}
