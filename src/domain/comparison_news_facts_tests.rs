//! Synthetic articles pass through the actual M1 parser/entity mapping and M2 projection.
use super::*;
use crate::domain::{
    news_entities::{EntityDictionary, EntityName},
    news_events::discover,
    news_input::{Article, NewsReference},
    news_result::{ArticleEvidence, CandidateContent},
    news_rules::{EventKind, NewsRules},
    news_similarity::map_candidates,
    news_text::ArticleObservation,
    time::{Mode, TimeEvidence},
};
use chrono::Duration;

fn fixture(
    body: Option<&str>,
    title: &str,
    kind: Option<EventKind>,
    dictionary: Option<EntityDictionary>,
) -> ComparisonNewsFactInput {
    let published: DateTime<Utc> = "2026-11-17T06:00:00Z".parse().unwrap();
    let received = published + Duration::days(10);
    let as_of = published + Duration::hours(1);
    let article = Article {
        public_id: "synthetic-news-1".into(),
        source: "synthetic".into(),
        source_item_id: "synthetic-news-1".into(),
        published_at: published,
        title: Some(title.into()),
        content: body.map(str::to_owned),
        source_url: None,
    };
    let input = vec![ArticleObservation {
        input_unit_id: Uuid::from_u128(1),
        member_ordinal: 0,
        first_read_at: received,
        eligible_at: published,
        reference: NewsReference {
            key: article.key(),
            source_content_hash: article.fingerprint().unwrap(),
        },
        article: article.clone(),
    }];
    let dictionary = dictionary.unwrap_or(EntityDictionary {
        version: "synthetic-empty".into(),
        observed_at: received,
        entries: vec![],
    });
    let mapped = map_candidates(
        &input,
        discover(&input, &NewsRules::baseline()).unwrap(),
        &dictionary,
        Mode::Exploratory,
        as_of,
    )
    .unwrap();
    let selected = mapped
        .iter()
        .find(|c| c.candidate.kind == kind)
        .unwrap_or_else(|| panic!("expected kind {kind:?} for {body:?} / {title}"));
    let candidate = StoredCandidate {
        ordinal: 0,
        event_id: selected.candidate.proposed_event_id.clone(),
        member_count: 1,
        content: CandidateContent::from_candidate(selected, &input).unwrap(),
        anchor: ArticleEvidence {
            id: Uuid::from_u128(2),
            input_unit_id: input[0].input_unit_id,
            member_ordinal: 0,
            source: article.source.clone(),
            public_id: article.public_id.clone(),
            source_content_hash: article.fingerprint().unwrap(),
            published_at: published,
            first_read_at: received,
            title_only: article.title_only(),
            title_excerpt: title.into(),
            source_url: None,
        },
    };
    let report_id = Uuid::from_u128(3);
    ComparisonNewsFactInput {
        context: ComparisonFeatureContext {
            trigger_at: as_of,
            mode: Mode::Exploratory,
            provenance: Provenance::Synthetic,
        },
        report_id,
        report_as_of: as_of,
        projection: project_news_candidate(report_id, as_of, Mode::Exploratory, &candidate)
            .unwrap(),
        candidate,
        source: ComparisonSourceReference {
            family: ResearchFeatureFamily::News,
            source_key: "synthetic-original-report-news".into(),
            root_hash: content_hash(&"synthetic-report-root").unwrap(),
            content_hash: content_hash(&"synthetic-original-news-body").unwrap(),
            source_as_of: as_of,
            known_at: TimeEvidence::Unverified {
                at: as_of,
                reason: "synthetic_sealed_derivation".into(),
            },
            received_at: received,
            provenance: Provenance::Synthetic,
        },
    }
}
fn input(body: &str, kind: EventKind) -> ComparisonNewsFactInput {
    fixture(Some(body), "合成公告", Some(kind), None)
}
fn compute(input: &ComparisonNewsFactInput) -> ComparisonNewsInterpretation {
    interpret_news_facts(input, &ComparisonRules::baseline()).unwrap()
}
fn only(result: &ComparisonNewsInterpretation) -> &ComparisonNewsSecurityFacts {
    assert_eq!(result.securities.len(), 1);
    &result.securities[0]
}
fn refresh(input: &mut ComparisonNewsFactInput) {
    input.projection = project_news_candidate(
        input.report_id,
        input.report_as_of,
        input.context.mode,
        &input.candidate,
    )
    .unwrap();
}

