//! Synthetic full daily rosters. Actual sealed source reads are validated by the source adapter.
use super::*;
use crate::domain::{
    market_rules::MarketRules,
    research_capabilities::{
        ResearchBaseline, ResearchCapabilityDay, ResearchCapabilityEvidence,
        ResearchCapabilityStatus, derive_capabilities,
    },
    research_request::ResearchResponse,
    time::{Mode, TimeEvidence},
};
use chrono::{Datelike, Duration, TimeZone, Utc, Weekday};

fn roster(count: usize, qualified: usize, value: &str) -> Vec<ComparisonMarketObservation> {
    (0..count)
        .map(|i| ComparisonMarketObservation {
            security_id: format!("TEST.{:06}.SZ", i + 1),
            return_status: if i < qualified {
                "qualified"
            } else {
                "missing_adjustment_factor"
            }
            .into(),
            adjusted_change: (i < qualified).then(|| value.into()),
        })
        .collect()
}

fn fixture() -> (
    ComparisonMarketInput,
    BTreeMap<String, ComparisonSourceReference>,
) {
    let from = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
    let to = from + Duration::days(29);
    let calendar_days: BTreeMap<_, _> = (0..29)
        .map(|i| {
            let date = from + Duration::days(i);
            (date, !matches!(date.weekday(), Weekday::Sat | Weekday::Sun))
        })
        .collect();
    let sessions: Vec<_> = calendar_days
        .iter()
        .filter_map(|(d, open)| open.then_some(*d))
        .collect();
    assert_eq!(sessions.len(), 21);
    let close = |d: NaiveDate| Utc.from_utc_datetime(&d.and_hms_opt(7, 0, 0).unwrap());
    let trigger_at = close(sessions[20]);
    let mut inventory = BTreeMap::new();
    let days = sessions
        .windows(2)
        .map(|pair| {
            let reference = ComparisonSourceReference {
                family: ResearchFeatureFamily::MarketProxy,
                source_key: format!("synthetic:market:{}", pair[1]),
                root_hash: content_hash(&("synthetic-root", pair[1])).unwrap(),
                content_hash: content_hash(&("synthetic-full-roster-body", pair[1])).unwrap(),
                source_as_of: close(pair[1]),
                known_at: TimeEvidence::Unverified {
                    at: close(pair[1]),
                    reason: "synthetic_close_anchor".into(),
                },
                received_at: trigger_at + Duration::days(10),
                provenance: Provenance::Synthetic,
            };
            let source = reference.fingerprint().unwrap();
            inventory.insert(source.clone(), reference);
            ComparisonMarketDay {
                session_date: pair[1],
                previous_session: pair[0],
                complete_market_scope: true,
                observed_rows: 100,
                valid_returns: 100,
                observations: roster(100, 100, "0"),
                source,
            }
        })
        .collect();
    (
        ComparisonMarketInput {
            context: ComparisonFeatureContext {
                trigger_at,
                mode: Mode::Exploratory,
                provenance: Provenance::Synthetic,
            },
            calendar: CalendarSnapshot {
                version: "synthetic-b2-calendar".into(),
                source: "synthetic".into(),
                observed_at: trigger_at + Duration::days(10),
                from,
                to,
                source_content_hash: content_hash(&calendar_days).unwrap(),
                days: calendar_days,
            },
            selected_sessions: sessions,
            days,
            return_policy: ReturnPolicy::source_verified().unwrap(),
        },
        inventory,
    )
}

fn compute(
    input: &ComparisonMarketInput,
    sources: &BTreeMap<String, ComparisonSourceReference>,
) -> ComparisonMarketFeatures {
    market_features(input, sources, &ComparisonRules::baseline()).unwrap()
}
fn observed(value: &ComparisonFeatureValue) -> Option<&str> {
    match value {
        ComparisonFeatureValue::Observed { value } => Some(value),
        _ => None,
    }
}
fn values(result: &ComparisonMarketFeatures) -> Vec<Option<&str>> {
    result.cells.iter().map(|c| observed(&c.value)).collect()
}
fn set_roster(day: &mut ComparisonMarketDay, count: usize, qualified: usize) {
    day.observed_rows = count;
    day.valid_returns = qualified;
    day.observations = roster(count, qualified, "0");
}
fn replace_reference(
    input: &mut ComparisonMarketInput,
    sources: &mut BTreeMap<String, ComparisonSourceReference>,
    index: usize,
    change: impl FnOnce(&mut ComparisonSourceReference),
) {
    let mut reference = sources.remove(&input.days[index].source).unwrap();
    change(&mut reference);
    let id = reference.fingerprint().unwrap();
    sources.insert(id.clone(), reference);
    input.days[index].source = id;
}

