//! Synthetic formulas and evidence shapes; actual sealed-source extraction is tested separately.
use super::*;
use crate::domain::{
    policy::content_hash,
    time::{Mode, TimeEvidence},
};
use chrono::{Datelike, Duration, TimeZone, Utc, Weekday};

fn fixture() -> (
    ComparisonPriceInput,
    BTreeMap<String, ComparisonSourceReference>,
) {
    let first = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
    let last = first + Duration::days(29);
    let calendar_days: BTreeMap<_, _> = (0..29)
        .map(|offset| {
            let date = first + Duration::days(offset);
            (date, !matches!(date.weekday(), Weekday::Sat | Weekday::Sun))
        })
        .collect();
    let days: Vec<_> = calendar_days
        .iter()
        .filter_map(|(d, open)| open.then_some(*d))
        .collect();
    assert_eq!(days.len(), 21);
    let close = |date: NaiveDate| Utc.from_utc_datetime(&date.and_hms_opt(7, 0, 0).unwrap());
    let trigger_at = close(*days.last().unwrap());
    let context = ComparisonFeatureContext {
        trigger_at,
        mode: Mode::Exploratory,
        provenance: Provenance::Synthetic,
    };
    let mut inventory = BTreeMap::new();
    let mut keys = BTreeMap::new();
    for date in &days {
        for family in [
            ResearchFeatureFamily::PriceHistory,
            ResearchFeatureFamily::TurnoverHistory,
        ] {
            let reference = ComparisonSourceReference {
                family,
                source_key: format!("synthetic:{family:?}:{date}"),
                root_hash: content_hash(&("synthetic-root", date, family)).unwrap(),
                content_hash: content_hash(&("synthetic-body", date, family)).unwrap(),
                source_as_of: close(*date),
                known_at: TimeEvidence::Unverified {
                    at: close(*date),
                    reason: "synthetic_close_anchor".into(),
                },
                received_at: trigger_at + Duration::days(10),
                provenance: Provenance::Synthetic,
            };
            let id = reference.fingerprint().unwrap();
            keys.insert((*date, family), id.clone());
            inventory.insert(id, reference);
        }
    }
    let members = vec!["TEST.000001.SZ".to_string(), "TEST.600000.SH".to_string()];
    let securities = members
        .iter()
        .enumerate()
        .map(|(index, member)| ComparisonSecurityPrices {
            security_id: member.clone(),
            observations: days
                .iter()
                .enumerate()
                .map(|(day, date)| ComparisonPriceObservation {
                    session_date: *date,
                    raw_close: Some(
                        if index == 0 && day == 20 {
                            "110"
                        } else {
                            "100"
                        }
                        .into(),
                    ),
                    adj_factor: Some("1".into()),
                    amount_cny: Some(
                        if index == 1 || day == 20 {
                            "200"
                        } else {
                            "100"
                        }
                        .into(),
                    ),
                    price_source: Some(keys[&(*date, ResearchFeatureFamily::PriceHistory)].clone()),
                    amount_source: Some(
                        keys[&(*date, ResearchFeatureFamily::TurnoverHistory)].clone(),
                    ),
                })
                .collect(),
        })
        .collect();
    let calendar = CalendarSnapshot {
        version: "synthetic-b1-calendar".into(),
        source: "synthetic".into(),
        observed_at: trigger_at + Duration::days(10),
        from: first,
        to: last,
        source_content_hash: content_hash(&calendar_days).unwrap(),
        days: calendar_days,
    };
    (
        ComparisonPriceInput {
            context,
            members,
            calendar,
            selected_sessions: days,
            securities,
            return_policy: ReturnPolicy::source_verified().unwrap(),
        },
        inventory,
    )
}

