//! Synthetic windows use the real M1 discovery/mapping and frozen M2 projection.
use super::*;
use crate::domain::{
    comparison_features::ComparisonFeatureContext,
    episode_contract::EpisodeObservation,
    news_entities::{EntityDictionary, EntityName},
    news_events::discover,
    news_input::{Article, NewsReadRequest, NewsReference},
    news_result::{ArticleEvidence, CandidateContent, StoredCandidate},
    news_rules::NewsRules,
    news_similarity::map_candidates,
    news_text::ArticleObservation,
    theme_news::project_news_candidate,
    time::{Mode, TimeEvidence},
};
use chrono::Duration;

type Inventory = BTreeMap<String, ComparisonSourceReference>;
#[path = "comparison_news_prepared_tests.rs"]
mod prepared_tests;
fn fixture(bodies: &[&str]) -> (ComparisonNewsInput, Inventory) {
    fixture_with_names(bodies, vec![])
}
fn fixture_with_names(bodies: &[&str], names: Vec<EntityName>) -> (ComparisonNewsInput, Inventory) {
    let as_of: DateTime<Utc> = "2026-11-17T07:00:00Z".parse().unwrap();
    fixture_at(bodies, names, as_of)
}
pub(crate) fn fixture_at(
    bodies: &[&str],
    names: Vec<EntityName>,
    as_of: DateTime<Utc>,
) -> (ComparisonNewsInput, Inventory) {
    let from = as_of - Duration::hours(24);
    let received = as_of + Duration::days(10);
    let report_id = Uuid::from_u128(1);
    let unit_id = Uuid::from_u128(2);
    let mut original = Vec::new();
    let mut articles = Vec::new();
    for (i, body) in bodies.iter().enumerate() {
        let article = Article {
            public_id: format!("synthetic-{i:05}"),
            source: "synthetic".into(),
            source_item_id: format!("synthetic-{i:05}"),
            published_at: as_of - Duration::hours(2) + Duration::seconds(i as i64),
            title: Some("合成公告".into()),
            content: Some((*body).into()),
            source_url: None,
        };
        articles.push(ArticleEvidence {
            id: Uuid::from_u128(100 + i as u128),
            input_unit_id: unit_id,
            member_ordinal: i,
            source: article.source.clone(),
            public_id: article.public_id.clone(),
            source_content_hash: article.fingerprint().unwrap(),
            published_at: article.published_at,
            first_read_at: received,
            title_only: false,
            title_excerpt: "合成公告".into(),
            source_url: None,
        });
        original.push(ArticleObservation {
            input_unit_id: unit_id,
            member_ordinal: i,
            first_read_at: received,
            eligible_at: article.published_at,
            reference: NewsReference {
                key: article.key(),
                source_content_hash: article.fingerprint().unwrap(),
            },
            article,
        });
    }
    let mapped = map_candidates(
        &original,
        discover(&original, &NewsRules::baseline()).unwrap(),
        &EntityDictionary {
            version: "synthetic-window".into(),
            observed_at: received,
            entries: names,
        },
        Mode::Exploratory,
        as_of,
    )
    .unwrap();
    let candidates: Vec<_> = mapped
        .iter()
        .enumerate()
        .map(|(ordinal, row)| {
            let candidate = StoredCandidate {
                ordinal,
                event_id: row.candidate.proposed_event_id.clone(),
                member_count: row.candidate.members.len(),
                content: CandidateContent::from_candidate(row, &original).unwrap(),
                anchor: articles[row.candidate.anchor].clone(),
            };
            let mut article_ids: Vec<_> = row
                .candidate
                .members
                .iter()
                .map(|i| articles[*i].id)
                .collect();
            article_ids.sort();
            ComparisonNewsWindowCandidate {
                projection: project_news_candidate(report_id, as_of, Mode::Exploratory, &candidate)
                    .unwrap(),
                candidate,
                article_ids,
            }
        })
        .collect();
    let source = ComparisonSourceReference {
        family: ResearchFeatureFamily::News,
        source_key: "synthetic-original-window".into(),
        root_hash: content_hash(&"synthetic-report-root").unwrap(),
        content_hash: content_hash(&"synthetic-window-body").unwrap(),
        source_as_of: as_of,
        known_at: TimeEvidence::Unverified {
            at: as_of,
            reason: "synthetic_original_derivation".into(),
        },
        received_at: received,
        provenance: Provenance::Synthetic,
    };
    let hash = source.fingerprint().unwrap();
    (
        ComparisonNewsInput {
            context: ComparisonFeatureContext {
                trigger_at: as_of,
                mode: Mode::Exploratory,
                provenance: Provenance::Synthetic,
            },
            report_id,
            observation: EpisodeObservation::new(
                ThemeOrigin::MarketGroup {
                    group_id: content_hash(&"synthetic-group").unwrap(),
                },
                vec![content_hash(&"synthetic-observation").unwrap()],
                vec!["TEST.000001.SZ".into()],
                0,
                Provenance::Synthetic,
            )
            .unwrap(),
            window: Some(ComparisonNewsWindow {
                report_id,
                news_run_id: Uuid::from_u128(3),
                as_of,
                from,
                to: as_of,
                complete_scan: true,
                scans: vec![ComparisonNewsScan {
                    unit_id,
                    request: NewsReadRequest {
                        as_of,
                        from,
                        to: as_of,
                    },
                    scanned: articles.len(),
                    accepted: articles.len(),
                    rejected: 0,
                }],
                expected_articles: articles.len(),
                expected_candidates: candidates.len(),
                articles,
                candidates,
                similarity_status: "complete".into(),
                source: hash.clone(),
            }),
        },
        BTreeMap::from([(hash, source)]),
    )
}
fn compute(input: &ComparisonNewsInput, inventory: &Inventory) -> ComparisonNewsFeatures {
    news_features(input, inventory, &ComparisonRules::baseline()).unwrap()
}
fn observed(output: &ComparisonNewsFeatures, index: usize, expected: &str) {
    assert_eq!(
        output.cells[index].value,
        ComparisonFeatureValue::Observed {
            value: expected.into()
        }
    );
}
fn missing(output: &ComparisonNewsFeatures, expected: &str) {
    assert!(output.cells.iter().all(|c| c.value
        == ComparisonFeatureValue::Missing {
            reason: expected.into()
        }));
}
fn refresh(window: &mut ComparisonNewsWindow) {
    for row in &mut window.candidates {
        row.projection = project_news_candidate(
            window.report_id,
            window.as_of,
            Mode::Exploratory,
            &row.candidate,
        )
        .unwrap();
    }
}
fn source_change(
    input: &mut ComparisonNewsInput,
    inventory: &mut Inventory,
    change: impl FnOnce(&mut ComparisonSourceReference),
) {
    let window = input.window.as_mut().unwrap();
    let mut source = inventory.remove(&window.source).unwrap();
    change(&mut source);
    window.source = source.fingerprint().unwrap();
    inventory.insert(window.source.clone(), source);
}
fn news_origin(input: &mut ComparisonNewsInput, event_id: String) {
    let w = input.window.as_ref().unwrap();
    let mut ids = BTreeSet::new();
    let mut members = BTreeSet::new();
    let mut hints = 0;
    for row in w
        .candidates
        .iter()
        .filter(|r| r.candidate.event_id == event_id)
    {
        ids.insert(
            ThemeObservationRow::new(ThemeObservation::News {
                news_run_id: w.news_run_id,
                observation: row.projection.observation.clone(),
            })
            .unwrap()
            .id,
        );
        for link in &row.projection.links {
            if link.quality == EvidenceQuality::CurrentNameHint {
                hints += 1;
            } else {
                members.insert(format!("TEST.{}", link.security_id));
            }
        }
    }
    input.observation = EpisodeObservation::new(
        ThemeOrigin::NewsEvent { event_id },
        ids.into_iter().collect(),
        members.into_iter().collect(),
        hints,
        Provenance::Synthetic,
    )
    .unwrap();
}