#[test]
fn comparison_b2_shared_proxy_compounds_daily_equal_means_and_population_variance() {
    let (mut input, sources) = fixture();
    for (day, value) in [(18, "0.1"), (19, "-0.1")] {
        for row in &mut input.days[day].observations[..50] {
            row.adjusted_change = Some(value.into());
        }
    }
    let bytes = serde_json::to_vec(&input).unwrap();
    let result = compute(&input, &sources);
    // Shared daily means +0.05/-0.05. LOO would differ by security; summing returns gives 0.
    assert_eq!(
        values(&result),
        [Some("-0.0025"), Some("-0.0025"), Some("0.00025")]
    );
    assert_eq!(observed(&result.days[18].value), Some("0.05"));
    assert_eq!(observed(&result.days[19].value), Some("-0.05"));
    assert_eq!(
        result.days[19].coverage,
        ComparisonFeatureCoverage {
            covered: 100,
            expected: Some(100)
        }
    );
    assert_eq!(
        result.days[19].observations_hash,
        content_hash(&input.days[19].observations).unwrap()
    );
    assert_eq!(
        result
            .cells
            .iter()
            .map(|c| c.coverage.covered)
            .collect::<Vec<_>>(),
        [5, 20, 20]
    );
    assert_eq!(
        result
            .cells
            .iter()
            .map(|c| c.sources.len())
            .collect::<Vec<_>>(),
        [5, 20, 20]
    );
    assert_eq!(result, compute(&input, &sources));
    assert_eq!(bytes, serde_json::to_vec(&input).unwrap());
    let definitions = market_feature_definitions();
    assert_eq!(
        definitions
            .iter()
            .map(|d| d.key.as_str())
            .collect::<Vec<_>>(),
        [
            "market_proxy_momentum_5",
            "market_proxy_momentum_20",
            "market_proxy_return_variance_20"
        ]
    );
    assert!(
        definitions
            .iter()
            .all(|d| d.family == ResearchFeatureFamily::MarketProxy
                && d.known_absence_encoding.is_none()
                && d.not_applicable_encoding.is_none())
    );
}

#[test]
fn comparison_b2_coverage_uses_all_failed_rows_and_exact_ninety_percent_boundary() {
    let (mut input, sources) = fixture();
    set_roster(&mut input.days[19], 120, 108);
    let result = compute(&input, &sources);
    assert_eq!(values(&result), [Some("0"), Some("0"), Some("0")]);
    assert_eq!(
        result.days[19].coverage,
        ComparisonFeatureCoverage {
            covered: 108,
            expected: Some(120)
        }
    );
    set_roster(&mut input.days[19], 121, 108);
    let result = compute(&input, &sources);
    assert_eq!(values(&result), [None, None, None]);
    assert_eq!(
        result.days[19].coverage,
        ComparisonFeatureCoverage {
            covered: 108,
            expected: Some(121)
        }
    );
    assert_eq!(
        result.cells[0].coverage,
        ComparisonFeatureCoverage {
            covered: 4,
            expected: Some(5)
        }
    );
    assert_eq!(
        result.cells[1].coverage,
        ComparisonFeatureCoverage {
            covered: 19,
            expected: Some(20)
        }
    );
    assert!(
        matches!(&result.days[19].value, ComparisonFeatureValue::Missing { reason } if reason == "market_return_coverage_insufficient")
    );
}

#[test]
fn comparison_b2_minimum_count_empty_scope_and_unknown_denominator_are_distinct() {
    assert_eq!(MINIMUM_RETURNS, MarketRules::baseline().market_min_members);
    assert_eq!(
        MINIMUM_COVERAGE_BPS,
        usize::from(MarketRules::baseline().market_min_coverage_bps)
    );
    let (original, sources) = fixture();
    assert_eq!(
        values(&compute(&original, &sources)),
        [Some("0"), Some("0"), Some("0")]
    );
    for count in [99, 0] {
        let mut input = original.clone();
        set_roster(&mut input.days[19], count, count);
        let result = compute(&input, &sources);
        assert_eq!(values(&result), [None, None, None]);
        assert_eq!(
            result.days[19].coverage,
            ComparisonFeatureCoverage {
                covered: count,
                expected: Some(count)
            }
        );
    }
    let mut input = original;
    input.days[19].complete_market_scope = false;
    let result = compute(&input, &sources);
    assert_eq!(values(&result), [None, None, None]);
    assert_eq!(
        result.days[19].coverage,
        ComparisonFeatureCoverage {
            covered: 100,
            expected: None
        }
    );
    assert_eq!(result.days[19].observed_rows, 100);
}

