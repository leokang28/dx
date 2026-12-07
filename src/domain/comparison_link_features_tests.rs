//! Synthetic typed original M2 observations and links sealed with the actual M2 manifest contract.
use super::*;
use crate::domain::{
    comparison_features::ComparisonFeatureContext,
    daily_report::ReportReadContext,
    episode_contract::EpisodeObservation,
    policy::ReadContext,
    record::{Provenance, Validity},
    theme_business::BusinessProjectionStatus,
    theme_evidence::{ThemeLinkEvidence, ThemeOrigin},
    theme_market::{MarketProjectionStatus, MarketThemeObservation},
    theme_news::NewsThemeObservation,
    theme_result::{
        THEME_RULE_VERSION, ThemeBusinessSummary, ThemeCounts, ThemeMarketSummary,
        ThemeObservation, ThemeObservationRow, ThemeOutputManifest, ThemeRun, ThemeRunRequest,
        theme_rule_hash,
    },
    time::{Mode, TimeEvidence},
};
use chrono::{DateTime, Duration, Utc};
type Inventory = BTreeMap<String, ComparisonSourceReference>;
#[path = "comparison_link_prepared_tests.rs"]
mod prepared_tests;
fn hash(s: &str) -> String {
    content_hash(&s).unwrap()
}
fn code(i: usize) -> String {
    format!("TEST.{i:06}.SZ")
}
pub(crate) fn fixture() -> (ComparisonLinkInput, Inventory) {
    let at: DateTime<Utc> = "2026-11-17T07:00:00Z".parse().unwrap();
    let received = at + Duration::days(10);
    let published = at - Duration::hours(1);
    let known = TimeEvidence::Unverified {
        at: published,
        reason: "synthetic_publication".into(),
    };
    let news_origin = ThemeOrigin::NewsEvent {
        event_id: hash("synthetic-news-event"),
    };
    let report = Uuid::from_u128(1);
    let news_run = Uuid::from_u128(2);
    let market_run = Uuid::from_u128(3);
    let dataset = Uuid::from_u128(4);
    let news = ThemeObservationRow::new(ThemeObservation::News {
        news_run_id: news_run,
        observation: NewsThemeObservation {
            origin: news_origin.clone(),
            candidate_ordinal: 0,
            anchor_evidence_id: Uuid::from_u128(5),
            description: "synthetic原事实极性".into(),
            event_kind: Some(crate::domain::news_rules::EventKind::Earnings),
            known_at: known.clone(),
            observed_at: received,
            ambiguous_entities: 0,
            limitations: vec![],
        },
    })
    .unwrap();
    let mut observations = vec![news.clone()];
    let mut links = Vec::new();
    for (i, stock, support, quality, fact) in [
        (
            0,
            1,
            EvidenceSupport::Supports,
            EvidenceQuality::ExplicitSecurityCode,
            Some(0),
        ),
        (
            1,
            1,
            EvidenceSupport::Refutes,
            EvidenceQuality::VerifiedHistoricalName,
            Some(1),
        ),
        (
            2,
            1,
            EvidenceSupport::Uncertain,
            EvidenceQuality::ExplicitSecurityCode,
            Some(2),
        ),
        (
            3,
            2,
            EvidenceSupport::Uncertain,
            EvidenceQuality::ExplicitSecurityCode,
            None,
        ),
        (
            4,
            3,
            EvidenceSupport::Supports,
            EvidenceQuality::ExplicitSecurityCode,
            Some(3),
        ),
        (
            5,
            4,
            EvidenceSupport::Refutes,
            EvidenceQuality::VerifiedHistoricalName,
            Some(4),
        ),
        (
            6,
            5,
            EvidenceSupport::Supports,
            EvidenceQuality::CurrentNameHint,
            Some(5),
        ),
        (
            7,
            3,
            EvidenceSupport::Refutes,
            EvidenceQuality::CurrentNameHint,
            Some(6),
        ),
    ] {
        links.push(
            ThemeLinkRow::new(
                &news,
                ThemeLinkEvidence {
                    origin: news_origin.clone(),
                    security_id: code(stock),
                    provenance: Provenance::Synthetic,
                    link_kind: LinkKind::NewsLink,
                    evidence: ThemeEvidenceRef::News {
                        report_id: report,
                        candidate_ordinal: 0,
                        anchor_evidence_id: Uuid::from_u128(5),
                        entity_index: i,
                        fact_index: fact,
                    },
                    support,
                    quality,
                    validity: Validity {
                        valid_from: published,
                        valid_to: None,
                    },
                    known_at: known.clone(),
                    observed_at: received,
                    source_delay_seconds: 0,
                    limitations: if quality == EvidenceQuality::CurrentNameHint {
                        vec!["current_names_are_hints".into()]
                    } else {
                        vec![]
                    },
                },
            )
            .unwrap(),
        );
    }
    for (key, stocks, passed) in [
        ("synthetic-group1", [1, 2, 3], true),
        ("synthetic-group2", [1, 3, 6], false),
    ] {
        let origin = ThemeOrigin::MarketGroup {
            group_id: hash(key),
        };
        let group_known = TimeEvidence::Unverified {
            at,
            reason: "synthetic_original_group".into(),
        };
        let row = ThemeObservationRow::new(ThemeObservation::Group {
            market_run_id: market_run,
            observation: MarketThemeObservation {
                origin: origin.clone(),
                name: None,
                session_date: at.date_naive(),
                statistical_status: if passed {
                    "passed_registered_null"
                } else {
                    "unvalidated_candidate"
                }
                .into(),
                known_at: group_known.clone(),
                observed_at: received,
                limitations: vec!["not_independently_validated_member".into()],
            },
        })
        .unwrap();
        for stock in stocks {
            links.push(
                ThemeLinkRow::new(
                    &row,
                    ThemeLinkEvidence {
                        origin: origin.clone(),
                        security_id: code(stock),
                        provenance: Provenance::Synthetic,
                        link_kind: LinkKind::TradingLink,
                        evidence: ThemeEvidenceRef::Group {
                            report_id: report,
                            group_id: hash(key),
                        },
                        support: EvidenceSupport::Uncertain,
                        quality: if passed {
                            EvidenceQuality::PassedRegisteredNull
                        } else {
                            EvidenceQuality::UnvalidatedGroup
                        },
                        validity: Validity {
                            valid_from: at,
                            valid_to: None,
                        },
                        known_at: group_known.clone(),
                        observed_at: received,
                        source_delay_seconds: 0,
                        limitations: vec!["not_independently_validated_member".into()],
                    },
                )
                .unwrap(),
            );
        }
        observations.push(row);
    }
    for (revision, stock, target) in [
        (50, 1, "target-a"),
        (51, 1, "target-a"),
        (52, 4, "target-a"),
        (53, 7, "target-b"),
    ] {
        let link = ThemeLinkEvidence {
            origin: ThemeOrigin::BusinessTarget {
                namespace: "synthetic-business".into(),
                target: target.into(),
            },
            security_id: code(stock),
            provenance: Provenance::Synthetic,
            link_kind: LinkKind::FundamentalLink,
            evidence: ThemeEvidenceRef::BusinessFact {
                dataset_id: dataset,
                revision_id: Uuid::from_u128(revision),
            },
            support: EvidenceSupport::Supports,
            quality: EvidenceQuality::BusinessSourceFact,
            validity: Validity {
                valid_from: published,
                valid_to: None,
            },
            known_at: known.clone(),
            observed_at: received,
            source_delay_seconds: 0,
            limitations: vec!["business_relation_does_not_explain_daily_price_change".into()],
        };
        let row =
            ThemeObservationRow::new(ThemeObservation::Business { link: link.clone() }).unwrap();
        links.push(ThemeLinkRow::new(&row, link).unwrap());
        observations.push(row);
    }
    let mut input = ComparisonLinkInput {
        context: ComparisonFeatureContext {
            trigger_at: at,
            mode: Mode::Exploratory,
            provenance: Provenance::Synthetic,
        },
        report_id: report,
        observation: EpisodeObservation::new(
            news_origin,
            vec![news.id],
            (1..=4).map(code).collect(),
            2,
            Provenance::Synthetic,
        )
        .unwrap(),
        window: Some(ComparisonLinkWindow {
            run: ThemeRun {
                id: Uuid::from_u128(6),
                report_id: report,
                dataset_id: Some(dataset),
                context: ReportReadContext {
                    as_of: at,
                    mode: Mode::Exploratory,
                    input_manifest_id: Uuid::from_u128(7),
                },
                rule_version: THEME_RULE_VERSION.into(),
                rule_hash: theme_rule_hash().unwrap(),
                expected_observations: 0,
                expected_links: 0,
                prepared_hash: String::new(),
                sealed: true,
                content_hash: None,
                summary: Some(ThemeSummary {
                    counts: ThemeCounts::default(),
                    market: ThemeMarketSummary {
                        status: MarketProjectionStatus::Complete,
                        graph_status: "complete".into(),
                        null_status: "complete".into(),
                        null_reason: None,
                    },
                    business: ThemeBusinessSummary {
                        status: BusinessProjectionStatus::Complete,
                        dataset_hash: Some(hash("synthetic-dataset")),
                        provenance: Some(Provenance::Synthetic),
                        non_business_relations: 0,
                        excluded_relations: 0,
                        retracted_relations: 0,
                        unavailable_evidence_relations: 0,
                        source_selection_conflicts: 0,
                        limitations: vec![],
                    },
                    limitations: vec!["synthetic_not_research_evidence".into()],
                }),
            },
            business_hash: String::new(),
            news_run_id: news_run,
            market_run_id: market_run,
            complete_inventory: true,
            observations,
            links,
            observed_news_links: Some(0),
            observed_trading_links: Some(0),
            observed_business_links: Some(0),
            source: String::new(),
        }),
    };
    let mut inv = BTreeMap::new();
    seal(&mut input, &mut inv);
    (input, inv)
}
fn row_ids(w: &mut ComparisonLinkWindow) {
    for row in &mut w.links {
        row.id = content_hash(&(&row.observation_id, &row.evidence)).unwrap();
        row.theme_id = row.evidence.origin.theme_id().unwrap();
    }
    w.links.sort_by(|a, b| a.id.cmp(&b.id));
    w.observations.sort_by(|a, b| a.id.cmp(&b.id));
}
fn counts(w: &mut ComparisonLinkWindow) {
    row_ids(w);
    let counts = ThemeCounts::from_rows(&w.observations, &w.links);
    if w.observed_news_links.is_some() {
        w.observed_news_links = Some(counts.news_links);
    }
    if w.observed_trading_links.is_some() {
        w.observed_trading_links = Some(counts.trading_links);
    }
    if w.observed_business_links.is_some() {
        w.observed_business_links = Some(counts.business_links);
    }
    w.run.expected_observations = w.observations.len();
    w.run.expected_links = w.links.len();
    w.run.summary.as_mut().unwrap().counts = counts;
}
fn bind(input: &mut ComparisonLinkInput, inv: &mut Inventory) {
    let w = input.window.as_mut().unwrap();
    let mut source = inv.remove(&w.source).unwrap_or(ComparisonSourceReference {
        family: ResearchFeatureFamily::DynamicLinks,
        source_key: "synthetic-original-m2-links".into(),
        root_hash: String::new(),
        content_hash: String::new(),
        source_as_of: input.context.trigger_at,
        known_at: TimeEvidence::Unverified {
            at: input.context.trigger_at,
            reason: "synthetic_derived".into(),
        },
        received_at: input.context.trigger_at + Duration::days(10),
        provenance: Provenance::Synthetic,
    });
    source.root_hash = w.run.prepared_hash.clone();
    source.content_hash = w.material_hash().unwrap();
    w.source = source.fingerprint().unwrap();
    inv.insert(w.source.clone(), source);
}
pub(crate) fn seal(input: &mut ComparisonLinkInput, inv: &mut Inventory) {
    let w = input.window.as_mut().unwrap();
    counts(w);
    let request = ThemeRunRequest {
        intent_key: "synthetic-links".into(),
        report_id: w.run.report_id,
        context: w.run.context.clone(),
        business_context: w.run.dataset_id.map(|id| ReadContext {
            as_of: w.run.context.as_of,
            mode: w.run.context.mode,
            data_version: id,
            availability_policy_version: "synthetic-v1".into(),
            source_selection_policy_version: "synthetic-v1".into(),
            calendar_version: "synthetic-v1".into(),
            universe_version: "synthetic-v1".into(),
        }),
        rule_version: THEME_RULE_VERSION.into(),
        retry: Default::default(),
    };
    let out = ThemeOutputManifest::new(
        &request,
        &w.observations,
        &w.links,
        w.run.summary.clone().unwrap(),
    )
    .unwrap();
    w.business_hash = out.business_hash;
    w.run.prepared_hash = out.content_hash.clone();
    w.run.content_hash = Some(out.content_hash);
    bind(input, inv);
}
/// Deliberately recompute all local hashes for invalid time/quality inputs: hashes alone are insufficient.
fn forge(input: &mut ComparisonLinkInput, inv: &mut Inventory) {
    let w = input.window.as_mut().unwrap();
    counts(w);
    let observations: BTreeMap<_, _> = w
        .observations
        .iter()
        .map(|o| (o.id.clone(), content_hash(&o.content).unwrap()))
        .collect();
    let links: BTreeMap<_, _> = w
        .links
        .iter()
        .map(|l| (l.id.clone(), content_hash(&l.evidence).unwrap()))
        .collect();
    let root = content_hash(&(
        THEME_RULE_VERSION,
        &w.business_hash,
        &observations,
        &links,
        w.run.summary.as_ref().unwrap(),
    ))
    .unwrap();
    w.run.prepared_hash = root.clone();
    w.run.content_hash = Some(root);
    bind(input, inv);
}
fn compute(input: &ComparisonLinkInput, inv: &Inventory) -> ComparisonLinkFeatures {
    let result = link_features(input, inv, &ComparisonRules::baseline()).unwrap();
    prepared_tests::equivalent(input, inv, &result);
    result
}
fn value(out: &ComparisonLinkFeatures, index: usize, expected: &str) {
    assert_eq!(
        out.cells[index].value,
        ComparisonFeatureValue::Observed {
            value: expected.into()
        }
    );
}
fn missing(out: &ComparisonLinkFeatures, fields: &[usize], reason: &str) {
    for &i in fields {
        assert_eq!(
            out.cells[i].value,
            ComparisonFeatureValue::Missing {
                reason: reason.into()
            }
        );
    }
}
fn original(input: &mut ComparisonLinkInput) {
    let w = input.window.as_ref().unwrap();
    let mut ids = Vec::new();
    let mut members = BTreeSet::new();
    let mut hints = 0;
    for o in &w.observations {
        if o.content.origin() == &input.observation.origin {
            ids.push(o.id.clone());
        }
    }
    for row in &w.links {
        if row.evidence.origin == input.observation.origin {
            if row.evidence.quality == EvidenceQuality::CurrentNameHint {
                hints += 1;
            } else {
                members.insert(row.evidence.security_id.clone());
            }
        }
    }
    input.observation = EpisodeObservation::new(
        input.observation.origin.clone(),
        ids,
        members.into_iter().collect(),
        hints,
        input.context.provenance,
    )
    .unwrap();
}
fn mutate_business(input: &mut ComparisonLinkInput, change: impl Fn(&mut ThemeLinkEvidence)) {
    let w = input.window.as_mut().unwrap();
    for o in &mut w.observations {
        if let ThemeObservation::Business { link } = &mut o.content {
            change(link);
        }
    }
    for row in &mut w.links {
        if row.evidence.link_kind == LinkKind::FundamentalLink {
            change(&mut row.evidence);
        }
    }
}

