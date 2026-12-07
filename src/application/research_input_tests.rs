use super::*;
use crate::{
    application::history_queries::HistoryRuleHashes,
    domain::{
        research_request::{ResearchHistorySelector, tests::fixture as request_fixture},
        time::Mode,
    },
};
use chrono::{DateTime, Datelike, Duration, Utc};
use uuid::Uuid;

fn view(
    id: u128,
    first: DateTime<Utc>,
    count: usize,
    requested: usize,
    read: DateTime<Utc>,
) -> HistoryView {
    let mut view = HistoryView {
        context: HistoryReadContext {
            parent_id: Uuid::from_u128(id),
            through_day: count - 1,
            as_of: read,
            mode: Mode::Exploratory,
            input_hash: content_hash(&("synthetic-input", id)).unwrap(),
            prefix_hash: String::new(),
            rule_hashes: HistoryRuleHashes {
                history: HistoryRules::baseline().content_hash().unwrap(),
                episode: EpisodeRules::baseline().content_hash().unwrap(),
                state: StateRules::history_compatible().content_hash().unwrap(),
                outcome: OutcomeRules::baseline().content_hash().unwrap(),
            },
        },
        build_fingerprint: content_hash(&("synthetic-source-build", id)).unwrap(),
        requested_first_as_of: first,
        requested_last_as_of: first + Duration::days(requested as i64 - 1),
        expected_days: requested,
        partial: count < requested,
        days: (0..count)
            .map(|day_index| HistoryDayIndex {
                day_index,
                as_of: first + Duration::days(day_index as i64),
                source_hash: content_hash(&("synthetic-source", id, day_index)).unwrap(),
                day_plan_hash: content_hash(&("synthetic-plan", id, day_index)).unwrap(),
                content_hash: content_hash(&("synthetic-day", id, day_index)).unwrap(),
                states: 1,
                outcomes: 1,
                retirements: 0,
            })
            .collect(),
        limitations: vec!["synthetic_metadata_only_no_source_publication_proof".into()],
    };
    view.context.prefix_hash = view.fingerprint_prefix().unwrap();
    view
}
fn request(views: &[HistoryView]) -> ResearchRunRequest {
    let mut request = request_fixture();
    request.histories = views
        .iter()
        .map(|v| ResearchHistorySelector {
            parent_id: v.context.parent_id,
            through_day: v.context.through_day,
            as_of: v.context.as_of,
            prefix_hash: v.context.prefix_hash.clone(),
        })
        .collect();
    request
}
fn at(day: u32) -> DateTime<Utc> {
    format!("2026-11-{day:02}T08:00:00Z").parse().unwrap()
}
fn run(views: &[HistoryView]) -> Result<ResearchHistoryIndex> {
    ResearchHistoryIndex::from_views(&request(views), views, &"f".repeat(64))
}
fn field(error: super::super::error::AppError) -> String {
    match error {
        super::super::error::AppError::Domain(e) => e.field,
        _ => panic!("expected domain conflict"),
    }
}

#[test]
fn fixed_prefix_uses_actual_days_preserves_partial_and_source_builds_not_query_clock_order() {
    let views = vec![view(1, at(12), 2, 3, at(30)), view(2, at(16), 2, 2, at(18))];
    let index = run(&views).unwrap();
    assert_eq!(index.days.len(), 4);
    assert_eq!(
        index
            .days
            .iter()
            .map(|d| d.session_date.day())
            .collect::<Vec<_>>(),
        [12, 13, 16, 17]
    );
    assert_eq!(
        index
            .days
            .iter()
            .map(|d| d.history_ordinal)
            .collect::<Vec<_>>(),
        [0, 0, 1, 1]
    );
    assert!(index.sources[0].parent_partial);
    assert_eq!(index.sources[0].selected_days, 2);
    assert_eq!(index.sources[0].parent_requested_days, 3);
    assert_ne!(
        index.sources[0].build_fingerprint,
        index.sources[1].build_fingerprint
    );
    assert_eq!(index.content_hash, run(&views).unwrap().content_hash);
    let mut later = views.clone();
    later[0].context.as_of += Duration::days(1);
    let changed = run(&later).unwrap();
    assert_eq!(index.days, changed.days);
    assert_ne!(index.content_hash, changed.content_hash); // A new explicit query is a new experiment identity.
}
#[test]
fn equal_shanghai_day_overlap_and_reverse_actual_ranges_are_rejected_despite_sorted_read_clocks() {
    for views in [
        vec![
            view(1, at(12), 2, 2, at(20)),
            view(2, at(13) + Duration::hours(1), 1, 1, at(21)),
        ],
        vec![view(1, at(16), 2, 2, at(20)), view(2, at(12), 2, 2, at(21))],
    ] {
        assert_eq!(
            field(run(&views).unwrap_err()),
            "research_history_chronology"
        );
    }
}
#[test]
fn fixed_selector_missing_day_forged_hash_and_unknown_rules_cannot_be_substituted() {
    let views = vec![view(1, at(12), 2, 2, at(20))];
    let original = request(&views);
    let run =
        |views: &[HistoryView]| ResearchHistoryIndex::from_views(&original, views, &"f".repeat(64));
    assert_eq!(field(run(&[]).unwrap_err()), "research_history_inventory");
    let mut changed = views.clone();
    changed[0].context.as_of += Duration::days(1);
    assert_eq!(
        field(run(&changed).unwrap_err()),
        "research_history_selector"
    );
    let mut changed = views.clone();
    changed[0].days.pop();
    assert!(run(&changed).is_err());
    let mut changed = views.clone();
    changed[0].days[0].outcomes += 1;
    assert!(run(&changed).is_err());
    changed[0].context.prefix_hash = changed[0].fingerprint_prefix().unwrap();
    assert_eq!(
        field(run(&changed).unwrap_err()),
        "research_history_selector"
    );
    let mut changed = views.clone();
    changed[0].context.rule_hashes.state = StateRules::baseline().content_hash().unwrap();
    changed[0].context.prefix_hash = changed[0].fingerprint_prefix().unwrap();
    assert_eq!(
        super::tests::run(&changed).unwrap_err().code(),
        "version_mismatch"
    );
}
#[test]
fn declared_session_capacity_includes_all_selected_prefix_days_without_truncation() {
    let first: DateTime<Utc> = "2026-01-01T08:00:00Z".parse().unwrap();
    let read: DateTime<Utc> = "2026-12-31T08:00:00Z".parse().unwrap();
    // Synthetic chronology only; the source adapter must later prove each actual calendar.
    let mut views: Vec<_> = (0..4)
        .map(|i| view(i + 1, first + Duration::days(i as i64 * 63), 63, 63, read))
        .collect();
    assert_eq!(run(&views).unwrap().days.len(), 252);
    views.push(view(5, first + Duration::days(252), 1, 1, read));
    assert_eq!(run(&views).unwrap_err().code(), "capacity_exceeded");
}
