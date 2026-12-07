//! A real Rust solver supplies numeric documents; SQL proves storage structure, not provenance.
use dx::domain::{
    comparison_rules::{ComparisonRules, ComparisonThreshold},
    comparison_trigger::ComparisonTriggerPolicy,
    error::DomainError,
    outcome_access::OutcomeTarget,
    research_request::{ResearchComparison, ResearchMetric, ResearchResponse, ResearchTarget},
    validation_pav::{ValidationPavObservation, fit_validation_pav},
    validation_rules::ValidationRules,
};
use serde_json::{Value, json};
use sqlx::PgPool;
fn rejected<T>(result: Result<T, sqlx::Error>, fault: &str) {
    let error = match result {
        Ok(_) => panic!("accepted numeric storage {fault}"),
        Err(error) => error,
    };
    assert_eq!(
        error.as_database_error().and_then(|e| e.code()).as_deref(),
        Some("23514"),
        "{fault}"
    );
}

// Declared storage-contract counts, never a physically sourced Calibration population.
// Domain capture independently checks the support assessment against the actual numeric fit.
async fn check_counts(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    fit: &dx::domain::validation_pav::ValidationPavFit,
) {
    use dx::domain::{
        validation_calibration_rule::ValidationCalibrationRule,
        validation_calibration_support::{
            ValidationCalibrationShortfall, ValidationCalibrationSupport,
            ValidationCalibrationSupportDimension as D, ValidationCalibrationSupportStatus as S,
        },
        validation_pav::ValidationPavStatus,
        validation_release::ValidationSupportThresholds,
    };
    let rules = ValidationRules::baseline();
    let thresholds = ValidationSupportThresholds {
        minimum_samples: rules.minimum_samples,
        minimum_groups: rules.minimum_groups,
        minimum_positive_samples: rules.minimum_positive_samples,
        minimum_negative_samples: rules.minimum_negative_samples,
    };
    let n = fit.eligible_samples();
    let groups = fit.groups().len();
    let mut shortfalls = Vec::new();
    if fit.status() != ValidationPavStatus::NotApplicable {
        for (dimension, actual, minimum) in [
            (D::Samples, n, thresholds.minimum_samples),
            (D::CombinedGroups, groups, thresholds.minimum_groups),
            (
                D::PositiveSamples,
                fit.positive_samples(),
                thresholds.minimum_positive_samples,
            ),
            (
                D::NegativeSamples,
                fit.negative_samples(),
                thresholds.minimum_negative_samples,
            ),
        ] {
            if actual < minimum {
                shortfalls.push(ValidationCalibrationShortfall {
                    dimension,
                    actual,
                    minimum,
                });
            }
        }
    }
    let status = if fit.status() == ValidationPavStatus::NotApplicable {
        S::NotApplicable
    } else if fit.status() == ValidationPavStatus::Fitted && shortfalls.is_empty() {
        S::Supported
    } else {
        S::Insufficient
    };
    let assessment = ValidationCalibrationSupport {
        status,
        fit_status: fit.status(),
        thresholds: thresholds.clone(),
        eligible_samples: n,
        combined_groups: groups,
        positive_samples: fit.positive_samples(),
        negative_samples: fit.negative_samples(),
        shortfalls,
    };
    let rule =
        ValidationCalibrationRule::capture(fit, &assessment, 0, 0, &|| Ok::<_, DomainError>(()))
            .unwrap();
    let counts = |n: usize| {
        json!({"registered":n,"population":n,"population_known_labels":n,"population_unknown_labels":0,
        "known_labels":n,"unknown_labels":0,"prediction_inputs":n,"eligible_labels":n,"predictions":n,"missing_predictions":0,
        "eligible_labels_without_prediction":0,"eligible_responses":n,"eligible_events":n,"triggered":0,"not_triggered":n,
        "unknown_trigger":0,"eligible_triggered_responses":0,"eligible_nontriggered_responses":n})
    };
    let purposes = json!({"train_diagnostic":counts(0),"tune_diagnostic":counts(0),"calibration_fit":counts(n),"test_evaluation":counts(0),"outside_registered_intervals":counts(0)});
    let combined: serde_json::Map<String, Value> = fit
        .groups()
        .iter()
        .enumerate()
        .map(|(i, g)| {
            (
                format!("declared-group-{i}"),
                json!({"samples":g.samples,"positive":g.positive}),
            )
        })
        .collect();
    let cal = json!({"purposes":purposes,"fitting":{"input_hash":fit.input_hash(),"combined_groups":combined,"numeric":fit}});
    let captured = json!({"purposes":purposes,"rule":rule});
    let thresholds = serde_json::to_value(thresholds).unwrap();
    sqlx::query("SELECT check_validation_calibration_counts($1,$2,$3,$4)")
        .bind(&cal)
        .bind(&captured)
        .bind(&thresholds)
        .bind(n as i32)
        .execute(&mut **tx)
        .await
        .unwrap();
    for fault in [
        "denominator",
        "dependency_counts",
        "support_status",
        "support_fields",
        "thresholds",
    ] {
        if fault == "dependency_counts" && groups == 0 {
            continue;
        }
        let mut c = cal.clone();
        let mut cap = captured.clone();
        match fault {
            "denominator" => {
                c["purposes"]["calibration_fit"]["unknown_labels"] = json!(1);
                cap["purposes"] = c["purposes"].clone();
            }
            "dependency_counts" => {
                c["fitting"]["combined_groups"]["declared-group-0"]["samples"] = json!(65536)
            }
            "support_status" => cap["rule"]["assessment"]["status"] = json!("changed"),
            "support_fields" => {
                cap["rule"]["assessment"]
                    .as_object_mut()
                    .unwrap()
                    .remove("shortfalls");
            }
            _ => cap["rule"]["assessment"]["thresholds"]["minimum_samples"] = json!(65536),
        }
        sqlx::raw_sql("SAVEPOINT count_fault")
            .execute(&mut **tx)
            .await
            .unwrap();
        rejected(
            sqlx::query("SELECT check_validation_calibration_counts($1,$2,$3,$4)")
                .bind(&c)
                .bind(&cap)
                .bind(&thresholds)
                .bind(n as i32)
                .execute(&mut **tx)
                .await,
            fault,
        );
        sqlx::raw_sql("ROLLBACK TO SAVEPOINT count_fault; RELEASE SAVEPOINT count_fault")
            .execute(&mut **tx)
            .await
            .unwrap();
    }
}