#[test]
fn comparison_b4_fact_order_is_quantified_original_statement_not_price_prediction() {
    let input = input("000001.SZ签订订单1.25亿元。", EventKind::Order);
    let before = serde_json::to_vec(&input).unwrap();
    let result = compute(&input);
    let row = only(&result);
    assert_eq!(row.security_id, "TEST.000001.SZ");
    assert!(row.concrete_reported_fact);
    assert_eq!(row.direction, ComparisonNewsDirection::Positive);
    assert_eq!(row.facts[0].quote, "000001.SZ签订订单1.25亿元。");
    assert_eq!(row.facts[0].rule_matches[0].rule, "reported_new_order");
    assert!(
        row.reasons
            .contains(&"reported_statement_not_verified_business_fact".into())
    );
    assert!(
        row.reasons
            .contains(&"direction_is_not_price_effect".into())
    );
    assert_eq!(
        result.candidate_hash,
        content_hash(&input.candidate).unwrap()
    );
    assert_eq!(
        result.projection_hash,
        content_hash(&input.projection).unwrap()
    );
    assert_eq!(result, compute(&input));
    assert_eq!(before, serde_json::to_vec(&input).unwrap());
}

#[test]
fn comparison_b4_fact_earnings_direction_uses_metric_and_exact_signed_percent_not_support_flag() {
    use ComparisonNewsDirection::*;
    for (body, expected) in [
        ("000001.SZ净利润同比增长10%。", Positive),
        ("000001.SZ净利润同比增长-10%。", Negative),
        ("000001.SZ营收数据显示营业收入同比下降5%。", Negative),
        ("000001.SZ净利润亏损同比收窄20%。", Positive),
        ("000001.SZ净利润亏损同比扩大20%。", Negative),
        ("000001.SZ净利润同比下降-5%。", Positive),
        ("000001.SZ净利润同比增长0%。", Unknown),
        ("000001.SZ净利润同比增长3个百分点。", Unknown),
        ("000001.SZ营收同比增长10%-20%。", Unknown),
    ] {
        let input = input(body, EventKind::Earnings);
        assert!(
            input
                .projection
                .links
                .iter()
                .all(|l| l.support == crate::domain::theme_evidence::EvidenceSupport::Supports)
        );
        let result = compute(&input);
        assert_eq!(only(&result).direction, expected, "{body}");
    }
}

#[test]
fn comparison_b4_fact_mixed_metrics_and_unknown_facts_are_not_dropped() {
    let mixed = input(
        "000001.SZ净利润同比增长10%；000001.SZ营收同比下降5%。",
        EventKind::Earnings,
    );
    let result = compute(&mixed);
    assert_eq!(only(&result).direction, ComparisonNewsDirection::Mixed);
    assert_eq!(only(&result).facts.len(), 2);
    let uncertain = input(
        "000001.SZ净利润同比增长10%；000001.SZ预计营收同比增长5%。",
        EventKind::Earnings,
    );
    let result = compute(&uncertain);
    let row = only(&result);
    assert_eq!(row.direction, ComparisonNewsDirection::Unknown);
    assert_eq!(row.facts.len(), 2);
    assert!(
        row.facts
            .iter()
            .any(|f| f.direction == ComparisonNewsDirection::Positive)
    );
    assert!(
        row.facts
            .iter()
            .any(|f| f.direction == ComparisonNewsDirection::Unknown)
    );
    assert!(row.concrete_reported_fact);
    let mixed = input(
        "000001.SZ净利润同比增长10%且营收同比下降5%。",
        EventKind::Earnings,
    );
    assert_eq!(
        only(&compute(&mixed)).direction,
        ComparisonNewsDirection::Mixed
    );
    // A known positive metric cannot hide another percentage outside registered semantics.
    let partial = input(
        "000001.SZ净利润同比增长10%且现金流同比下降5%。",
        EventKind::Earnings,
    );
    let partial = compute(&partial);
    assert_eq!(only(&partial).direction, ComparisonNewsDirection::Unknown);
    assert!(!only(&partial).facts[0].rule_matches.is_empty());
    let zero = input(
        "000001.SZ净利润同比增长10%且营收同比增长0%。",
        EventKind::Earnings,
    );
    assert_eq!(
        only(&compute(&zero)).direction,
        ComparisonNewsDirection::Unknown
    );
    let order = input("000001.SZ签订订单0至2亿元。", EventKind::Order);
    assert_eq!(
        only(&compute(&order)).direction,
        ComparisonNewsDirection::Unknown
    );
    let compound = input("000001.SZ取消订单1亿元并签订订单2亿元。", EventKind::Order);
    assert_eq!(
        only(&compute(&compound)).direction,
        ComparisonNewsDirection::Unknown
    );
}