#[test]
fn comparison_b4_window_all_event_directions_share_the_complete_denominator() {
    let (input, inv) = fixture(&[
        "000001.SZ签订订单1亿元。",
        "000001.SZ净利润同比下降5%。",
        "000001.SZ净利润同比增长10%；000001.SZ营收同比下降5%。",
        "000001.SZ投产产能10万吨。",
        "000001.SZ开展专题交流。",
    ]);
    let before = serde_json::to_vec(&input).unwrap();
    let out = compute(&input, &inv);
    assert_eq!(out.counts.related_events, 5);
    assert_eq!(out.counts.related_article_groups, 5);
    assert_eq!(out.counts.concrete_events, 4);
    assert_eq!(out.counts.unknown_events, 2);
    for (i, value) in ["5", "5", "0.8", "0.2", "0.2", "0.2", "0.4", "1", "7196"]
        .iter()
        .enumerate()
    {
        observed(&out, i, value);
    }
    assert_eq!(out.counts.unclassified_candidates, 1);
    assert!(out.cells.iter().all(|c| c.coverage
        == ComparisonFeatureCoverage {
            covered: 5,
            expected: Some(5)
        }));
    assert_eq!(out, compute(&input, &inv));
    assert_eq!(before, serde_json::to_vec(&input).unwrap());
}