#[sqlx::test]
async fn calibration_numeric_storage_contract(pool: PgPool) {
    let mut tx = pool.begin().await.unwrap();
    for (direction, rows) in [
        (
            Some(ResearchComparison::Ge),
            vec![true, true, false, false, true, true],
        ),
        (Some(ResearchComparison::Le), vec![true, false, true, false]),
        (Some(ResearchComparison::Ge), vec![true, true]),
        (Some(ResearchComparison::Ge), vec![false, false]),
        (Some(ResearchComparison::Ge), vec![]),
        (None, vec![]),
        (
            Some(ResearchComparison::Ge),
            (0..64).map(|i| i % 2 == 0).collect(),
        ),
    ] {
        let threshold = ComparisonThreshold {
            comparison: direction.unwrap_or(ResearchComparison::Ge),
            threshold: "0.5".into(),
        };
        let policy = ComparisonTriggerPolicy::new(
            &ResearchTarget {
                horizon: 3,
                metric: ResearchMetric::Outcome {
                    target: OutcomeTarget::AnalysisPriceReturn,
                },
                response: ResearchResponse::Continuous {},
            },
            &threshold,
            direction.map(|_| &threshold),
            &ComparisonRules::baseline(),
        )
        .unwrap();
        let ids: Vec<_> = (0..rows.len()).map(|i| format!("{i:064x}")).collect();
        let scores: Vec<_> = (0..rows.len())
            .map(|i| {
                if rows.len() > 6 {
                    return (i / 2).to_string();
                }
                match i / 2 {
                    0 => "-0.0000000000000000000000000001",
                    1 => "0",
                    _ => "0.0000000000000000000000000001",
                }
                .to_owned()
            })
            .collect();
        let observations: Vec<_> = rows
            .iter()
            .enumerate()
            .map(|(i, p)| ValidationPavObservation {
                ordinal: i,
                sample_id: &ids[i],
                score: &scores[i],
                positive: *p,
            })
            .collect();
        let fit = fit_validation_pav(
            &policy,
            &observations,
            &ValidationRules::baseline(),
            0,
            &|| Ok::<_, DomainError>(()),
        )
        .unwrap();
        let original = serde_json::to_value(&fit).unwrap();
        check_counts(&mut tx, &fit).await;
        sqlx::query("SELECT check_validation_calibration_numeric($1)")
            .bind(&original)
            .execute(&mut *tx)
            .await
            .unwrap();
        for fault in [
            "class_count",
            "direction",
            "status",
            "unknown_field",
            "group_count",
            "score_precision",
            "blocks_missing",
            "block_count",
            "block_gap",
        ] {
            if fit.groups().is_empty() && ["group_count", "score_precision"].contains(&fault) {
                continue;
            }
            if fit.blocks().is_empty()
                && ["blocks_missing", "block_count", "block_gap"].contains(&fault)
            {
                continue;
            }
            let mut b: Value = original.clone();
            match fault {
                "class_count" => b["positive_samples"] = json!(65536),
                "direction" => b["direction"] = json!("changed"),
                "status" => b["status"] = json!("changed"),
                "unknown_field" => b["extra"] = json!(true),
                "group_count" => b["groups"][0]["samples"] = json!(0),
                "score_precision" => {
                    b["groups"][0]["original_score"] = json!("0.00000000000000000000000000001")
                }
                "blocks_missing" => b["blocks"] = json!([]),
                "block_count" => b["blocks"][0]["samples"] = json!(65536),
                _ => b["blocks"][0]["first_group"] = json!(1),
            }
            sqlx::raw_sql("SAVEPOINT numeric_fault")
                .execute(&mut *tx)
                .await
                .unwrap();
            rejected(
                sqlx::query("SELECT check_validation_calibration_numeric($1)")
                    .bind(&b)
                    .execute(&mut *tx)
                    .await,
                fault,
            );
            sqlx::raw_sql("ROLLBACK TO SAVEPOINT numeric_fault; RELEASE SAVEPOINT numeric_fault")
                .execute(&mut *tx)
                .await
                .unwrap();
        }
    }
    tx.rollback().await.unwrap();
    eprintln!(
        "calibration numeric storage: Rust solver documents cover both directions, actual nonempty blocks, single classes, empty and no-event; SQL structure/count/precision faults rejected; no physical source claim"
    );
}