#[test]
fn comparison_b6_links_typed_pairs_keep_full_polarity_denominators_and_business_members() {
    let (input, inv) = fixture();
    let before = content_hash(&input).unwrap();
    let out = compute(&input, &inv);
    for (i, v) in ["4", "5", "2", "0.75", "0.25", "0.25", "0.25", "0.6", "0.5"]
        .iter()
        .enumerate()
    {
        value(&out, i, v);
    }
    assert_eq!(
        out.types[0].polarities,
        ComparisonLinkPolarities {
            supports: 1,
            refutes: 1,
            conflict: 1,
            uncertain: 1
        }
    );
    assert_eq!(out.types[0].source_hint_rows, 2);
    assert_eq!(out.types[0].matched_hint_rows, 1);
    assert_eq!(out.types[2].source_rows, 4);
    assert_eq!(out.types[2].matched_rows, 3);
    assert_eq!(out.types[2].pairs, 2);
    assert_eq!(out.content_hash, compute(&input, &inv).content_hash);
    assert_eq!(before, content_hash(&input).unwrap());
}

#[test]
fn comparison_b6_links_many_entities_do_not_create_more_associations_or_amplify_support() {
    let (mut input, mut inv) = fixture();
    let w = input.window.as_mut().unwrap();
    let row = w
        .links
        .iter()
        .find(|l| {
            l.evidence.security_id == code(3)
                && l.evidence.quality == EvidenceQuality::ExplicitSecurityCode
        })
        .unwrap()
        .clone();
    for i in 10..110 {
        let mut r = row.clone();
        if let ThemeEvidenceRef::News { entity_index, .. } = &mut r.evidence.evidence {
            *entity_index = i;
        }
        w.links.push(r);
    }
    seal(&mut input, &mut inv);
    let out = compute(&input, &inv);
    value(&out, 0, "4");
    value(&out, 4, "0.25");
    assert_eq!(out.types[0].qualified_rows, 106);
}