#[test]
fn comparison_b4_fact_plans_negation_counterfactuals_and_missing_amount_are_unknown() {
    for body in [
        "000001.SZ拟签订订单1亿元。",
        "000001.SZ预计签订订单1亿元。",
        "000001.SZ否认签订订单1亿元。",
        "000001.SZ并非不存在订单1亿元。",
        "如果000001.SZ中标订单1亿元。",
        "000001.SZ未获中标订单1亿元。",
        "000001.SZ拒绝签订订单1亿元。",
        "000001.SZ签订订单。",
        "000001.SZ签订订单一亿元。",
    ] {
        let result = compute(&input(body, EventKind::Order));
        assert_eq!(
            only(&result).direction,
            ComparisonNewsDirection::Unknown,
            "{body}"
        );
        assert!(!only(&result).concrete_reported_fact, "{body}");
    }
}

#[test]
fn comparison_b4_fact_reported_forecast_does_not_become_realized_earnings() {
    for body in [
        "000001.SZ业绩预告净利润同比增长10%。",
        "000001.SZ预测净利润同比增长10%。",
    ] {
        let input = input(body, EventKind::Earnings);
        assert_eq!(input.candidate.content.facts[0].fact.status, "reported");
        let result = compute(&input);
        assert!(!only(&result).concrete_reported_fact, "{body}");
        assert_eq!(
            only(&result).direction,
            ComparisonNewsDirection::Unknown,
            "{body}"
        );
    }
}

#[test]
fn comparison_b4_fact_realized_cancellation_and_profit_transition_have_explicit_evidence() {
    for (body, kind, direction) in [
        (
            "000001.SZ取消订单1亿元。",
            EventKind::Order,
            ComparisonNewsDirection::Negative,
        ),
        (
            "000001.SZ终止合同2亿元。",
            EventKind::Order,
            ComparisonNewsDirection::Negative,
        ),
        (
            "000001.SZ净利润扭亏为盈1亿元。",
            EventKind::Earnings,
            ComparisonNewsDirection::Positive,
        ),
        (
            "000001.SZ净利润由盈转亏1亿元。",
            EventKind::Earnings,
            ComparisonNewsDirection::Negative,
        ),
    ] {
        let result = compute(&input(body, kind));
        assert!(only(&result).concrete_reported_fact, "{body}");
        assert_eq!(only(&result).direction, direction, "{body}");
    }
}

#[test]
fn comparison_b4_fact_concreteness_is_independent_of_direction_and_never_uses_event_kind_alone() {
    let result = compute(&input(
        "000001.SZ投产产能10万吨。",
        EventKind::CapacityProduct,
    ));
    assert!(only(&result).concrete_reported_fact);
    assert_eq!(only(&result).direction, ComparisonNewsDirection::Unknown);
    let result = compute(&input(
        "000001.SZ发布监管政策处罚1亿元。",
        EventKind::PolicyRegulation,
    ));
    assert!(!only(&result).concrete_reported_fact);
    assert_eq!(only(&result).direction, ComparisonNewsDirection::Unknown);
    // M4 does not invent a fact the original M1 classification never extracted.
    let unclassified = fixture(
        Some("000001.SZ营业收入同比下降5%。"),
        "合成报道",
        None,
        None,
    );
    let result = compute(&unclassified);
    assert!(only(&result).facts.is_empty());
    assert_eq!(only(&result).direction, ComparisonNewsDirection::Unknown);
}

#[test]
fn comparison_b4_fact_title_truncated_excerpt_and_unclassified_mentions_stay_unknown() {
    let title = fixture(None, "000001.SZ签订订单1亿元", Some(EventKind::Order), None);
    assert_eq!(
        only(&compute(&title)).direction,
        ComparisonNewsDirection::Unknown
    );
    assert!(!only(&compute(&title)).concrete_reported_fact);
    let long = format!("000001.SZ签订订单1亿元{}。", "补充背景".repeat(100));
    let long = input(&long, EventKind::Order);
    assert_ne!(
        long.candidate.content.facts[0].quote_span,
        long.candidate.content.facts[0].fact.evidence
    );
    let result = compute(&long);
    assert!(
        only(&result).facts[0]
            .reasons
            .contains(&"fact_excerpt_truncated".into())
    );
    assert_eq!(only(&result).direction, ComparisonNewsDirection::Unknown);
    let unknown = fixture(Some("000001.SZ今日举行活动。"), "合成报道", None, None);
    let result = compute(&unknown);
    assert!(only(&result).facts.is_empty());
    assert_eq!(only(&result).direction, ComparisonNewsDirection::Unknown);
}

#[test]
fn comparison_b4_fact_multiple_companies_cannot_share_attributed_positive_fact() {
    let result = compute(&input(
        "000001.SZ与000002.SZ签订订单1亿元。",
        EventKind::Order,
    ));
    assert_eq!(result.securities.len(), 2);
    assert!(
        result
            .securities
            .iter()
            .all(|s| !s.concrete_reported_fact && s.direction == ComparisonNewsDirection::Unknown)
    );
    assert!(result.securities.iter().all(|s| {
        s.facts[0]
            .reasons
            .contains(&"multiple_companies_in_fact".into())
    }));
    let result = compute(&input(
        "000001.SZ签订订单1亿元；000002.SZ取消订单2亿元。",
        EventKind::Order,
    ));
    assert_eq!(
        result.securities[0].direction,
        ComparisonNewsDirection::Positive
    );
    assert_eq!(
        result.securities[1].direction,
        ComparisonNewsDirection::Negative
    );
}