#[test]
fn comparison_b2_never_skips_missing_days_or_borrows_unselected_previous_sessions() {
    let (original, sources) = fixture();
    let mut input = original.clone();
    input.days.remove(18);
    let result = compute(&input, &sources);
    assert_eq!(values(&result), [None, None, None]);
    assert_eq!(result.cells[0].coverage.covered, 4);
    // The M1 source still has its first return, but the original experiment did not select its anchor.
    let mut input = original.clone();
    input.selected_sessions.remove(0);
    let result = compute(&input, &sources);
    assert_eq!(values(&result), [Some("0"), None, None]);
    assert_eq!(result.cells[1].coverage.covered, 19);
    assert!(
        matches!(&result.days[0].value, ComparisonFeatureValue::Missing { reason } if reason == "market_previous_session_not_selected")
    );
    let mut input = original;
    input.selected_sessions.remove(19);
    input.days.remove(18);
    let result = compute(&input, &sources);
    assert_eq!(result.cells[0].coverage.covered, 3);
    assert_eq!(result.cells[1].coverage.covered, 18);
}

#[test]
fn comparison_b2_short_calendar_keeps_five_day_value_without_shortening_twenty() {
    let (mut input, sources) = fixture();
    input.calendar.from = input.selected_sessions[15];
    input.calendar.days.retain(|d, _| *d >= input.calendar.from);
    input.calendar.source_content_hash = content_hash(&input.calendar.days).unwrap();
    input.selected_sessions.drain(..15);
    input.days.drain(..15);
    let result = compute(&input, &sources);
    assert_eq!(values(&result), [Some("0"), None, None]);
    assert_eq!(
        result.cells[1].coverage,
        ComparisonFeatureCoverage {
            covered: 0,
            expected: Some(20)
        }
    );
    input.days.clear();
    let result = compute(&input, &sources);
    assert_eq!(values(&result), [None, None, None]);
    assert_eq!(
        result.cells[0].coverage,
        ComparisonFeatureCoverage {
            covered: 0,
            expected: Some(5)
        }
    );
}

#[test]
fn comparison_b2_daily_rounding_is_ties_even_and_compounding_rounds_at_each_step() {
    let (mut input, sources) = fixture();
    // Fifty 1e-12 / 100 is a tie at zero; fifty-one rounds to 1e-12.
    for count in [50, 51] {
        for (i, row) in input.days[19].observations.iter_mut().enumerate() {
            row.adjusted_change = Some(if i < count { "0.000000000001" } else { "0" }.into());
        }
        let result = compute(&input, &sources);
        assert_eq!(
            observed(&result.days[19].value),
            Some(if count == 50 { "0" } else { "0.000000000001" })
        );
    }
    for day in &mut input.days {
        for row in &mut day.observations {
            row.adjusted_change = Some("0.01".into());
        }
    }
    let result = compute(&input, &sources);
    assert_eq!(
        values(&result),
        [Some("0.0510100501"), Some("0.220190039947"), Some("0")]
    );
    // Rounding only once at the end would give 0.220190039948, a different policy.
    // Rounded -1 is permitted in an original M1 return; it is not clipped or replaced.
    for row in &mut input.days[19].observations {
        row.adjusted_change = Some("-1".into());
    }
    assert_eq!(values(&compute(&input, &sources))[0], Some("-1"));
}

#[test]
fn comparison_b2_unknown_time_keeps_counts_but_cannot_supply_value() {
    let (mut input, mut sources) = fixture();
    replace_reference(&mut input, &mut sources, 19, |r| {
        r.known_at = TimeEvidence::Missing {
            reason: "synthetic_unknown".into(),
        }
    });
    let result = compute(&input, &sources);
    assert_eq!(values(&result), [None, None, None]);
    assert_eq!(result.days[19].coverage.covered, 100);
    assert_eq!(result.cells[0].coverage.covered, 4);
    assert!(result.cells[0].sources.contains(&input.days[19].source));
    assert!(
        sources
            .values()
            .all(|r| r.received_at > input.context.trigger_at)
    );
}