#[test]
fn comparison_b6_links_other_origins_remain_distinct_even_for_the_same_security() {
    let (mut input, mut inv) = fixture();
    let w = input.window.as_mut().unwrap();
    let original = w
        .observations
        .iter()
        .find(|o| matches!(o.content, ThemeObservation::News { .. }))
        .unwrap()
        .clone();
    let mut content = original.content.clone();
    if let ThemeObservation::News { observation, .. } = &mut content {
        observation.origin = ThemeOrigin::NewsEvent {
            event_id: hash("another-event"),
        };
        observation.candidate_ordinal = 1;
    }
    let o = ThemeObservationRow::new(content).unwrap();
    let mut e = w
        .links
        .iter()
        .find(|l| {
            l.evidence.security_id == code(3)
                && l.evidence.quality == EvidenceQuality::ExplicitSecurityCode
        })
        .unwrap()
        .evidence
        .clone();
    e.origin = o.content.origin().clone();
    if let ThemeEvidenceRef::News {
        candidate_ordinal, ..
    } = &mut e.evidence
    {
        *candidate_ordinal = 1;
    }
    w.links.push(ThemeLinkRow::new(&o, e).unwrap());
    w.observations.push(o);
    seal(&mut input, &mut inv);
    value(&compute(&input, &inv), 0, "5");
}