#[test]
fn comparison_b4_window_one_hundred_reposts_do_not_inflate_events_or_reset_age() {
    let (input, inv) = fixture(&vec!["000001.SZ签订订单1亿元。"; 100]);
    let out = compute(&input, &inv);
    assert_eq!(out.counts.related_events, 1);
    assert_eq!(out.counts.related_candidates, 1);
    assert_eq!(out.counts.related_article_groups, 1);
    assert_eq!(out.counts.related_source_articles, 100);
    observed(&out, 8, "7200");
    assert_eq!(out.events[0].original_articles, 100);
}

#[test]
fn comparison_b4_window_multiple_event_types_share_articles_but_unclassified_groups_do_not() {
    let (input, inv) = fixture(&["000001.SZ签订订单1亿元；000001.SZ净利润同比增长10%。"]);
    let out = compute(&input, &inv);
    assert_eq!(out.counts.related_events, 2);
    assert_eq!(out.counts.related_article_groups, 1);
    assert_eq!(out.counts.related_source_articles, 1);
    let (input, inv) = fixture(&["000001.SZ举办交流会议。", "000001.SZ出席行业展会。"]);
    let w = input.window.as_ref().unwrap();
    assert_eq!(
        w.candidates[0].candidate.content.business_signature,
        w.candidates[1].candidate.content.business_signature
    );
    let out = compute(&input, &inv);
    assert_eq!(out.counts.related_events, 2);
    assert_eq!(out.counts.related_article_groups, 2);
    assert_eq!(out.counts.unknown_events, 2);
}

#[test]
fn comparison_b4_window_canonical_event_duplicates_preserve_rows_without_recounting() {
    let (mut input, inv) = fixture(&["000001.SZ签订订单1亿元。"]);
    let w = input.window.as_mut().unwrap();
    let mut row = w.candidates[0].clone();
    row.candidate.ordinal = 1;
    w.candidates.push(row);
    w.expected_candidates = 2;
    refresh(w);
    let out = compute(&input, &inv);
    assert_eq!(out.counts.related_candidates, 2);
    assert_eq!(out.counts.related_events, 1);
    assert_eq!(out.events[0].candidate_ordinals, vec![0, 1]);
    assert_eq!(out.events[0].interpretation_hashes.len(), 2);
    news_origin(&mut input, out.events[0].event_id.clone());
    assert_eq!(compute(&input, &inv).counts.related_events, 1);
}

