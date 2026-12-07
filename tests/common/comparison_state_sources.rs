//! Complete state source material from explicitly synthetic M0-M4 products in real PostgreSQL.
use super::{
    comparison_link_sources::register,
    comparison_samples::request,
    research_registration::old_products,
    research_sources::{drive_to, setup, view},
    *,
};
use dx::{
    application::{
        comparison_state_features::ComparisonStateFeatures,
        comparison_state_sources::{ComparisonStateDay, ComparisonStateRepository},
        research_inputs::ResearchSourceRepository,
        research_queries::{ResearchQueryRepository, ResearchView},
        research_runs::ResearchRepository,
    },
    domain::{
        comparison_features::ComparisonFeatureValue,
        research_capabilities::{ResearchCapabilityEvidence, ResearchFeatureFamily},
        state_features::MetricStatus,
        state_rules::StateMetric,
    },
};

fn features_for_run(day: &ComparisonStateDay, id: Uuid) -> ComparisonStateFeatures {
    day.candidates()
        .iter()
        .find_map(|c| {
            let features = day.features(&c.sample_id).unwrap();
            features
                .selected
                .as_ref()
                .is_some_and(|s| s.run_id == id)
                .then_some(features)
        })
        .expect("the selected original candidate must retain its state")
}

fn field_contract(day: &ComparisonStateDay) {
    assert_eq!(day.schema().definitions().len(), 14);
    assert_eq!(
        day.proofs().len(),
        day.material().inputs.inventory.runs.len()
    );
    assert_eq!(day.member_proofs().len(), day.material().members.len());
    assert_eq!(day.sources().len(), day.proofs().len());
    assert!(day.features("not_an_original_sample").is_err());
    let available = matches!(
        day.evidence().capability,
        ResearchCapabilityEvidence::Available { .. }
    );
    for candidate in day.candidates() {
        let fields = day.features(&candidate.sample_id).unwrap();
        assert_eq!(fields.cells.len(), 14);
        assert_eq!(
            fields.candidate_hash,
            content_hash(&candidate.snapshot).unwrap()
        );
        assert_eq!(
            content_hash(&day.feature_input(&candidate.sample_id).unwrap().cells).unwrap(),
            content_hash(&fields.cells).unwrap()
        );
        assert_eq!(
            fields.content_hash,
            day.features(&candidate.sample_id).unwrap().content_hash
        );
        let Some(audit) = &fields.selected else {
            assert!(fields.cells.iter().all(|c| matches!(
                c.value,
                ComparisonFeatureValue::Missing { .. }
            ) && c.coverage.expected.is_none()
                && c.sources.is_empty()));
            continue;
        };
        let run = day
            .material()
            .inputs
            .inventory
            .runs
            .iter()
            .find(|r| r.id == audit.run_id)
            .unwrap();
        assert!(
            day.material()
                .inputs
                .inventory
                .selected
                .iter()
                .any(|s| s.receipt.child_id == run.id)
        );
        assert_eq!(
            audit.snapshot.content_hash,
            run.result.snapshots.last().unwrap().content_hash
        );
        assert_eq!(audit.snapshot.frame.as_of, candidate.snapshot.context.as_of);
        assert_eq!(audit.original_run_hash, content_hash(run).unwrap());
        assert_eq!(audit.original_build, run.input.build_fingerprint);
        assert_eq!(audit.original_rule_version, run.request.rules.version);
        let original = day
            .evidence()
            .runs
            .iter()
            .find(|r| r.run_id == run.id)
            .unwrap();
        assert_eq!(
            content_hash(&audit.qualification).unwrap(),
            content_hash(original).unwrap()
        );
        for (cell, metric) in fields.cells[..4].iter().zip([
            StateMetric::Breadth,
            StateMetric::AbnormalReturn,
            StateMetric::Activity,
            StateMetric::PriceExtension,
        ]) {
            let measure = &audit.snapshot.frame.metrics[&metric];
            assert_eq!(cell.coverage.covered, measure.sample_count);
            assert_eq!(cell.coverage.expected, Some(measure.denominator));
            if available
                && original.qualified_metrics.contains(&metric)
                && measure.status == MetricStatus::Observed
            {
                assert_eq!(
                    cell.value,
                    ComparisonFeatureValue::Observed {
                        value: measure.value.clone().unwrap()
                    }
                );
            } else {
                assert!(matches!(cell.value, ComparisonFeatureValue::Missing { .. }));
            }
        }
        for cell in &fields.cells[4..] {
            assert_eq!(cell.coverage.expected, Some(original.frozen_denominator));
            assert_eq!(
                cell.coverage.covered,
                original.independent_members_at_freeze
            );
            if !available || !original.state_label_qualified {
                assert!(matches!(cell.value, ComparisonFeatureValue::Missing { .. }));
            }
        }
        let reference = &day.sources()[&day.source_by_run()[&run.id]];
        assert_eq!(reference.content_hash, audit.material_hash);
        assert_eq!(reference.root_hash, audit.result_hash);
        assert_eq!(reference.source_as_of, audit.snapshot.frame.as_of);
        assert!(reference.received_at >= audit.latest_supplied_receipt.unwrap());
        for id in run
            .request
            .sources
            .iter()
            .filter_map(|s| s.member_run_id)
            .chain(run.request.prior_member_run_id)
        {
            let mut cursor = Some(id);
            while let Some(member_id) = cursor {
                let member = &day.material().members[&member_id];
                let fact = day
                    .material()
                    .member_facts
                    .iter()
                    .find(|f| f.evidence.id == member.run.evidence_run_id)
                    .unwrap();
                for report_id in [
                    member.run.freeze_report_id,
                    member.run.evaluation_report_id,
                    fact.report.id,
                ] {
                    let receipt = day
                        .material()
                        .member_receipts
                        .iter()
                        .find(|r| r.report_id == report_id)
                        .unwrap();
                    assert!(reference.received_at >= receipt.latest_received_at);
                }
                cursor = member.run.previous_member_run_id;
            }
        }
    }
}