fn compute(
    input: &ComparisonPriceInput,
    sources: &BTreeMap<String, ComparisonSourceReference>,
) -> Vec<ComparisonFeatureCell> {
    price_features(input, sources, &ComparisonRules::baseline()).unwrap()
}
fn numbers(cells: &[ComparisonFeatureCell]) -> Vec<Option<String>> {
    cells
        .iter()
        .map(|c| match &c.value {
            ComparisonFeatureValue::Observed { value } => Some(value.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn comparison_b1_four_fields_use_hand_calculated_per_security_then_full_equal_weights() {
    let (input, sources) = fixture();
    let original = serde_json::to_vec(&input).unwrap();
    let cells = compute(&input, &sources);
    assert_eq!(
        numbers(&cells),
        [
            Some("0.05".into()),
            Some("0.05".into()),
            Some("0.0002375".into()),
            Some("1.5".into())
        ]
    );
    // One member has nineteen 0 returns and one 0.1 return: variance=0.000475.
    // Averaging returns across securities first would yield 0.00011875 instead.
    // Amount ratios are 200/100 and 200/200: equal mean=1.5, pooled ratio=4/3.
    assert_eq!(
        cells[2].coverage,
        ComparisonFeatureCoverage {
            covered: 2,
            expected: Some(2)
        }
    );
    assert_eq!(cells[0].sources.len(), 6);
    assert!(cells[1..].iter().all(|c| c.sources.len() == 21));
    assert_eq!(original, serde_json::to_vec(&input).unwrap());
    assert_eq!(cells, compute(&input, &sources));
    assert_eq!(
        cells.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(),
        [
            "price_momentum_5",
            "price_momentum_20",
            "return_variance_20",
            "amount_ratio_20"
        ]
    );
    assert!(
        price_feature_definitions()
            .iter()
            .all(|d| d.known_absence_encoding.is_none() && d.not_applicable_encoding.is_none())
    );
}

#[test]
fn comparison_b1_factor_change_keeps_raw_prices_and_analysis_coordinate_consistent() {
    let (mut input, sources) = fixture();
    let original = compute(&input, &sources);
    for row in input.securities[0].observations.iter_mut().skip(10) {
        row.raw_close = Some(
            if row.raw_close.as_deref() == Some("110") {
                "55"
            } else {
                "50"
            }
            .into(),
        );
        row.adj_factor = Some("2".into());
    }
    let bytes = serde_json::to_vec(&input).unwrap();
    assert_eq!(compute(&input, &sources), original);
    assert_eq!(serde_json::to_vec(&input).unwrap(), bytes);
    assert_eq!(
        input.securities[0].observations[10].raw_close.as_deref(),
        Some("50")
    );
}

#[test]
fn comparison_b1_quantizes_derived_returns_after_exact_twenty_eight_digit_prices() {
    let (mut input, sources) = fixture();
    for security in &mut input.securities {
        for row in &mut security.observations {
            row.raw_close = Some("1".into());
        }
        security.observations[20].raw_close = Some("1.0000000000005000000000000001".into());
    }
    let original = serde_json::to_vec(&input).unwrap();
    let cells = compute(&input, &sources);
    assert_eq!(numbers(&cells)[0], Some("0.000000000001".into()));
    assert_eq!(numbers(&cells)[1], Some("0.000000000001".into()));
    assert_eq!(numbers(&cells)[2], Some("0".into()));
    assert_eq!(serde_json::to_vec(&input).unwrap(), original);
}

#[test]
fn comparison_b1_missing_member_or_internal_session_never_renormalizes_successes() {
    let (original, sources) = fixture();
    for missing_member in [true, false] {
        let mut input = original.clone();
        if missing_member {
            input.securities.pop();
        } else {
            input.securities[1].observations.remove(18);
        }
        let cells = compute(&input, &sources);
        assert!(
            cells
                .iter()
                .all(|c| matches!(c.value, ComparisonFeatureValue::Missing { .. }))
        );
        assert!(cells.iter().all(|c| c.coverage
            == ComparisonFeatureCoverage {
                covered: 1,
                expected: Some(2)
            }));
    }
    let mut input = original;
    input.members.clear();
    input.securities.clear();
    let cells = compute(&input, &sources);
    assert!(cells.iter().all(|c| matches!(&c.value, ComparisonFeatureValue::Missing { reason } if reason == "no_original_members")));
    assert!(cells.iter().all(|c| c.coverage
        == ComparisonFeatureCoverage {
            covered: 0,
            expected: Some(0)
        }));
}

#[test]
fn comparison_b1_short_and_unselected_history_remain_distinct_from_complete_five_days() {
    let (mut input, sources) = fixture();
    input.selected_sessions.remove(0);
    for security in &mut input.securities {
        security.observations.remove(0);
    }
    let cells = compute(&input, &sources);
    assert_eq!(numbers(&cells), [Some("0.05".into()), None, None, None]);
    assert!(cells[1..].iter().all(|c| matches!(&c.value, ComparisonFeatureValue::Missing { reason } if reason == "required_session_not_selected")));
    let first = input.selected_sessions[0];
    input.calendar.from = first;
    input.calendar.days.retain(|date, _| *date >= first);
    input.calendar.source_content_hash = content_hash(&input.calendar.days).unwrap();
    let cells = compute(&input, &sources);
    assert_eq!(numbers(&cells), [Some("0.05".into()), None, None, None]);
    assert!(cells[1..].iter().all(|c| matches!(&c.value, ComparisonFeatureValue::Missing { reason } if reason == "lookback_calendar_insufficient")));
}

#[test]
fn comparison_b1_zero_amount_and_tiny_exact_amounts_do_not_confuse_missing_denominators() {
    let (mut input, sources) = fixture();
    for security in &mut input.securities {
        for row in &mut security.observations {
            row.amount_cny = Some("0.0000000000000000000000000001".into());
        }
    }
    assert_eq!(numbers(&compute(&input, &sources))[3], Some("1".into()));
    for security in &mut input.securities {
        security.observations[20].amount_cny = Some("0".into());
    }
    assert_eq!(numbers(&compute(&input, &sources))[3], Some("0".into()));
    for row in &mut input.securities[0].observations {
        row.amount_cny = Some("0".into());
    }
    let cells = compute(&input, &sources);
    assert!(
        matches!(&cells[3].value, ComparisonFeatureValue::Missing { reason } if reason == "member_amount_baseline_not_positive")
    );
    assert_eq!(
        cells[3].coverage,
        ComparisonFeatureCoverage {
            covered: 1,
            expected: Some(2)
        }
    );
    assert!(numbers(&cells)[0].is_some());
}

#[test]
fn comparison_b1_nonpositive_price_factor_and_negative_amount_limit_only_dependent_fields() {
    let (original, sources) = fixture();
    for change in 0..4 {
        let mut input = original.clone();
        match change {
            0 => input.securities[1].observations[20].adj_factor = None,
            1 => input.securities[1].observations[20].adj_factor = Some("0".into()),
            2 => input.securities[1].observations[20].raw_close = Some("-1".into()),
            _ => input.securities[1].observations[20].amount_cny = Some("-1".into()),
        }
        let cells = compute(&input, &sources);
        if change == 3 {
            assert!(numbers(&cells)[..3].iter().all(Option::is_some));
            assert!(numbers(&cells)[3].is_none());
        } else {
            assert!(numbers(&cells)[..3].iter().all(Option::is_none));
            assert_eq!(numbers(&cells)[3], Some("1.5".into()));
        }
    }
}

#[test]
fn comparison_b1_numerical_failures_and_corrupt_sources_do_not_become_insufficient_data() {
    let (original, original_sources) = fixture();
    for change in 0..4 {
        let mut input = original.clone();
        let mut sources = original_sources.clone();
        match change {
            0 => {
                input.securities[0].observations[20].raw_close = Some(Decimal::MAX.to_string());
                input.securities[0].observations[20].adj_factor = Some("2".into());
            }
            1 => input.securities[0].observations[20].raw_close = Some("NaN".into()),
            2 => {
                let key = input.securities[0].observations[20]
                    .price_source
                    .as_ref()
                    .unwrap();
                sources.get_mut(key).unwrap().content_hash = "c".repeat(64);
            }
            _ => input.return_policy.version = "unregistered_policy".into(),
        }
        let error = price_features(&input, &sources, &ComparisonRules::baseline()).unwrap_err();
        if change == 0 {
            assert_eq!(error.code, "numeric_overflow");
        }
    }
}

#[test]
fn comparison_b1_future_or_later_report_references_are_rejected_after_rehash() {
    let (original, original_sources) = fixture();
    for change in 0..2 {
        let mut input = original.clone();
        let mut sources = original_sources.clone();
        let row_index = if change == 0 { 20 } else { 0 };
        let old = input.securities[0].observations[row_index]
            .price_source
            .clone()
            .unwrap();
        let mut source = sources[&old].clone();
        if change == 0 {
            source.known_at = TimeEvidence::Unverified {
                at: input.context.trigger_at + Duration::microseconds(1),
                reason: "synthetic_future".into(),
            };
        } else {
            source.source_as_of += Duration::days(1);
        }
        let new = source.fingerprint().unwrap();
        sources.insert(new.clone(), source);
        for security in &mut input.securities {
            security.observations[row_index].price_source = Some(new.clone());
        }
        assert!(price_features(&input, &sources, &ComparisonRules::baseline()).is_err());
    }
}

#[test]
fn comparison_b1_unknown_time_retains_missing_price_but_amount_can_be_observed() {
    let (mut input, mut sources) = fixture();
    let old = input.securities[0].observations[20]
        .price_source
        .clone()
        .unwrap();
    let mut source = sources[&old].clone();
    source.known_at = TimeEvidence::Missing {
        reason: "synthetic_unknown".into(),
    };
    let new = source.fingerprint().unwrap();
    sources.insert(new.clone(), source);
    for security in &mut input.securities {
        security.observations[20].price_source = Some(new.clone());
    }
    let cells = compute(&input, &sources);
    assert_eq!(numbers(&cells), [None, None, None, Some("1.5".into())]);
    assert!(
        cells[..3]
            .iter()
            .all(|c| c.coverage.covered == 0 && c.coverage.expected == Some(2))
    );
}

#[test]
fn comparison_b1_rejects_duplicate_extra_future_and_oversized_inventory() {
    let (original, sources) = fixture();
    for change in 0..5 {
        let mut input = original.clone();
        match change {
            0 => input.members.push(input.members[0].clone()),
            1 => input.securities[1].security_id = "TEST.600009.SH".into(),
            2 => {
                let duplicate = input.securities[0].observations[20].clone();
                input.securities[0].observations.push(duplicate);
            }
            3 => input
                .selected_sessions
                .push(input.selected_sessions[20] + Duration::days(1)),
            _ => {
                input.members =
                    vec!["TEST.600009.SH".into(); EpisodeRules::baseline().max_members + 1]
            }
        }
        assert!(price_features(&input, &sources, &ComparisonRules::baseline()).is_err());
    }
}