#[test]
fn comparison_b4_window_complete_empty_and_unrelated_have_scoped_zero_and_na() {
    for bodies in [vec![], vec!["000002.SZ签订订单1亿元。"]] {
        let (input, inv) = fixture(&bodies);
        let out = compute(&input, &inv);
        assert_eq!(out.counts.related_events, 0);
        for (i, definition) in news_feature_definitions().iter().enumerate() {
            assert_eq!(
                out.cells[i].encoded_value(definition).unwrap(),
                Some(Decimal::ZERO)
            );
            if [0, 1, 7].contains(&i) {
                assert!(matches!(
                    out.cells[i].value,
                    ComparisonFeatureValue::KnownAbsence { .. }
                ));
            } else {
                assert!(matches!(
                    out.cells[i].value,
                    ComparisonFeatureValue::NotApplicable { .. }
                ));
            }
            assert_eq!(
                out.cells[i].coverage,
                ComparisonFeatureCoverage {
                    covered: bodies.len(),
                    expected: Some(bodies.len())
                }
            );
        }
    }
}

#[test]
fn comparison_b4_window_absent_incomplete_rejected_and_unknown_clock_never_mean_zero() {
    let (input, inv) = fixture(&["000001.SZ签订订单1亿元。"]);
    let mut changed = input.clone();
    changed.window = None;
    missing(&compute(&changed, &inv), "original_news_window_unavailable");
    let mut changed = input.clone();
    changed.window.as_mut().unwrap().complete_scan = false;
    let out = compute(&changed, &inv);
    missing(&out, "news_scan_incomplete");
    assert_eq!(out.cells[0].coverage.expected, None);
    assert_eq!(out.counts.related_events, 1);
    let mut changed = input.clone();
    let scan = &mut changed.window.as_mut().unwrap().scans[0];
    scan.scanned += 1;
    scan.rejected = 1;
    let out = compute(&changed, &inv);
    missing(&out, "news_source_rows_rejected");
    assert_eq!(
        out.cells[0].coverage,
        ComparisonFeatureCoverage {
            covered: 1,
            expected: Some(2)
        }
    );
    assert_eq!(out.window.unwrap().rejected_articles, 1);
    let (mut changed, mut inv) = (input, inv);
    source_change(&mut changed, &mut inv, |s| {
        s.known_at = TimeEvidence::Missing {
            reason: "not_observed".into(),
        }
    });
    missing(&compute(&changed, &inv), "news_source_time_unknown");
}

#[test]
fn comparison_b4_window_scan_gaps_are_unknown_and_overlap_is_error() {
    let (mut input, inv) = fixture(&[]);
    let w = input.window.as_mut().unwrap();
    let middle = w.from + Duration::hours(12);
    let mut second = w.scans[0].clone();
    second.unit_id = Uuid::from_u128(20);
    second.request.from = middle;
    w.scans[0].request.to = middle;
    w.scans.push(second);
    assert_eq!(compute(&input, &inv).cells[0].coverage.expected, Some(0));
    input.window.as_mut().unwrap().scans[1].request.from += Duration::seconds(1);
    missing(&compute(&input, &inv), "news_scan_incomplete");
    input.window.as_mut().unwrap().scans[1].request.from -= Duration::seconds(2);
    assert!(news_features(&input, &inv, &ComparisonRules::baseline()).is_err());
}

#[test]
fn comparison_b4_window_no_scan_units_is_unknown_even_when_declared_complete() {
    let (mut input, inv) = fixture(&[]);
    input.window.as_mut().unwrap().scans.clear();
    let out = compute(&input, &inv);
    missing(&out, "news_scan_incomplete");
    assert_eq!(
        out.cells[0].coverage,
        ComparisonFeatureCoverage {
            covered: 0,
            expected: None
        }
    );
    assert_eq!(out.counts.related_events, 0);
    input.window.as_mut().unwrap().complete_scan = false;
    assert_eq!(compute(&input, &inv).cells, out.cells);
}