#[test]
fn comparison_b6_links_missing_business_is_not_a_complete_zero_and_other_types_remain_usable() {
    let (mut input, mut inv) = fixture();
    let w = input.window.as_mut().unwrap();
    w.links
        .retain(|l| l.evidence.link_kind != LinkKind::FundamentalLink);
    w.observations
        .retain(|o| !matches!(o.content, ThemeObservation::Business { .. }));
    w.run.dataset_id = None;
    w.observed_business_links = None;
    let b = &mut w.run.summary.as_mut().unwrap().business;
    b.status = BusinessProjectionStatus::Unavailable;
    b.dataset_hash = None;
    b.provenance = None;
    b.limitations.push("no_business_source_dataset".into());
    seal(&mut input, &mut inv);
    let out = compute(&input, &inv);
    missing(&out, &[2, 8], "original_business_links_unavailable");
    value(&out, 0, "4");
    value(&out, 1, "5");
    assert_eq!(out.types[2].coverage.expected, None);
    assert_eq!(out.types[2].observed_source_rows, None);
    let w = input.window.as_mut().unwrap();
    w.run.dataset_id = Some(Uuid::from_u128(4));
    w.observed_business_links = Some(0);
    let b = &mut w.run.summary.as_mut().unwrap().business;
    b.status = BusinessProjectionStatus::Complete;
    b.dataset_hash = Some(hash("empty-dataset"));
    b.provenance = Some(Provenance::Synthetic);
    seal(&mut input, &mut inv);
    let out = compute(&input, &inv);
    assert!(matches!(
        out.cells[2].value,
        ComparisonFeatureValue::KnownAbsence { .. }
    ));
    assert!(matches!(
        out.cells[8].value,
        ComparisonFeatureValue::KnownAbsence { .. }
    ));
    assert_eq!(out.types[2].coverage.expected, Some(0));
}

