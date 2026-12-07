//! Synthetic declaration/body pairs exercise scope rules without rebuilding SQL upstreams.
use super::*;
use crate::{
    application::validation_manifest::tests::fixture,
    domain::{
        research_request::{ResearchComparison, ResearchTrack},
        validation_scope::ValidationComponent,
    },
};
use chrono::{Duration, Utc};
use serde_json::json;

fn actual(
    manifest: &ValidationManifest,
    id: &str,
) -> (
    ResearchRunRequest,
    ValidationComparisonTemplate,
    ComparisonReadContext,
) {
    let s = manifest
        .scenarios
        .iter()
        .find(|s| s.scenario_id == id)
        .unwrap();
    let source = match &s.evaluation {
        ValidationScenarioKind::Main { source }
        | ValidationScenarioKind::TrainingWindow { source, .. } => source,
        _ => panic!("synthetic source required"),
    };
    let ValidationSourceSelection::RegisteredRun {
        research,
        comparison,
        comparison_build_fingerprint,
        ..
    } = source.as_ref()
    else {
        panic!()
    };
    let at = "2026-12-01T07:00:00Z"
        .parse::<chrono::DateTime<Utc>>()
        .unwrap();
    (
        research.as_ref().clone(),
        comparison.as_ref().clone(),
        ComparisonReadContext {
            job_id: uuid::Uuid::from_u128(1),
            read_as_of: at,
            registered_at: at,
            build_fingerprint: comparison_build_fingerprint.clone(),
            business_hash: "c".repeat(64),
            header_hash: "d".repeat(64),
            rule_hash: comparison.rules.content_hash().unwrap(),
            through_units: 28,
            view_hash: "e".repeat(64),
        },
    )
}
fn scope<'a>(
    r: &'a ResearchRunRequest,
    c: &'a ValidationComparisonTemplate,
    ctx: &'a ComparisonReadContext,
) -> OriginalScope<'a> {
    OriginalScope {
        research: r,
        research_build: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        comparison: c,
        context: ctx,
    }
}
fn retrospective() -> (
    ValidationManifest,
    ResearchRunRequest,
    ValidationComparisonTemplate,
    ComparisonReadContext,
) {
    let mut m = fixture().normalized().unwrap();
    let (r, c, ctx) = actual(&m, "main-1");
    m.folds.truncate(1);
    m.final_holdout_fold_id = "fold-1".into();
    m.scenarios
        .retain(|s| s.scenario_id == "main-1" || s.scenario_id == "cutoff");
    m.scenarios[0].evaluation = ValidationScenarioKind::Main {
        source: Box::new(ValidationSourceSelection::RetrospectiveReview {
            comparison: ctx.clone(),
        }),
    };
    (m.normalized().unwrap(), r, c, ctx)
}

#[test]
fn reserved_sources_compare_complete_child_requests_including_operational_identity() {
    let m = fixture().normalized().unwrap();
    let (r, c, ctx) = actual(&m, "main-1");
    assert_eq!(
        bind_scope(&m, "main-1", &scope(&r, &c, &ctx)).unwrap(),
        "main-1"
    );
    for (path, value) in [
        ("/intent_key", json!("other")),
        ("/retry/max_attempts", json!(4)),
    ] {
        let mut changed = serde_json::to_value(&r).unwrap();
        *changed.pointer_mut(path).unwrap() = value;
        let changed = serde_json::from_value(changed).unwrap();
        assert!(
            bind_scope(&m, "main-1", &scope(&changed, &c, &ctx)).is_err(),
            "{path}"
        );
    }
    for (path, value) in [
        ("/intent_key", json!("other")),
        ("/retry/max_attempts", json!(4)),
        (
            "/score_threshold/threshold",
            json!("0.5000000000000000000000000001"),
        ),
    ] {
        let mut changed = serde_json::to_value(&c).unwrap();
        *changed.pointer_mut(path).unwrap() = value;
        let changed = serde_json::from_value(changed).unwrap();
        assert!(
            bind_scope(&m, "main-1", &scope(&r, &changed, &ctx)).is_err(),
            "{path}"
        );
    }
    let mut changed = ctx.clone();
    changed.build_fingerprint = "f".repeat(64);
    assert!(bind_scope(&m, "main-1", &scope(&r, &c, &changed)).is_err());
    let mut changed = scope(&r, &c, &ctx);
    changed.research_build = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    assert!(bind_scope(&m, "main-1", &changed).is_err());
}

#[test]
fn original_source_identity_keeps_v1_bytes_and_binds_the_entire_manifest() {
    let m = fixture().normalized().unwrap();
    let (_, _, ctx) = actual(&m, "main-1");
    let rules = ValidationRules::baseline();
    let models = "a".repeat(64);
    let hash = source_identity(&m, "main-1", "main-1", &ctx, &models, &rules).unwrap();
    assert_eq!(
        hash,
        content_hash(&(
            VALIDATION_SOURCE_VERSION,
            &m,
            "main-1",
            "main-1",
            &ctx,
            &models,
            &rules
        ))
        .unwrap()
    );
    let mut other = m.clone();
    other.scenarios.retain(|s| s.scenario_id != "alternative");
    other.validate().unwrap();
    assert_ne!(
        hash,
        source_identity(&other, "main-1", "main-1", &ctx, &models, &rules).unwrap()
    );
    let mut other = m.clone();
    other.scenarios[3].scenario_id = "unselected-renamed".into();
    other.validate().unwrap();
    assert_ne!(
        hash,
        source_identity(&other, "main-1", "main-1", &ctx, &models, &rules).unwrap()
    );
    assert_ne!(
        hash,
        source_identity(&m, "cutoff", "main-1", &ctx, &models, &rules).unwrap()
    );
    assert_ne!(
        hash,
        source_identity(&m, "main-1", "main-1", &ctx, &"b".repeat(64), &rules).unwrap()
    );
}