#[test]
fn comparison_b4_window_lost_rows_members_and_altered_anchor_are_rejected() {
    let (input, inv) = fixture(&[
        "000001.SZ签订订单1亿元。",
        "000001.SZ签订订单1亿元。",
        "000001.SZ净利润同比下降5%。",
    ]);
    for case in 0..10 {
        let mut changed = input.clone();
        let w = changed.window.as_mut().unwrap();
        match case {
            0 => {
                w.articles.pop();
            }
            1 => {
                w.candidates.pop();
            }
            2 => {
                w.articles.swap(0, 1);
            }
            3 => {
                w.articles[1] = w.articles[0].clone();
            }
            4 => {
                w.candidates[0].candidate.ordinal = 1;
            }
            5 => {
                w.candidates
                    .iter_mut()
                    .find(|r| r.article_ids.len() == 2)
                    .unwrap()
                    .article_ids
                    .pop();
            }
            6 => {
                w.candidates[0].candidate.anchor.title_excerpt = "被替换".into();
                refresh(w);
            }
            7 => {
                w.candidates.pop();
                w.expected_candidates -= 1;
            }
            8 => {
                w.articles[1].public_id = w.articles[0].public_id.clone();
            }
            9 => {
                w.articles[1].member_ordinal = w.articles[0].member_ordinal;
            }
            _ => unreachable!(),
        }
        assert!(
            news_features(&changed, &inv, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn comparison_b4_window_partial_duplicate_overlap_cannot_inflate_article_groups() {
    let (mut input, inv) = fixture(&["000001.SZ签订订单1亿元。", "000001.SZ签订订单1亿元。"]);
    let w = input.window.as_mut().unwrap();
    let mut row = w.candidates[0].clone();
    row.candidate.ordinal = 1;
    row.article_ids = vec![row.candidate.anchor.id];
    row.candidate.member_count = 1;
    w.candidates.push(row);
    w.expected_candidates = 2;
    refresh(w);
    assert_eq!(
        news_features(&input, &inv, &ComparisonRules::baseline())
            .unwrap_err()
            .field,
        "comparison_news_duplicate_group"
    );
}

#[test]
fn comparison_b4_window_original_news_observation_ids_and_full_mapping_are_binding() {
    let (mut input, inv) = fixture(&["000001.SZ签订订单1亿元。", "000002.SZ签订订单2亿元。"]);
    let id = input.window.as_ref().unwrap().candidates[0]
        .candidate
        .event_id
        .clone();
    news_origin(&mut input, id);
    assert_eq!(compute(&input, &inv).counts.related_events, 1);
    for case in 0..4 {
        let mut changed = input.clone();
        match case {
            0 => {
                changed.observation.source_observation_ids =
                    vec![content_hash(&"other-original-row").unwrap()]
            }
            1 => changed.observation.members.clear(),
            2 => changed.observation.omitted_name_hints += 1,
            3 => changed.window.as_mut().unwrap().news_run_id = Uuid::from_u128(99),
            _ => unreachable!(),
        }
        assert_eq!(
            news_features(&changed, &inv, &ComparisonRules::baseline())
                .unwrap_err()
                .field,
            "comparison_news_original_observation"
        );
    }
}

#[test]
fn comparison_b4_window_unmapped_news_origin_retains_event_but_group_without_members_is_missing() {
    let (mut input, inv) = fixture(&["某公司签订订单1亿元。"]);
    let id = input.window.as_ref().unwrap().candidates[0]
        .candidate
        .event_id
        .clone();
    news_origin(&mut input, id);
    assert!(input.observation.members.is_empty());
    let out = compute(&input, &inv);
    assert_eq!(out.counts.related_events, 1);
    assert_eq!(out.counts.unmapped_candidates, 1);
    observed(&out, 2, "0");
    observed(&out, 6, "1");
    observed(&out, 8, "7200");
    let (mut input, inv) = fixture(&[]);
    input.observation.members.clear();
    missing(&compute(&input, &inv), "news_target_members_missing");
}

#[test]
fn comparison_b4_window_current_names_and_ambiguity_are_retained_without_promoting_association() {
    let at: DateTime<Utc> = "2026-11-01T00:00:00Z".parse().unwrap();
    let name = EntityName {
        security_id: "000001.SZ".into(),
        names: vec!["合成公司".into()],
        known_at: at,
        valid_from: None,
        valid_to: None,
        historical_verified: false,
        evidence: "synthetic_current_name".into(),
    };
    let (mut input, inv) = fixture_with_names(&["合成公司签订订单1亿元。"], vec![name.clone()]);
    let out = compute(&input, &inv);
    assert_eq!(out.counts.related_events, 0);
    assert_eq!(out.counts.hint_or_ambiguous_candidates, 1);
    let id = input.window.as_ref().unwrap().candidates[0]
        .candidate
        .event_id
        .clone();
    news_origin(&mut input, id);
    assert_eq!(input.observation.omitted_name_hints, 1);
    assert_eq!(compute(&input, &inv).counts.unknown_events, 1);
    let mut second = name.clone();
    second.security_id = "000002.SZ".into();
    let (input, inv) = fixture_with_names(&["合成公司签订订单1亿元。"], vec![name, second]);
    let out = compute(&input, &inv);
    assert_eq!(out.counts.related_events, 0);
    assert_eq!(out.counts.hint_or_ambiguous_candidates, 1);
}

#[test]
fn comparison_b4_window_all_related_securities_keep_unknown_and_conflicting_directions() {
    let (mut input, inv) = fixture(&["000001.SZ净利润同比增长10%；000002.SZ营收同比下降5%。"]);
    input.observation.members.push("TEST.000002.SZ".into());
    let out = compute(&input, &inv);
    assert_eq!(out.events[0].matched_securities.len(), 2);
    assert_eq!(out.counts.mixed_events, 1);
    let (mut input, inv) = fixture(&["000001.SZ净利润同比增长10%；000002.SZ预计营收同比增长5%。"]);
    input.observation.members.push("TEST.000002.SZ".into());
    let out = compute(&input, &inv);
    assert_eq!(out.counts.unknown_events, 1);
    assert_eq!(out.counts.concrete_events, 1);
    let (input, inv) = fixture(&["000001.SZ与000002.SZ签订订单1亿元。"]);
    assert_eq!(compute(&input, &inv).counts.unknown_events, 1);
}

#[test]
fn comparison_b4_window_future_or_outside_article_cannot_be_hidden_by_rehashing() {
    let (input, inv) = fixture(&["000001.SZ签订订单1亿元。"]);
    for case in 0..4 {
        let mut changed = input.clone();
        let w = changed.window.as_mut().unwrap();
        let at = match case {
            0 => w.to,
            1 => w.from - Duration::microseconds(1),
            2 => w.as_of + Duration::seconds(1),
            _ => w.articles[0].first_read_at + Duration::seconds(1),
        };
        if case == 3 {
            w.articles[0].first_read_at = at;
        } else {
            w.articles[0].published_at = at;
        }
        w.candidates[0].candidate.anchor = w.articles[0].clone();
        // The window/anchor checks precede even a projection generated by a caller.
        assert!(
            news_features(&changed, &inv, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
    let mut changed = input;
    let w = changed.window.as_mut().unwrap();
    w.articles[0].published_at = w.as_of - Duration::microseconds(1);
    w.candidates[0].candidate.anchor = w.articles[0].clone();
    refresh(w);
    observed(&compute(&changed, &inv), 8, "0.000001");
}

#[test]
fn comparison_b4_window_wrong_source_clock_family_report_and_projection_are_errors() {
    let (input, inv) = fixture(&["000001.SZ签订订单1亿元。"]);
    for case in 0..6 {
        let (mut changed, mut inventory) = (input.clone(), inv.clone());
        match case {
            0 => source_change(&mut changed, &mut inventory, |s| {
                s.source_as_of += Duration::seconds(1)
            }),
            1 => source_change(&mut changed, &mut inventory, |s| {
                s.known_at = TimeEvidence::Unverified {
                    at: s.source_as_of + Duration::seconds(1),
                    reason: "later".into(),
                }
            }),
            2 => source_change(&mut changed, &mut inventory, |s| {
                s.family = ResearchFeatureFamily::States
            }),
            3 => changed.report_id = Uuid::from_u128(99),
            4 => changed.window.as_mut().unwrap().candidates[0]
                .projection
                .links
                .clear(),
            5 => changed.window.as_mut().unwrap().source = content_hash(&"unknown-source").unwrap(),
            _ => unreachable!(),
        }
        assert!(
            news_features(&changed, &inventory, &ComparisonRules::baseline()).is_err(),
            "case {case}"
        );
    }
}

#[test]
fn comparison_b4_window_limits_reject_counts_and_preserve_similarity_limit() {
    let (input, inv) = fixture(&["000001.SZ签订订单1亿元。"]);
    for case in 0..3 {
        let mut changed = input.clone();
        let w = changed.window.as_mut().unwrap();
        match case {
            0 => w.expected_articles = 700001,
            1 => w.expected_candidates = 10001,
            2 => w.scans = vec![w.scans[0].clone(); 257],
            _ => unreachable!(),
        }
        assert_eq!(
            news_features(&changed, &inv, &ComparisonRules::baseline())
                .unwrap_err()
                .code,
            "capacity_exceeded"
        );
    }
    let mut changed = input;
    changed.window.as_mut().unwrap().similarity_status = "comparison_budget_exceeded".into();
    let out = compute(&changed, &inv);
    observed(&out, 0, "1");
    assert_eq!(
        out.window.unwrap().similarity_status,
        "comparison_budget_exceeded"
    );
}

#[test]
fn comparison_b4_window_canonical_identity_cannot_join_different_event_kinds() {
    let (mut input, inv) = fixture(&["000001.SZ签订订单1亿元；000001.SZ净利润同比增长10%。"]);
    let w = input.window.as_mut().unwrap();
    assert_eq!(w.candidates.len(), 2);
    w.candidates[1].candidate.event_id = w.candidates[0].candidate.event_id.clone();
    refresh(w);
    assert_eq!(
        news_features(&input, &inv, &ComparisonRules::baseline())
            .unwrap_err()
            .field,
        "comparison_news_event_kind"
    );
}

#[test]
fn comparison_b4_window_cumulative_projection_work_is_bounded_before_interpretation() {
    let (mut input, inv) = fixture(&["000001.SZ签订订单1亿元。"]);
    let w = input.window.as_mut().unwrap();
    let mut row = w.candidates[0].clone();
    row.candidate.content.entities = vec![row.candidate.content.entities[0].clone(); 1000];
    row.candidate.content.facts = vec![row.candidate.content.facts[0].clone(); 1000];
    // Each candidate is at the original M2 pair limit, but their total exceeds 20m.
    // No projection is generated for this adversarial material: the aggregate gate must run first.
    w.candidates = (0..21)
        .map(|ordinal| {
            let mut r = row.clone();
            r.candidate.ordinal = ordinal;
            r
        })
        .collect();
    w.expected_candidates = 21;
    let error = news_features(&input, &inv, &ComparisonRules::baseline()).unwrap_err();
    assert_eq!(error.code, "capacity_exceeded");
    assert_eq!(error.field, "comparison_news_window");
}

#[test]
fn comparison_b4_window_sample_audit_budget_rejects_instead_of_truncating_events() {
    let (mut input, inv) = fixture(&["000001.SZ签订订单1亿元。"]);
    let w = input.window.as_mut().unwrap();
    let original = w.candidates[0].clone();
    w.candidates = (0..2000)
        .map(|ordinal| {
            let mut row = original.clone();
            row.candidate.ordinal = ordinal;
            row.candidate.event_id = content_hash(&("synthetic-capacity-event", ordinal)).unwrap();
            row
        })
        .collect();
    w.expected_candidates = w.candidates.len();
    refresh(w);
    let before = content_hash(&input).unwrap();
    let error = news_features(&input, &inv, &ComparisonRules::baseline()).unwrap_err();
    assert_eq!(error.code, "capacity_exceeded");
    assert_eq!(before, content_hash(&input).unwrap());
}