#[test]
fn comparison_b6_links_partial_business_keeps_rows_without_filling_unknown_values() {
    let (input, inv) = fixture();
    for incomplete_evidence in [false, true] {
        let (mut input, mut inv) = (input.clone(), inv.clone());
        let b = &mut input
            .window
            .as_mut()
            .unwrap()
            .run
            .summary
            .as_mut()
            .unwrap()
            .business;
        if incomplete_evidence {
            b.unavailable_evidence_relations = 1;
        } else {
            b.status = BusinessProjectionStatus::Partial;
            b.source_selection_conflicts = 1;
        }
        seal(&mut input, &mut inv);
        let out = compute(&input, &inv);
        missing(&out, &[2, 8], "original_business_links_incomplete");
        assert_eq!(out.types[2].pairs, 2);
        assert_eq!(out.types[2].observed_source_rows, Some(4));
        assert_eq!(out.types[2].coverage.expected, None);
        value(&out, 0, "4");
    }
}

#[test]
fn comparison_b6_links_no_news_mapping_is_distinct_from_no_news_source() {
    let (mut input, mut inv) = fixture();
    let w = input.window.as_mut().unwrap();
    input.observation.origin = w
        .observations
        .iter()
        .find(|o| matches!(o.content, ThemeObservation::Group { .. }))
        .unwrap()
        .content
        .origin()
        .clone();
    w.links
        .retain(|l| l.evidence.link_kind != LinkKind::NewsLink);
    seal(&mut input, &mut inv);
    original(&mut input);
    let out = compute(&input, &inv);
    assert!(matches!(
        out.cells[0].value,
        ComparisonFeatureValue::KnownAbsence { .. }
    ));
    for i in 3..=6 {
        assert!(matches!(
            out.cells[i].value,
            ComparisonFeatureValue::NotApplicable { .. }
        ));
        assert_eq!(
            out.cells[i]
                .encoded_value(&link_feature_definitions()[i])
                .unwrap(),
            Some(Decimal::ZERO)
        );
    }
    input.window.as_mut().unwrap().observed_news_links = None;
    bind(&mut input, &mut inv);
    missing(
        &compute(&input, &inv),
        &[0, 3, 4, 5, 6],
        "original_news_links_unavailable",
    );
}

