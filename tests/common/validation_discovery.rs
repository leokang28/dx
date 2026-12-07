//! Consumer assertions run inside the two existing original-summary fixtures.
use super::*;
use dx::{
    application::{
        comparison_body_queries::{ComparisonSummaryView, read_comparison_summary},
        comparison_queries::{ComparisonQueryRepository, ComparisonView},
        comparison_runs::ComparisonRepository,
        error::AppError,
        validation_discovery::ValidationDiscoveryAudit,
        validation_manifest::{ValidationScenario, ValidationScenarioKind},
    },
    domain::{error::DomainError, validation_rules::ValidationRules},
};
use std::sync::atomic::{AtomicUsize, Ordering};

fn cancelled() -> AppError {
    DomainError::new("cancelled", "synthetic-validation-discovery", "cancelled").into()
}

pub(super) async fn assert_summary(
    pool: &PgPool,
    view: &ComparisonView,
    summary: &mut ComparisonSummaryView,
) {
    let single = super::comparison_body_queries::readonly(pool).await;
    let store = PgStore::new(single.clone());
    let origin = store.comparison_fixed_origin(&view.context).await.unwrap();
    let manifest = super::validation_evaluation::manifest(view, false);
    let rules = ValidationRules::baseline();
    let original_body = serde_json::to_vec(summary).unwrap();
    let calls = AtomicUsize::new(0);
    let audit =
        ValidationDiscoveryAudit::bind(&manifest, "main", &origin, summary, &rules, 0, &|| {
            calls.fetch_add(1, Ordering::SeqCst);
            Ok(())
        })
        .unwrap();
    assert_eq!(audit.original_context(), &view.context);
    assert_eq!(audit.original_publication(), &summary.index);
    assert_eq!(audit.original_counts(), &view.original.counts);
    assert!(std::ptr::eq(
        audit.original_detection(),
        summary.summary.detection()
    ));
    assert!(std::ptr::eq(
        audit.original_delay(),
        summary.summary.delay()
    ));
    assert_eq!(audit.original_detection().detectors().len(), 8);
    for detector in audit.original_detection().detectors() {
        assert_eq!(
            detector.total.all.registered,
            view.original.counts.registered
        );
        assert_eq!(detector.total.stages.len(), 4);
        assert_eq!(
            detector
                .total
                .stages
                .values()
                .map(|s| s.counts.registered)
                .sum::<usize>()
                + detector.total.outside_partitions.registered,
            detector.total.all.registered,
        );
    }
    assert_eq!(audit.original_delay().event_lead_lag(), None);
    assert_eq!(
        audit.original_delay().event_lead_lag_reason(),
        summary.summary.delay().event_lead_lag_reason()
    );
    assert!(!audit.original_detection().research_eligible());
    assert!(!audit.original_delay().research_eligible());
    let encoded = serde_json::to_vec(&audit).unwrap();
    let source_hash = audit.source_hash().to_owned();
    let content_hash = audit.content_hash().to_owned();
    let value = serde_json::to_value(&audit).unwrap();
    assert_eq!(
        value["original_detection"],
        serde_json::to_value(summary.summary.detection()).unwrap()
    );
    assert_eq!(
        value["original_delay"],
        serde_json::to_value(summary.summary.delay()).unwrap()
    );
    drop(audit);
    let final_check = calls.load(Ordering::SeqCst) - 1;
    calls.store(0, Ordering::SeqCst);
    assert_eq!(
        ValidationDiscoveryAudit::bind(&manifest, "main", &origin, summary, &rules, 0, &|| {
            if calls.fetch_add(1, Ordering::SeqCst) == final_check {
                Err(cancelled())
            } else {
                Ok(())
            }
        })
        .unwrap_err()
        .code(),
        "cancelled"
    );
    for reserved in [usize::MAX, rules.maximum_frozen_bytes] {
        assert_eq!(
            ValidationDiscoveryAudit::bind(
                &manifest,
                "main",
                &origin,
                summary,
                &rules,
                reserved,
                &|| Ok(())
            )
            .unwrap_err()
            .code(),
            "capacity_exceeded"
        );
    }
    assert!(
        ValidationDiscoveryAudit::bind(
            &manifest,
            "absent",
            &origin,
            summary,
            &rules,
            0,
            &|| Ok(())
        )
        .is_err()
    );
    let original_context = summary.context.clone();
    let original_index = summary.index.clone();
    for variant in 0..6 {
        match variant {
            0 => summary.context.read_as_of += chrono::Duration::microseconds(1),
            1 => summary.context.job_id = Uuid::nil(),
            2 => summary.context.through_units -= 1,
            3 => summary.index.available_at += chrono::Duration::microseconds(1),
            4 => summary.index.content_hash.replace_range(
                ..1,
                if original_index.content_hash.starts_with('0') {
                    "1"
                } else {
                    "0"
                },
            ),
            5 => summary.index.unit.ordinal += 1,
            _ => unreachable!(),
        }
        assert_eq!(
            ValidationDiscoveryAudit::bind(&manifest, "main", &origin, summary, &rules, 0, &|| Ok(
                ()
            ))
            .unwrap_err()
            .code(),
            "context_conflict",
            "variant {variant}"
        );
        summary.context = original_context.clone();
        summary.index = original_index.clone();
    }
    let registered = super::validation_evaluation::manifest(view, true);
    let other_mode = ValidationDiscoveryAudit::bind(
        &registered,
        "main",
        &origin,
        summary,
        &rules,
        0,
        &|| Ok(()),
    )
    .unwrap();
    assert_ne!(other_mode.source_hash(), source_hash);
    assert_eq!(
        serde_json::to_value(other_mode.original_detection()).unwrap(),
        value["original_detection"]
    );
    drop(other_mode);
    let mut sensitivity = manifest.clone();
    let mut threshold = view.configuration.score_threshold.clone();
    threshold.threshold = if threshold.normalized().unwrap().threshold == "0.1" {
        "0.2"
    } else {
        "0.1"
    }
    .into();
    sensitivity.scenarios.push(ValidationScenario {
        scenario_id: "threshold-review".into(),
        fold_id: "fold".into(),
        evaluation: ValidationScenarioKind::Threshold {
            main_scenario_id: "main".into(),
            score_threshold: threshold,
        },
    });
    let original_threshold = ValidationDiscoveryAudit::bind(
        &sensitivity,
        "threshold-review",
        &origin,
        summary,
        &rules,
        0,
        &|| Ok(()),
    )
    .unwrap();
    let sensitivity_value = serde_json::to_value(&original_threshold).unwrap();
    assert_eq!(sensitivity_value["scenario_id"], "threshold-review");
    assert_eq!(sensitivity_value["source_scenario_id"], "main");
    assert_eq!(
        sensitivity_value["original_detection"],
        value["original_detection"]
    );
    assert_ne!(original_threshold.source_hash(), source_hash);
    drop(original_threshold);
    let mut prefix_request = view.context.request().unwrap();
    prefix_request.through_units = Some(view.units.len() - 1);
    let prefix = store.comparison_view(&prefix_request).await.unwrap();
    let partial_origin = store
        .comparison_fixed_origin(&prefix.context)
        .await
        .unwrap();
    assert!(
        ValidationDiscoveryAudit::bind(
            &manifest,
            "main",
            &partial_origin,
            summary,
            &rules,
            0,
            &|| Ok(())
        )
        .is_err()
    );
    let repeated =
        ValidationDiscoveryAudit::bind(&manifest, "main", &origin, summary, &rules, 0, &|| Ok(()))
            .unwrap();
    assert_eq!(repeated.content_hash(), content_hash);
    assert_eq!(serde_json::to_vec(&repeated).unwrap(), encoded);
    assert_eq!(serde_json::to_vec(summary).unwrap(), original_body);
    drop(repeated);
    single.close().await;
    if view.original.counts.registered == 0 {
        assert_foreign_publication(pool, view, summary).await;
    }
}