async fn two_days(pool: &PgPool) -> (PgStore, ResearchView) {
    let pool = pool.clone();
    let (store, req) = tokio::spawn(async move {
        let (store, history, parent) = setup(&pool).await;
        drive_to(&store, parent, 2).await;
        let req =
            super::research_sources::request(&[
                view(&store, parent, 1, history.sources[1].as_of).await
            ]);
        (store, req)
    })
    .await
    .unwrap();
    let original = register(&store, &req).await;
    (store, original)
}

async fn contract(store: &PgStore, view: &ResearchView, day: &ComparisonStateDay) {
    field_contract(day);
    let registration = store
        .research_registration(view.context.job_id)
        .await
        .unwrap();
    let source = &registration.prepared.source;
    let ordinal = day.ordinal();
    assert_eq!(day.original(), &view.context);
    assert_eq!(
        day.candidate_day_hash(),
        source.candidates[ordinal].original_content_hash
    );
    assert_eq!(
        day.candidates().len(),
        source.candidates[ordinal].samples.len()
    );
    assert_eq!(
        day.evidence().content_hash,
        source.capabilities.days[ordinal].evidence_hashes[&ResearchFeatureFamily::States]
    );
    assert_eq!(
        day.evidence().state_input_hash,
        day.material().inputs.content_hash
    );
    assert_eq!(
        day.material().members.len(),
        day.material().inputs.proofs.len()
    );
    for candidate in day.candidates() {
        let actual = source
            .lineage
            .snapshots
            .iter()
            .find(|s| s.snapshot_id == candidate.snapshot_id)
            .unwrap();
        assert_eq!(
            content_hash(&candidate.snapshot).unwrap(),
            content_hash(actual).unwrap()
        );
        assert_eq!(candidate.snapshot.context.as_of, day.context().trigger_at);
    }
    for member in day.material().members.values() {
        if let Some(parent) = member.run.previous_member_run_id {
            assert!(day.material().members.contains_key(&parent));
        }
        for id in [member.run.freeze_report_id, member.run.evaluation_report_id] {
            assert!(
                day.material()
                    .member_receipts
                    .iter()
                    .any(|r| r.report_id == id)
            );
        }
    }
    for run in &day.material().inputs.inventory.runs {
        if let Some(previous) = &run.request.previous {
            assert!(
                day.material()
                    .inputs
                    .inventory
                    .runs
                    .iter()
                    .any(|r| r.id == previous.run_id)
            );
        }
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_state_sources_complete_windows_original_frames_and_readonly_repeat(
    pool: PgPool,
) {
    let (store, original) = two_days(&pool).await;
    let req = request(&original);
    let before = old_products(&pool).await;
    let single = sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(std::time::Duration::from_secs(3))
        .connect_with(
            (*pool.connect_options())
                .clone()
                .options([("default_transaction_read_only", "on")]),
        )
        .await
        .unwrap();
    let reader = PgStore::new(single.clone());
    let first = reader.comparison_state_day(&req, 0).await.unwrap();
    let last = reader.comparison_state_day(&req, 1).await.unwrap();
    contract(&reader, &original, &first).await;
    contract(&reader, &original, &last).await;
    assert!(
        last.material().inputs.inventory.selected_snapshots
            > last.material().inputs.inventory.selected.len()
    );
    assert!(last.material().members.is_empty() && last.material().member_receipts.is_empty());
    assert!(!last.material().reports.is_empty() && !last.material().episodes.is_empty());
    let (old, newer) = first
        .material()
        .inputs
        .inventory
        .runs
        .iter()
        .filter(|old| {
            // The complete state inventory also retains episodes absent from today's
            // candidates. Pick an actual candidate on both days for field assertions.
            first
                .candidates()
                .iter()
                .any(|c| c.snapshot.episode_id == old.request.episode_id)
                && last
                    .candidates()
                    .iter()
                    .any(|c| c.snapshot.episode_id == old.request.episode_id)
        })
        .find_map(|old| {
            last.material()
                .inputs
                .inventory
                .runs
                .iter()
                .find(|new| {
                    new.request.episode_id == old.request.episode_id
                        && new.result.snapshots.len() == 2
                })
                .map(|new| (old, new))
        })
        .unwrap();
    assert_ne!(
        old.result.snapshots[0].content_hash,
        newer.result.snapshots[0].content_hash
    );
    assert_eq!(
        features_for_run(&first, old.id)
            .selected
            .unwrap()
            .snapshot
            .content_hash,
        old.result.snapshots[0].content_hash
    );
    assert_eq!(
        features_for_run(&last, newer.id)
            .selected
            .unwrap()
            .snapshot
            .content_hash,
        newer.result.snapshots[1].content_hash
    );
    assert_eq!(
        first
            .material()
            .inputs
            .inventory
            .selected
            .iter()
            .find(|r| r.receipt.child_id == old.id)
            .unwrap()
            .receipt
            .snapshot_hash
            .as_deref(),
        Some(old.result.snapshots.last().unwrap().content_hash.as_str())
    );
    for receipt in &last.evidence().receipts {
        let latest: chrono::DateTime<chrono::Utc> = sqlx::query_scalar(
            "SELECT max((metadata->>'first_read_at')::timestamptz) FROM direct_input_unit WHERE manifest_id=$1")
            .bind(receipt.manifest_id).fetch_one(&pool).await.unwrap();
        assert_eq!(receipt.latest_received_at, latest);
    }
    sqlx::query("DROP TABLE stock_daily,news_article")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        first.content_hash(),
        reader
            .comparison_state_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    assert_eq!(
        last.content_hash(),
        reader
            .comparison_state_day(&req, 1)
            .await
            .unwrap()
            .content_hash()
    );
    assert_eq!(before, old_products(&pool).await);
    assert!(reader.comparison_state_day(&req, 2).await.is_err());
    assert_eq!(
        store.research_fixed_view(&original.context).await.unwrap(),
        original
    );
    single.close().await;
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_state_sources_historical_members_remain_when_current_optional_family_is_missing(
    pool: PgPool,
) {
    let (store, source) = super::research_state_market::with_prior(&pool, false).await;
    let old = store.research_state_evidence(&source, 0).await.unwrap();
    let current = store.research_member_inventory(&source, 0).await.unwrap();
    assert!(current.selected_runs.is_empty());
    let original = register(&store, &source).await;
    let day = store
        .comparison_state_day(&request(&original), 0)
        .await
        .unwrap();
    contract(&store, &original, &day).await;
    assert_eq!(day.evidence().content_hash, old.content_hash);
    assert!(!day.material().members.is_empty());
    assert!(!day.material().member_facts.is_empty());
    assert_eq!(day.evidence().counts.frozen_member_records, 1);
    assert!(day.evidence().counts.qualified_metric_cells > 0);
    assert_eq!(day.evidence().counts.qualified_state_labels, 0);
    assert!(matches!(
        day.evidence().capability,
        ResearchCapabilityEvidence::Available { .. }
    ));
    let run = day
        .evidence()
        .runs
        .iter()
        .find(|r| r.frozen_denominator == 1)
        .unwrap();
    let fields = features_for_run(&day, run.run_id);
    assert!(
        fields.cells[..4]
            .iter()
            .any(|c| matches!(c.value, ComparisonFeatureValue::Observed { .. }))
    );
    assert!(
        fields.cells[4..]
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
    );
    let before = old_products(&pool).await;
    assert_eq!(
        day.content_hash(),
        store
            .comparison_state_day(&request(&original), 0)
            .await
            .unwrap()
            .content_hash()
    );
    assert_eq!(before, old_products(&pool).await);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_state_sources_complete_independent_pool_retains_original_label_and_all_material(
    pool: PgPool,
) {
    let (store, source) = tokio::spawn(async move {
        super::research_member_response::state_independent_label_fixture(&pool).await
    })
    .await
    .unwrap();
    let old = store.research_state_evidence(&source, 0).await.unwrap();
    let original = register(&store, &source).await;
    let day = store
        .comparison_state_day(&request(&original), 0)
        .await
        .unwrap();
    contract(&store, &original, &day).await;
    assert_eq!(day.evidence().content_hash, old.content_hash);
    assert_eq!(day.evidence().counts.qualified_state_labels, 1);
    let proof = day
        .evidence()
        .runs
        .iter()
        .find(|r| r.frozen_denominator == 4)
        .unwrap();
    assert!(proof.fixed_pool_qualified && proof.state_label_qualified);
    assert_eq!(proof.independent_members_at_freeze, 4);
    let fields = features_for_run(&day, proof.run_id);
    assert!(
        fields.cells[..4]
            .iter()
            .any(|c| matches!(c.value, ComparisonFeatureValue::Observed { .. }))
    );
    for cell in &fields.cells[4..] {
        assert_eq!(
            cell.value,
            ComparisonFeatureValue::Observed {
                value: if cell.key == "state_is_emerging" {
                    "1"
                } else {
                    "0"
                }
                .into(),
            }
        );
        assert_eq!(cell.coverage.expected, Some(4));
    }
    assert_eq!(day.material().inputs.inventory.selected_pool_rows, 4);
    assert!(!day.material().member_reports.is_empty());
    assert!(!day.material().member_facts.is_empty());
    assert_eq!(
        day.content_hash(),
        store
            .comparison_state_day(&request(&original), 0)
            .await
            .unwrap()
            .content_hash()
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_state_sources_bootstrap_pool_remains_unknown_without_shrinking_denominator(
    pool: PgPool,
) {
    let (store, source) = tokio::spawn(async move {
        super::research_member_response::state_bootstrap_fixture(&pool, false).await
    })
    .await
    .unwrap();
    let original = register(&store, &source).await;
    let day = store
        .comparison_state_day(&request(&original), 0)
        .await
        .unwrap();
    contract(&store, &original, &day).await;
    let window = day
        .material()
        .inputs
        .windows
        .iter()
        .find(|w| w.frozen.members.len() == 4)
        .unwrap();
    assert!(window.frozen.members.iter().all(|m| !m.independence_proven));
    let fields = features_for_run(&day, window.state_run_id);
    assert!(
        fields
            .cells
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
    );
    assert!(
        fields.cells[4..]
            .iter()
            .all(|c| c.coverage.expected == Some(4))
    );
    assert_eq!(day.evidence().counts.qualified_metric_cells, 0);
    assert_eq!(day.evidence().counts.qualified_state_labels, 0);
    assert!(matches!(
        day.evidence().capability,
        ResearchCapabilityEvidence::Missing { .. }
    ));
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_state_sources_expired_independence_keeps_original_zero_and_later_unknown(
    pool: PgPool,
) {
    let copy = pool.clone();
    let (store, source) = tokio::spawn(async move {
        super::research_member_response::state_response_window_fixture(&copy, true, true).await
    })
    .await
    .unwrap();
    let original = register(&store, &source).await;
    let before = old_products(&pool).await;
    let req = request(&original);
    let first = store.comparison_state_day(&req, 0).await.unwrap();
    let last = store.comparison_state_day(&req, 1).await.unwrap();
    contract(&store, &original, &first).await;
    contract(&store, &original, &last).await;
    let first_run = first
        .evidence()
        .runs
        .iter()
        .find(|r| r.frozen_denominator == 4)
        .unwrap();
    assert!(first_run.fixed_pool_qualified);
    let early = features_for_run(&first, first_run.run_id);
    // All four prescribed original residuals are negative: complete breadth is a real zero.
    let breadth = early
        .cells
        .iter()
        .find(|c| c.key == "state_frozen_breadth")
        .unwrap();
    assert_eq!(
        breadth.value,
        ComparisonFeatureValue::Observed { value: "0".into() }
    );
    assert_eq!(breadth.coverage.covered, 4);
    assert_eq!(breadth.coverage.expected, Some(4));
    let last_run = last
        .evidence()
        .runs
        .iter()
        .find(|r| r.frozen_denominator == 4)
        .unwrap();
    assert_eq!(last_run.independent_members_at_freeze, 4);
    assert!(!last_run.fixed_pool_qualified && !last_run.state_label_qualified);
    let later = features_for_run(&last, last_run.run_id);
    assert!(
        later
            .cells
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
    );
    assert!(
        later.cells[4..]
            .iter()
            .all(|c| c.coverage.expected == Some(4))
    );
    assert_eq!(
        first.content_hash(),
        store
            .comparison_state_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    assert_eq!(
        last.content_hash(),
        store
            .comparison_state_day(&req, 1)
            .await
            .unwrap()
            .content_hash()
    );
    assert_eq!(before, old_products(&pool).await);
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_state_sources_current_core_never_backfills_original_empty_pool(pool: PgPool) {
    let (store, source) = tokio::spawn(async move {
        super::research_members::fixture(
            &pool,
            super::research_members::Selection::MissingSecurity,
            false,
        )
        .await
    })
    .await
    .unwrap();
    let original = register(&store, &source).await;
    let day = store
        .comparison_state_day(&request(&original), 0)
        .await
        .unwrap();
    contract(&store, &original, &day).await;
    let window = day
        .material()
        .inputs
        .windows
        .iter()
        .find(|w| !w.days[0].members.is_empty())
        .unwrap();
    assert!(window.frozen.members.is_empty());
    assert!(window.days[0].members[0].independence_proven);
    let fields = features_for_run(&day, window.state_run_id);
    assert!(
        fields
            .cells
            .iter()
            .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
    );
    assert!(
        fields.cells[4..]
            .iter()
            .all(|c| c.coverage.expected == Some(0))
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_state_sources_reject_physical_earlier_frames_and_missing_rows(pool: PgPool) {
    let (store, original) = two_days(&pool).await;
    let req = request(&original);
    let day = store.comparison_state_day(&req, 1).await.unwrap();
    let run = day
        .material()
        .inputs
        .inventory
        .runs
        .iter()
        .find(|r| r.result.snapshots.len() == 2)
        .unwrap();
    let state: String = sqlx::query_scalar(
        "SELECT state_status FROM theme_state_snapshot WHERE run_id=$1 AND ordinal=0",
    )
    .bind(run.id)
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query("ALTER TABLE theme_state_snapshot DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE theme_state_snapshot SET state_status='supported' WHERE run_id=$1 AND ordinal=0",
    )
    .bind(run.id)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        store
            .comparison_state_day(&req, 1)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE theme_state_snapshot SET state_status=$2 WHERE run_id=$1 AND ordinal=0")
        .bind(run.id)
        .bind(state)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        day.content_hash(),
        store
            .comparison_state_day(&req, 1)
            .await
            .unwrap()
            .content_hash()
    );
    sqlx::query("DELETE FROM theme_state_snapshot WHERE run_id=$1 AND ordinal=0")
        .bind(run.id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        store
            .comparison_state_day(&req, 1)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn comparison_state_sources_reject_member_local_rehash_and_member_report_receipt_changes(
    pool: PgPool,
) {
    let (store, source) = super::research_state_market::with_prior(&pool, false).await;
    let original = register(&store, &source).await;
    let req = request(&original);
    let day = store.comparison_state_day(&req, 0).await.unwrap();
    let member = day.material().members.values().next().unwrap();
    let row = &member.rows.members[0];
    let mut changed = row.clone();
    changed.confirmations.clear();
    sqlx::query("ALTER TABLE theme_member_result DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE theme_member_result SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(member.run.id).bind(&row.security_id).bind(serde_json::to_value(&changed).unwrap())
        .bind(content_hash(&changed).unwrap()).execute(&pool).await.unwrap();
    assert_eq!(
        store
            .comparison_state_day(&req, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
    sqlx::query("UPDATE theme_member_result SET content=$3,content_hash=$4 WHERE run_id=$1 AND security_id=$2")
        .bind(member.run.id).bind(&row.security_id).bind(serde_json::to_value(row).unwrap())
        .bind(content_hash(row).unwrap()).execute(&pool).await.unwrap();
    assert_eq!(
        day.content_hash(),
        store
            .comparison_state_day(&req, 0)
            .await
            .unwrap()
            .content_hash()
    );
    sqlx::query("ALTER TABLE direct_input_unit DISABLE TRIGGER USER")
        .execute(&pool)
        .await
        .unwrap();
    sqlx::query("UPDATE direct_input_unit SET metadata=jsonb_set(metadata,'{first_read_at}',to_jsonb(((metadata->>'first_read_at')::timestamptz+interval '1 hour')::text)) WHERE manifest_id=$1")
        .bind(day.material().member_receipts[0].manifest_id).execute(&pool).await.unwrap();
    assert_eq!(
        store
            .comparison_state_day(&req, 0)
            .await
            .unwrap_err()
            .code(),
        "context_conflict"
    );
}

pub(super) async fn assert_empty(store: &PgStore, original: &ResearchView) {
    let day = store
        .comparison_state_day(&request(original), 0)
        .await
        .unwrap();
    contract(store, original, &day).await;
    assert!(day.candidates().is_empty() && day.material().inputs.inventory.runs.is_empty());
    assert!(day.material().reports.is_empty() && day.material().members.is_empty());
    assert_eq!(
        day.content_hash(),
        store
            .comparison_state_day(&request(original), 0)
            .await
            .unwrap()
            .content_hash()
    );
}

pub(super) async fn assert_long_window(store: &PgStore, original: &ResearchView) {
    let req = request(original);
    let day = store.comparison_state_day(&req, 21).await.unwrap();
    contract(store, original, &day).await;
    assert_eq!(day.material().reports.len(), 22);
    let inventory = &day.material().inputs.inventory;
    assert!(inventory.closure_snapshots > inventory.selected_snapshots);
    let successor = inventory
        .runs
        .iter()
        .find(|r| r.request.previous.is_some())
        .unwrap();
    let predecessor = inventory
        .runs
        .iter()
        .find(|r| r.id == successor.request.previous.as_ref().unwrap().run_id)
        .unwrap();
    assert_eq!(successor.result.snapshots.len(), 1);
    assert_eq!(predecessor.result.snapshots.len(), 21);
    assert_eq!(
        day.content_hash(),
        store
            .comparison_state_day(&req, 21)
            .await
            .unwrap()
            .content_hash()
    );
}