#[test]
fn comparison_b6_links_current_name_hints_do_not_create_pairs_or_override_original_support() {
    let (input, inv) = fixture();
    let out = compute(&input, &inv);
    value(&out, 4, "0.25");
    assert_eq!(out.types[0].original_quality_rows["current_name_hint"], 1);
    let (mut input, mut inv) = (input, inv);
    let w = input.window.as_mut().unwrap();
    for row in &mut w.links {
        if row.evidence.link_kind == LinkKind::NewsLink {
            row.evidence.quality = EvidenceQuality::CurrentNameHint;
            row.evidence.limitations = vec!["current_names_are_hints".into()];
        }
    }
    input.observation.origin = w
        .observations
        .iter()
        .find(|o| matches!(o.content, ThemeObservation::Group { .. }))
        .unwrap()
        .content
        .origin()
        .clone();
    seal(&mut input, &mut inv);
    original(&mut input);
    let out = compute(&input, &inv);
    assert_eq!(out.types[0].pairs, 0);
    assert!(out.types[0].matched_hint_rows > 0);
    assert!(matches!(
        out.cells[0].value,
        ComparisonFeatureValue::KnownAbsence { .. }
    ));
}

#[test]
fn comparison_b6_links_original_observation_members_and_hint_denominator_cannot_change() {
    let (input, inv) = fixture();
    for case in 0..3 {
        let mut changed = input.clone();
        match case {
            0 => {
                changed.observation.members.pop();
            }
            1 => changed.observation.source_observation_ids = vec![hash("other-id")],
            _ => changed.observation.omitted_name_hints = 0,
        }
        assert_eq!(
            link_features(&changed, &inv, &ComparisonRules::baseline())
                .unwrap_err()
                .field,
            "comparison_link_original_observation"
        );
    }
}