async fn assert_foreign_publication(
    pool: &PgPool,
    view: &ComparisonView,
    summary: &mut ComparisonSummaryView,
) {
    let store = PgStore::new(pool.clone());
    let before = super::comparison_worker::facts(pool, view.context.job_id).await;
    let original_body = serde_json::to_vec(summary).unwrap();
    let reg = store
        .comparison_registration(view.context.job_id)
        .await
        .unwrap();
    let mut request = reg.request().clone();
    request.intent_key = "synthetic-validation-other-summary".into();
    // Reuse the same empty upstream; only a distinct real final publication is needed.
    // Isolate the fixture's nested reads from the caller's debug async stack, as in ready().
    let task_pool = pool.clone();
    let (other_view, other, origin) = tokio::spawn(async move {
        let store = PgStore::new(task_pool);
        let other_id = store.create_comparison_job(&request).await.unwrap().id;
        let (_send, stop) = watch::channel(false);
        run_m1_worker(&store, &FrozenEvidenceOnly, stop, true, Some(other_id))
            .await
            .unwrap();
        let other_view = super::comparison_body_queries::view(&store, other_id).await;
        let other = read_comparison_summary(&store, &other_view.context, &|| Ok(()))
            .await
            .unwrap();
        let origin = store
            .comparison_fixed_origin(&other_view.context)
            .await
            .unwrap();
        (other_view, other, origin)
    })
    .await
    .unwrap();
    assert_ne!(other_view.context.job_id, view.context.job_id);
    let other_encoded = serde_json::to_vec(&other).unwrap();
    let manifest = super::validation_evaluation::manifest(&other_view, false);
    let rules = ValidationRules::baseline();
    assert!(
        ValidationDiscoveryAudit::bind(&manifest, "main", &origin, &other, &rules, 0, &|| Ok(()))
            .is_ok()
    );
    let context = std::mem::replace(&mut summary.context, other.context);
    let index = std::mem::replace(&mut summary.index, other.index);
    let body = std::mem::replace(&mut summary.summary, other.summary);
    // Every public/serialized field now equals the valid B view, while A's private proof remains.
    assert_eq!(serde_json::to_vec(summary).unwrap(), other_encoded);
    let error =
        ValidationDiscoveryAudit::bind(&manifest, "main", &origin, summary, &rules, 0, &|| Ok(()))
            .unwrap_err();
    let AppError::Domain(error) = error else {
        panic!("publication identity error required");
    };
    assert_eq!(error.code, "context_conflict");
    assert_eq!(error.field, "comparison_publication");
    summary.context = context;
    summary.index = index;
    summary.summary = body;
    assert_eq!(serde_json::to_vec(summary).unwrap(), original_body);
    assert_eq!(
        super::comparison_worker::facts(pool, view.context.job_id).await,
        before
    );
}