#[test]
fn comparison_b2_future_wrong_day_family_or_provenance_rejected_after_rehash() {
    let (original, inventory) = fixture();
    for case in 0..5 {
        let mut input = original.clone();
        let mut sources = inventory.clone();
        let trigger = input.context.trigger_at;
        replace_reference(&mut input, &mut sources, 18, |r| match case {
            0 => r.source_as_of = trigger + Duration::seconds(1),
            1 => {
                r.known_at = TimeEvidence::Trusted {
                    at: trigger + Duration::seconds(1),
                    evidence: "synthetic_future".into(),
                }
            }
            2 => r.source_as_of = trigger,
            3 => r.family = ResearchFeatureFamily::PriceHistory,
            _ => r.provenance = Provenance::Source,
        });
        assert!(
            market_features(&input, &sources, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn comparison_b2_corrupt_rosters_counts_statuses_and_windows_are_errors() {
    let (original, sources) = fixture();
    for case in 0..10 {
        let mut input = original.clone();
        match case {
            0 => {
                input.days[19].observations.pop();
            }
            1 => {
                input.days[19].observations[1] = input.days[19].observations[0].clone();
            }
            2 => input.days[19].observations.swap(0, 1),
            3 => input.days[19].valid_returns = 99,
            4 => input.days[19].observations[0].return_status = "missing_current".into(),
            5 => {
                input.days[19].observations[0].adjusted_change = None;
                input.days[19].valid_returns = 99;
            }
            6 => input.days[19].previous_session = input.selected_sessions[18],
            7 => input.days.swap(18, 19),
            8 => {
                input.selected_sessions.remove(20);
            }
            _ => input.return_policy.version = "unregistered".into(),
        }
        assert!(
            market_features(&input, &sources, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn comparison_b2_malformed_or_overflowing_numeric_values_do_not_become_missing() {
    let (original, sources) = fixture();
    for value in ["NaN", "1e2", "-1.000000000001", "0.0000000000001"] {
        let mut input = original.clone();
        input.days[19].observations[0].adjusted_change = Some(value.into());
        assert!(
            market_features(&input, &sources, &ComparisonRules::baseline()).is_err(),
            "{value}"
        );
    }
    let mut input = original;
    for row in &mut input.days[19].observations {
        row.adjusted_change = Some(Decimal::MAX.to_string());
    }
    assert_eq!(
        market_features(&input, &sources, &ComparisonRules::baseline())
            .unwrap_err()
            .code,
        "numeric_overflow"
    );
}

#[test]
fn comparison_b2_missing_reference_and_registered_capacity_are_checked() {
    let (original, inventory) = fixture();
    let mut sources = inventory.clone();
    sources.remove(&original.days[19].source);
    assert!(market_features(&original, &sources, &ComparisonRules::baseline()).is_err());
    let mut sources = inventory;
    sources
        .get_mut(&original.days[19].source)
        .unwrap()
        .content_hash = "0".repeat(64);
    assert!(market_features(&original, &sources, &ComparisonRules::baseline()).is_err());
    let (_, sources) = fixture();
    let mut input = original.clone();
    input.days.push(input.days[19].clone());
    assert_eq!(
        market_features(&input, &sources, &ComparisonRules::baseline())
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
    let mut input = original;
    set_roster(&mut input.days[19], 10001, 100);
    assert_eq!(
        market_features(&input, &sources, &ComparisonRules::baseline())
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
}

#[test]
fn comparison_b2_actual_market_features_do_not_grant_missing_industry_style_capabilities() {
    use ResearchFeatureFamily::*;
    let (input, sources) = fixture();
    assert!(
        values(&compute(&input, &sources))
            .iter()
            .all(Option::is_some)
    );
    let reference = &sources[&input.days[19].source];
    let day = ResearchCapabilityDay {
        source_day_hash: reference.root_hash.clone(),
        as_of: input.context.trigger_at,
        mode: input.context.mode,
        provenance: input.context.provenance,
        families: ResearchFeatureFamily::ALL
            .into_iter()
            .map(|family| {
                let evidence = if [PriceHistory, TurnoverHistory, MarketProxy].contains(&family) {
                    ResearchCapabilityEvidence::Available {
                        source_ref_hash: reference.fingerprint().unwrap(),
                        rule_hash: content_hash(&market_feature_definitions()).unwrap(),
                        known_at: reference.known_at.clone(),
                        received_at: reference.received_at,
                        limitations: vec!["synthetic_contract_only".into()],
                    }
                } else {
                    ResearchCapabilityEvidence::Missing {
                        reason: "synthetic_current_source_shape_missing".into(),
                    }
                };
                (family, evidence)
            })
            .collect(),
    };
    let result = derive_capabilities(
        vec![day],
        &ResearchResponse::Continuous {},
        "fedcba9876543210",
        &ResearchRules::baseline(),
    )
    .unwrap();
    let b2 = &result.baselines[&ResearchBaseline::B2];
    assert_eq!(b2.status, ResearchCapabilityStatus::Degraded);
    assert_eq!(b2.actual_name, "B1+market_proxy");
    assert_eq!(b2.missing_families, [HistoricalIndustry, HistoricalStyle]);
    assert!(!result.research_eligible);
}