#[test]
fn actual_scope_includes_target_track_and_every_original_partition_clock() {
    let (m, r, c, ctx) = retrospective();
    let mut cases = Vec::new();
    let mut changed = r.clone();
    changed.track = if r.track == ResearchTrack::Common {
        ResearchTrack::Detector
    } else {
        ResearchTrack::Common
    };
    cases.push(changed);
    let mut changed = r.clone();
    changed.target.response = crate::domain::research_request::ResearchResponse::Continuous {};
    cases.push(changed);
    let mut changed = r.clone();
    changed.partitions.train.start -= Duration::microseconds(1);
    cases.push(changed);
    let mut changed = r.clone();
    changed.partitions.tune.end -= Duration::microseconds(1);
    cases.push(changed);
    let mut changed = r.clone();
    changed.partitions.calibration.label_read_as_of += Duration::microseconds(1);
    cases.push(changed);
    let mut changed = r.clone();
    changed.partitions.test.label_read_as_of += Duration::microseconds(1);
    cases.push(changed);
    for changed in cases {
        assert!(bind_scope(&m, "main-1", &scope(&changed, &c, &ctx)).is_err());
    }
    assert_eq!(m.components, ValidationComponent::ALL);
}

#[test]
fn retrospective_binding_preserves_every_fixed_publication_coordinate() {
    let (m, r, c, ctx) = retrospective();
    assert!(bind_scope(&m, "main-1", &scope(&r, &c, &ctx)).is_ok());
    let encoded = serde_json::to_value(&ctx).unwrap();
    for (field, value) in [
        ("job_id", json!(uuid::Uuid::from_u128(2))),
        (
            "read_as_of",
            json!(ctx.read_as_of + Duration::microseconds(1)),
        ),
        (
            "registered_at",
            json!(ctx.registered_at - Duration::microseconds(1)),
        ),
        ("build_fingerprint", json!("1".repeat(64))),
        ("business_hash", json!("2".repeat(64))),
        ("header_hash", json!("3".repeat(64))),
        ("rule_hash", json!("4".repeat(64))),
        ("through_units", json!(27)),
        ("view_hash", json!("5".repeat(64))),
    ] {
        let mut changed = encoded.clone();
        changed[field] = value;
        let changed = serde_json::from_value(changed).unwrap();
        assert!(
            bind_scope(&m, "main-1", &scope(&r, &c, &changed)).is_err(),
            "{field}"
        );
    }
}

#[test]
fn threshold_scenario_reuses_main_original_and_checks_exact_cutoff_and_direction() {
    let (m, r, c, ctx) = retrospective();
    assert_eq!(
        bind_scope(&m, "cutoff", &scope(&r, &c, &ctx)).unwrap(),
        "main-1"
    );
    for threshold in ["0.6000", "0.6"] {
        let mut actual = c.clone();
        actual.score_threshold.threshold = threshold.into();
        assert!(bind_scope(&m, "cutoff", &scope(&r, &actual, &ctx)).is_err());
    }
    let mut changed = c.clone();
    changed.score_threshold.comparison = ResearchComparison::Lt;
    assert!(bind_scope(&m, "cutoff", &scope(&r, &changed, &ctx)).is_err());
    let mut changed = c.clone();
    changed.score_threshold.threshold = "0.6000000000000000000000000001".into();
    assert!(bind_scope(&m, "cutoff", &scope(&r, &changed, &ctx)).is_ok());
}

#[test]
fn training_sensitivity_binds_own_original_and_missing_alternative_stays_unselected() {
    let m = fixture().normalized().unwrap();
    let (r, c, ctx) = actual(&m, "window");
    assert_eq!(
        bind_scope(&m, "window", &scope(&r, &c, &ctx)).unwrap(),
        "window"
    );
    let (main, main_c, main_ctx) = actual(&m, "main-1");
    assert!(bind_scope(&m, "window", &scope(&main, &main_c, &main_ctx)).is_err());
    let absent = m
        .scenarios
        .iter()
        .find(|s| {
            matches!(
                s.evaluation,
                ValidationScenarioKind::ModelVersion {
                    alternative: ValidationModelAlternative::NoAlternativeSelected {},
                    ..
                }
            )
        })
        .unwrap();
    assert!(bind_scope(&m, &absent.scenario_id, &scope(&main, &main_c, &main_ctx)).is_err());
    assert!(bind_scope(&m, "absent", &scope(&main, &main_c, &main_ctx)).is_err());
}

#[test]
fn selected_retrospective_alternative_requires_its_own_actual_publication() {
    let (mut manifest, research, template, main_context) = retrospective();
    let mut alternative = main_context.clone();
    alternative.job_id = uuid::Uuid::from_u128(2);
    manifest
        .scenarios
        .push(super::super::validation_manifest::ValidationScenario {
            scenario_id: "alternative".into(),
            fold_id: "fold-1".into(),
            evaluation: ValidationScenarioKind::ModelVersion {
                main_scenario_id: "main-1".into(),
                alternative: ValidationModelAlternative::Selected {
                    source: Box::new(ValidationSourceSelection::RetrospectiveReview {
                        comparison: alternative.clone(),
                    }),
                },
            },
        });
    let manifest = manifest.normalized().unwrap();
    assert!(
        bind_scope(
            &manifest,
            "alternative",
            &scope(&research, &template, &main_context)
        )
        .is_err()
    );
    assert_eq!(
        bind_scope(
            &manifest,
            "alternative",
            &scope(&research, &template, &alternative)
        )
        .unwrap(),
        "alternative"
    );
    // This only binds the selected actual source. Version eligibility is a later independent check.
}