#[test]
fn comparison_b4_fact_historical_name_current_hint_and_ambiguous_mapping_stay_distinct() {
    let at: DateTime<Utc> = "2026-11-16T06:00:00Z".parse().unwrap();
    let entry = |security: &str, historical: bool| EntityName {
        security_id: security.into(),
        names: vec!["无锡合成公司".into()],
        known_at: at,
        valid_from: historical.then_some(at),
        valid_to: None,
        historical_verified: historical,
        evidence: "synthetic".into(),
    };
    for (entries, direction, ambiguous) in [
        (
            vec![entry("000001.SZ", true)],
            ComparisonNewsDirection::Positive,
            false,
        ),
        (
            vec![entry("000001.SZ", false)],
            ComparisonNewsDirection::Unknown,
            false,
        ),
        (
            vec![entry("000001.SZ", false), entry("000002.SZ", false)],
            ComparisonNewsDirection::Unknown,
            true,
        ),
    ] {
        let dictionary = EntityDictionary {
            version: "synthetic-names".into(),
            observed_at: at,
            entries,
        };
        let input = fixture(
            Some("无锡合成公司签订订单1亿元。"),
            "合成公告",
            Some(EventKind::Order),
            Some(dictionary),
        );
        let result = compute(&input);
        if ambiguous {
            assert!(result.securities.is_empty());
            assert_eq!(
                result.ambiguous_security_ids,
                ["TEST.000001.SZ", "TEST.000002.SZ"]
            );
            assert_eq!(result.unmapped_facts, 1);
        } else {
            assert_eq!(only(&result).direction, direction);
        }
    }
}

#[test]
fn comparison_b4_fact_corrupt_original_projection_or_numeric_evidence_is_rejected() {
    let original = input("000001.SZ净利润同比增长10%。", EventKind::Earnings);
    let mut modified = original.clone();
    modified.projection.links[0].support = crate::domain::theme_evidence::EvidenceSupport::Refutes;
    assert_eq!(
        interpret_news_facts(&modified, &ComparisonRules::baseline())
            .unwrap_err()
            .field,
        "comparison_news_original_projection"
    );
    for case in 0..3 {
        let mut modified = original.clone();
        let mention = modified.candidate.content.facts[0]
            .fact
            .numbers
            .mentions
            .iter_mut()
            .find(|m| m.unit.as_deref() == Some("percent"))
            .unwrap();
        match case {
            0 => mention.value = Some("20".into()),
            1 => mention.raw = "20%".into(),
            _ => mention.span.start += 1,
        }
        refresh(&mut modified);
        assert_eq!(
            interpret_news_facts(&modified, &ComparisonRules::baseline())
                .unwrap_err()
                .field,
            "comparison_news_numeric_evidence"
        );
    }
}

#[test]
fn comparison_b4_fact_future_context_and_unknown_time_do_not_upgrade_validity() {
    let original = input("000001.SZ签订订单1亿元。", EventKind::Order);
    for case in 0..5 {
        let mut modified = original.clone();
        match case {
            0 => {
                modified.source.known_at = TimeEvidence::Trusted {
                    at: modified.context.trigger_at + Duration::microseconds(1),
                    evidence: "synthetic_future".into(),
                }
            }
            1 => modified.source.source_as_of += Duration::microseconds(1),
            2 => modified.source.received_at -= Duration::microseconds(1),
            3 => modified.source.family = ResearchFeatureFamily::MarketProxy,
            _ => {
                modified.candidate.anchor.published_at =
                    modified.report_as_of + Duration::microseconds(1)
            }
        }
        assert!(
            interpret_news_facts(&modified, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
    let mut modified = original;
    modified.source.known_at = TimeEvidence::Missing {
        reason: "synthetic_unknown".into(),
    };
    let result = compute(&modified);
    assert_eq!(only(&result).direction, ComparisonNewsDirection::Unknown);
    assert!(!only(&result).concrete_reported_fact);
}

#[test]
fn comparison_b4_fact_registered_input_budget_precedes_projection_work() {
    let mut input = input("000001.SZ签订订单1亿元。", EventKind::Order);
    input.candidate.content.business_signature =
        "x".repeat(ComparisonRules::baseline().maximum_sample_bytes + 1);
    assert_eq!(
        interpret_news_facts(&input, &ComparisonRules::baseline())
            .unwrap_err()
            .code,
        "capacity_exceeded"
    );
}