#[test]
fn comparison_b6_links_complete_original_root_rejects_missing_duplicate_and_rehashed_rows() {
    let (input, inv) = fixture();
    for case in 0..6 {
        let (mut changed, mut inv) = (input.clone(), inv.clone());
        let w = changed.window.as_mut().unwrap();
        match case {
            0 => {
                w.links.pop();
            }
            1 => {
                w.observations.pop();
            }
            2 => {
                w.links.swap(0, 1);
            }
            3 => {
                w.links[1] = w.links[0].clone();
            }
            4 => {
                let row = w
                    .links
                    .iter_mut()
                    .find(|r| r.evidence.link_kind == LinkKind::NewsLink)
                    .unwrap();
                row.evidence.support = EvidenceSupport::Supports;
                row.evidence.source_delay_seconds = 1;
                row_ids(w);
            }
            _ => w.observed_news_links = Some(999),
        }
        bind(&mut changed, &mut inv);
        assert!(
            link_features(&changed, &inv, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn comparison_b6_links_future_expired_and_not_yet_effective_rows_fail_even_after_rehash() {
    let (input, inv) = fixture();
    let at = input.context.trigger_at;
    for case in 0..4 {
        let (mut changed, mut inv) = (input.clone(), inv.clone());
        mutate_business(&mut changed, |e| match case {
            0 => {
                e.known_at = TimeEvidence::Unverified {
                    at: at + Duration::microseconds(1),
                    reason: "future".into(),
                }
            }
            1 => e.validity.valid_to = Some(at),
            2 => e.validity.valid_from = at + Duration::microseconds(1),
            _ => {
                e.known_at = TimeEvidence::Missing {
                    reason: "unknown".into(),
                };
                e.observed_at = at + Duration::microseconds(1);
            }
        });
        forge(&mut changed, &mut inv);
        assert!(
            link_features(&changed, &inv, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn comparison_b6_links_exploratory_original_receipt_fallback_and_delay_policy_are_retained() {
    let (mut input, mut inv) = fixture();
    let at = input.context.trigger_at;
    mutate_business(&mut input, |e| {
        e.known_at = TimeEvidence::Missing {
            reason: "unknown_publication".into(),
        };
        e.observed_at = at - Duration::seconds(1);
        e.source_delay_seconds = 31536000;
    });
    seal(&mut input, &mut inv);
    let before = content_hash(&input).unwrap();
    value(&compute(&input, &inv), 2, "2");
    assert_eq!(before, content_hash(&input).unwrap());
    assert!(
        input
            .window
            .as_ref()
            .unwrap()
            .links
            .iter()
            .filter(|l| l.evidence.link_kind == LinkKind::FundamentalLink)
            .all(|l| l.evidence.known_at.at().is_none()
                && l.evidence.source_delay_seconds == 31536000)
    );
}

#[test]
fn comparison_b6_links_unknown_inventory_source_clock_and_unmapped_candidate_never_mean_zero() {
    let (input, inv) = fixture();
    let all = [0, 1, 2, 3, 4, 5, 6, 7, 8];
    let mut changed = input.clone();
    changed.window = None;
    missing(
        &compute(&changed, &inv),
        &all,
        "original_link_window_unavailable",
    );
    let (mut changed, mut map) = (input.clone(), inv.clone());
    changed.window.as_mut().unwrap().complete_inventory = false;
    bind(&mut changed, &mut map);
    missing(
        &compute(&changed, &map),
        &all,
        "original_link_inventory_incomplete",
    );
    let (mut changed, mut map) = (input.clone(), inv.clone());
    let w = changed.window.as_mut().unwrap();
    let mut source = map.remove(&w.source).unwrap();
    source.known_at = TimeEvidence::Missing {
        reason: "unknown_derived_time".into(),
    };
    w.source = source.fingerprint().unwrap();
    map.insert(w.source.clone(), source);
    missing(&compute(&changed, &map), &all, "link_source_time_unknown");
    let (mut changed, mut map) = (input, inv);
    let w = changed.window.as_mut().unwrap();
    w.links
        .retain(|l| l.evidence.origin != changed.observation.origin);
    seal(&mut changed, &mut map);
    original(&mut changed);
    assert!(changed.observation.members.is_empty());
    missing(
        &compute(&changed, &map),
        &all,
        "link_target_members_missing",
    );
}

#[test]
fn comparison_b6_links_group_quality_and_business_observation_cannot_be_laundered() {
    let (input, inv) = fixture();
    for case in 0..3 {
        let (mut changed, mut inv) = (input.clone(), inv.clone());
        let w = changed.window.as_mut().unwrap();
        match case {
            0 => {
                w.links
                    .iter_mut()
                    .find(|l| l.evidence.quality == EvidenceQuality::UnvalidatedGroup)
                    .unwrap()
                    .evidence
                    .quality = EvidenceQuality::PassedRegisteredNull
            }
            1 => {
                w.links
                    .iter_mut()
                    .find(|l| l.evidence.link_kind == LinkKind::FundamentalLink)
                    .unwrap()
                    .evidence
                    .support = EvidenceSupport::Refutes
            }
            _ => {
                let o = w
                    .observations
                    .iter_mut()
                    .find(|o| matches!(o.content, ThemeObservation::News { .. }))
                    .unwrap();
                if let ThemeObservation::News { observation, .. } = &mut o.content {
                    observation.event_kind = None;
                }
            }
        }
        forge(&mut changed, &mut inv);
        assert!(
            link_features(&changed, &inv, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn comparison_b6_links_source_root_context_provenance_and_capacity_are_binding() {
    let (input, inv) = fixture();
    for case in 0..5 {
        let (mut changed, mut inv) = (input.clone(), inv.clone());
        let w = changed.window.as_mut().unwrap();
        let mut source = inv.remove(&w.source).unwrap();
        match case {
            0 => source.root_hash = hash("wrong-original-root"),
            1 => source.content_hash = hash("wrong-body"),
            2 => source.family = ResearchFeatureFamily::News,
            3 => source.source_as_of += Duration::seconds(1),
            _ => source.provenance = Provenance::Source,
        }
        w.source = source.fingerprint().unwrap();
        inv.insert(w.source.clone(), source);
        assert!(
            link_features(&changed, &inv, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
    let mut changed = input;
    changed.window.as_mut().unwrap().run.expected_links = 100001;
    assert_eq!(
        link_features(&changed, &inv, &ComparisonRules::baseline())
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
}

#[test]
fn comparison_b6_links_mention_and_trading_support_cannot_be_invented_after_rehash() {
    let (input, inv) = fixture();
    for kind in [LinkKind::NewsLink, LinkKind::TradingLink] {
        for support in [EvidenceSupport::Supports, EvidenceSupport::Refutes] {
            let (mut changed, mut inv) = (input.clone(), inv.clone());
            changed
                .window
                .as_mut()
                .unwrap()
                .links
                .iter_mut()
                .find(|l| {
                    l.evidence.link_kind == kind
                        && (kind == LinkKind::TradingLink
                            || matches!(
                                l.evidence.evidence,
                                ThemeEvidenceRef::News {
                                    fact_index: None,
                                    ..
                                }
                            ))
                })
                .unwrap()
                .evidence
                .support = support;
            forge(&mut changed, &mut inv);
            assert!(
                link_features(&changed, &inv, &ComparisonRules::baseline()).is_err(),
                "invented {kind:?} {support:?}"
            );
        }
    }
}

#[test]
fn comparison_b6_links_unfinished_null_is_known_discovery_but_unavailable_discovery_is_missing() {
    let (mut input, mut inv) = fixture();
    let w = input.window.as_mut().unwrap();
    for row in &mut w.observations {
        if let ThemeObservation::Group { observation, .. } = &mut row.content {
            observation.statistical_status = "unvalidated_candidate".into();
        }
    }
    for row in &mut w.links {
        if row.evidence.link_kind == LinkKind::TradingLink {
            row.evidence.quality = EvidenceQuality::UnvalidatedGroup;
        }
    }
    let market = &mut w.run.summary.as_mut().unwrap().market;
    market.status = MarketProjectionStatus::Partial;
    market.null_status = "not_evaluated".into();
    seal(&mut input, &mut inv);
    let out = compute(&input, &inv);
    value(&out, 1, "5");
    value(&out, 7, "0");
    assert_eq!(out.types[1].coverage.expected, Some(6));
    assert_eq!(out.types[1].original_quality_rows["unvalidated_group"], 5);

    let w = input.window.as_mut().unwrap();
    w.observations
        .retain(|o| !matches!(o.content, ThemeObservation::Group { .. }));
    w.links
        .retain(|l| l.evidence.link_kind != LinkKind::TradingLink);
    w.observed_trading_links = None;
    let market = &mut w.run.summary.as_mut().unwrap().market;
    market.status = MarketProjectionStatus::Unavailable;
    market.graph_status = "graph_capacity_exceeded".into();
    seal(&mut input, &mut inv);
    let out = compute(&input, &inv);
    missing(&out, &[1, 7], "original_trading_links_unavailable");
    assert_eq!(out.types[1].coverage.expected, None);
    value(&out, 0, "4");
    value(&out, 2, "2");

    let w = input.window.as_mut().unwrap();
    w.observed_trading_links = Some(0);
    let market = &mut w.run.summary.as_mut().unwrap().market;
    market.status = MarketProjectionStatus::Complete;
    market.graph_status = "complete".into();
    market.null_status = "complete".into();
    seal(&mut input, &mut inv);
    let out = compute(&input, &inv);
    assert!(matches!(
        out.cells[1].value,
        ComparisonFeatureValue::KnownAbsence { .. }
    ));
    assert!(matches!(
        out.cells[7].value,
        ComparisonFeatureValue::NotApplicable { .. }
    ));
    assert_eq!(out.types[1].coverage.expected, Some(0));
}

#[test]
fn comparison_b6_links_repeated_event_observations_keep_all_rows_without_extra_pairs() {
    let (mut input, mut inv) = fixture();
    let before = compute(&input, &inv);
    let w = input.window.as_mut().unwrap();
    let first = w
        .observations
        .iter()
        .find(|o| matches!(o.content, ThemeObservation::News { .. }))
        .unwrap()
        .clone();
    let mut content = first.content.clone();
    if let ThemeObservation::News { observation, .. } = &mut content {
        observation.candidate_ordinal = 1;
        observation.anchor_evidence_id = Uuid::from_u128(999);
    }
    let repeated = ThemeObservationRow::new(content).unwrap();
    let added: Vec<_> = w
        .links
        .iter()
        .filter(|l| l.observation_id == first.id)
        .map(|l| {
            let mut e = l.evidence.clone();
            if let ThemeEvidenceRef::News {
                candidate_ordinal,
                anchor_evidence_id,
                ..
            } = &mut e.evidence
            {
                *candidate_ordinal = 1;
                *anchor_evidence_id = Uuid::from_u128(999);
            }
            ThemeLinkRow::new(&repeated, e).unwrap()
        })
        .collect();
    w.links.extend(added);
    w.observations.push(repeated);
    row_ids(w);
    original(&mut input);
    seal(&mut input, &mut inv);
    let after = compute(&input, &inv);
    assert_eq!(input.observation.source_observation_ids.len(), 2);
    assert_eq!(input.observation.omitted_name_hints, 4);
    assert_eq!(after.types[0].source_rows, 16);
    assert_eq!(after.types[0].qualified_rows, 12);
    assert_eq!(after.types[0].pairs, before.types[0].pairs);
    assert_eq!(after.types[0].polarities, before.types[0].polarities);
    assert_ne!(
        after.types[0].matching_rows_hash,
        before.types[0].matching_rows_hash
    );
    for (a, b) in after.cells.iter().zip(&before.cells) {
        assert_eq!(a.value, b.value);
    }
}
