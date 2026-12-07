use super::reading::CapturedInput;
use crate::domain::{quality::QualityReport, record::Provenance};
use crate::domain::{
    quality::{CollectionState, NewsQuality, NewsSourceQuality},
    time::Mode,
};
use chrono::Duration;

pub fn quality_report(input: &CapturedInput) -> QualityReport {
    let provenance = input.provenance;
    let market = market_quality(input);
    let news = news_quality(input);
    let mut reasons: std::collections::BTreeSet<String> = market
        .reasons
        .iter()
        .chain(&news.reasons)
        .cloned()
        .collect();
    let mut status = if input.policies.quality.is_none()
        || [market.status, news.status].contains(&QualityState::Unknown)
    {
        QualityState::Unknown
    } else if [market.status, news.status].contains(&QualityState::Insufficient) {
        QualityState::Insufficient
    } else if [market.status, news.status].contains(&QualityState::Partial) {
        QualityState::Partial
    } else {
        QualityState::Complete
    };
    if !input.selection.conflicts.is_empty() {
        reasons.insert("unresolved_revision_conflict".into());
        if input.policies.quality.is_some() {
            status = QualityState::Insufficient;
        }
    }
    if input.context.mode == Mode::Exploratory {
        reasons.insert("exploratory_mode".into());
    }
    if provenance == Provenance::Synthetic {
        reasons.insert("synthetic_input".into());
    }
    let research_blocked = status != QualityState::Complete
        || input.context.mode == Mode::Exploratory
        || provenance == Provenance::Synthetic;
    QualityReport {
        status,
        research_blocked,
        reasons: reasons.into_iter().collect(),
        policy_version: input.policies.quality.as_ref().map(|p| p.version.clone()),
        market,
        news,
        provenance,
    }
}

pub fn news_quality(input: &CapturedInput) -> NewsQuality {
    let mut report = NewsQuality {
        status: QualityState::Unknown,
        sources: vec![],
        eligible_records: input.news().len() as u32,
        missing_first_seen: 0,
        mode_ineligible: input
            .selection
            .excluded
            .iter()
            .filter(|e| {
                e.reason == "mode_ineligible"
                    && e.fact_kind == crate::domain::record::FactKind::News
            })
            .count() as u32,
        title_only: 0,
        reasons: vec![],
        policy_version: input.policies.quality.as_ref().map(|p| p.version.clone()),
    };
    for r in input.news() {
        if r.record.times.version_first_seen_at.trusted().is_none() {
            report.missing_first_seen += 1;
        }
        if matches!(&r.record.fact,Payload::News(n) if n.title_only) {
            report.title_only += 1;
        }
    }
    let Some(policy) = &input.policies.quality else {
        report.reasons.push("missing_quality_policy".into());
        return report;
    };
    let start =
        input.context.as_of - Duration::seconds(i64::from(policy.content.news_window_seconds));
    for source in &policy.content.news_sources {
        let mut matching: Vec<_> = input
            .batches
            .iter()
            .filter(|b| {
                &b.source == source
                    && b.coverage_start <= start
                    && b.coverage_end >= input.context.as_of
                    && (input.context.mode != Mode::StrictLive
                        || b.captured_at <= input.context.as_of)
            })
            .collect();
        matching.sort_by_key(|b| (b.captured_at, b.id));
        let (collection, accepted, duplicate, quarantined) = if matching.is_empty() {
            (CollectionState::NotCollected, 0, 0, 0)
        } else {
            // Aggregate pages belonging to the latest traversal (from the most recent
            // starts_traversal batch through the latest page) so multi-page complete
            // captures are not misclassified as Partial.
            let traversal_start = matching
                .iter()
                .rposition(|b| b.starts_traversal)
                .unwrap_or(0);
            let run = &matching[traversal_start..];
            if run.iter().any(|b| b.coverage_limitation.is_some()) {
                report.reasons.push("source_coverage_unverified".into());
            }
            let accepted: i32 = run
                .iter()
                .fold(0i32, |acc, b| acc.saturating_add(b.accepted));
            let duplicate: i32 = run
                .iter()
                .fold(0i32, |acc, b| acc.saturating_add(b.duplicate));
            let quarantined: i32 = run
                .iter()
                .fold(0i32, |acc, b| acc.saturating_add(b.quarantined));
            let starts = run.first().is_some_and(|b| b.starts_traversal);
            let exhausted = run.last().is_some_and(|b| b.exhausted);
            let state = if run.iter().any(|b| b.status == "failed") {
                CollectionState::Failed
            } else if !starts || !exhausted || run.last().is_none_or(|b| b.status != "complete") {
                CollectionState::Partial
            } else if accepted + duplicate == 0 {
                CollectionState::Empty
            } else {
                CollectionState::Collected
            };
            (state, accepted, duplicate, quarantined)
        };
        report.sources.push(NewsSourceQuality {
            source: source.clone(),
            collection,
            accepted,
            duplicate,
            quarantined,
        });
    }
    report.status = if report
        .sources
        .iter()
        .any(|s| s.collection == CollectionState::NotCollected)
    {
        report.reasons.push("news_not_collected".into());
        QualityState::Unknown
    } else if report
        .sources
        .iter()
        .any(|s| s.collection == CollectionState::Failed)
    {
        report.reasons.push("news_collection_failed".into());
        QualityState::Insufficient
    } else if report
        .sources
        .iter()
        .any(|s| s.collection == CollectionState::Partial)
    {
        report.reasons.push("news_partial_capture".into());
        QualityState::Partial
    } else {
        QualityState::Complete
    };
    if report.mode_ineligible > 0 {
        report.reasons.push("ineligible_version_times".into());
        report.status = QualityState::Insufficient;
    }
    if report.title_only > 0 && !policy.content.allow_title_only {
        report.reasons.push("required_news_body_missing".into());
        report.status = QualityState::Insufficient;
    }
    report.reasons.sort();
    report.reasons.dedup();
    report
}
use crate::domain::{
    quality::{MarketQuality, QualityState},
    record::{IntervalKind, Payload},
};

pub fn market_quality(input: &CapturedInput) -> MarketQuality {
    let mut report = MarketQuality {
        interval_exclusions: input.market().1.len() as u32,
        status: QualityState::Unknown,
        covered: 0,
        expected: None,
        universe_size: None,
        suspended: vec![],
        inactive: vec![],
        missing: vec![],
        unknown_status: vec![],
        reasons: vec![],
        policy_version: input.policies.quality.as_ref().map(|p| p.version.clone()),
    };
    if let Some(scope) = &input.policies.universe.content.observed_daily {
        return observed_daily_quality(input, report, scope);
    }
    let Some(universe) = &input.policies.universe.content.securities else {
        report.reasons.push("unknown_universe".into());
        return report;
    };
    report.universe_size = Some(universe.len() as u32);
    let securities = input.securities();
    let calendars = input.calendars();
    let (bars, anomalies) = input.market();
    let mut denominator = 0;
    for id in universe {
        let state = securities.iter().find_map(|r| match &r.record.fact {
            Payload::Security(v) if &v.security_id == id => Some(v),
            _ => None,
        });
        let Some(state) = state else {
            report.unknown_status.push(id.clone());
            continue;
        };
        if state.listed == Some(false) {
            report.inactive.push(id.clone());
            continue;
        }
        if state.listed.is_none() || state.suspended.is_none() {
            report.unknown_status.push(id.clone());
            continue;
        }
        if state.suspended == Some(true) {
            report.suspended.push(id.clone());
            continue;
        }
        let date = calendars
            .iter()
            .filter_map(|r| match &r.record.fact {
                Payload::Calendar(v)
                    if v.exchange == state.exchange
                        && v.close().is_some_and(|end| end <= input.context.as_of) =>
                {
                    Some(v.session_date)
                }
                _ => None,
            })
            .max();
        let Some(date) = date else {
            report.unknown_status.push(id.clone());
            report
                .reasons
                .push("missing_completed_calendar_session".into());
            continue;
        };
        denominator += 1;
        let exists=bars.iter().any(|r|matches!(&r.record.fact,Payload::MarketBar(v) if &v.security_id==id && v.session_date==date && v.interval_kind==IntervalKind::Daily));
        if exists {
            report.covered += 1;
        } else {
            report.missing.push(id.clone());
        }
    }
    if report.unknown_status.is_empty() {
        report.expected = Some(denominator);
    } else {
        report
            .reasons
            .push("unknown_security_state_or_calendar".into());
    }
    if !anomalies.is_empty() {
        report.reasons.push("market_interval_exclusions".into());
    }
    if let Some(policy) = &input.policies.quality {
        if let Some(expected) = report.expected {
            report.status = if report.covered == expected {
                QualityState::Complete
            } else if u64::from(report.covered) * 10000
                >= u64::from(expected) * u64::from(policy.content.minimum_coverage_bps)
            {
                QualityState::Partial
            } else {
                QualityState::Insufficient
            };
        }
    } else {
        report.reasons.push("missing_quality_policy".into());
    }
    report.reasons.sort();
    report.reasons.dedup();
    report
}

fn observed_daily_quality(
    input: &CapturedInput,
    mut report: MarketQuality,
    scope: &crate::domain::policy::ObservedDailyUniverse,
) -> MarketQuality {
    report.reasons.push("observed_daily_trading_scope".into());
    // A roster captured now proves trading membership on that day, not that
    // the roster was available to a historical live system before capture.
    if input.context.mode != Mode::Exploratory {
        report
            .reasons
            .push("observed_daily_scope_requires_exploratory".into());
        report.reasons.sort();
        report.reasons.dedup();
        return report;
    }
    let calendars = input.calendars();
    let (bars, _) = input.market();
    let mut expected = 0;
    let Some(first_day) = scope.days.values().next() else {
        report.reasons.push("missing_observed_daily_scope".into());
        report.reasons.sort();
        report.reasons.dedup();
        return report;
    };
    for exchange in first_day.keys() {
        let exchange_calendars: Vec<_> = calendars
            .iter()
            .filter_map(|r| match &r.record.fact {
                Payload::Calendar(c) if &c.exchange == exchange => Some(c),
                _ => None,
            })
            .collect();
        let has_current_date = exchange_calendars.iter().any(|c| {
            c.timezone.parse::<chrono_tz::Tz>().is_ok_and(|zone| {
                c.session_date == input.context.as_of.with_timezone(&zone).date_naive()
            })
        });
        let date = exchange_calendars
            .iter()
            .filter(|c| c.close().is_some_and(|end| end <= input.context.as_of))
            .map(|c| c.session_date)
            .max();
        let Some(date) = date.filter(|_| has_current_date) else {
            report
                .reasons
                .push("missing_completed_calendar_session".into());
            report.reasons.sort();
            report.reasons.dedup();
            return report;
        };
        let Some(securities) = scope.days.get(&date).and_then(|day| day.get(exchange)) else {
            report.reasons.push("missing_observed_daily_scope".into());
            report.reasons.sort();
            report.reasons.dedup();
            return report;
        };
        expected += securities.len() as u32;
        for security in securities {
            let exists = bars.iter().any(|r| r.record.source == scope.source &&
                matches!(&r.record.fact, Payload::MarketBar(v) if &v.security_id == security
                    && &v.exchange == exchange && v.session_date == date && v.interval_kind == IntervalKind::Daily));
            if exists {
                report.covered += 1;
            } else {
                report.missing.push(security.clone());
            }
        }
        if bars.iter().any(|r| {
            r.record.source == scope.source
                && matches!(&r.record.fact, Payload::MarketBar(v) if &v.exchange == exchange
                && v.session_date == date && v.interval_kind == IntervalKind::Daily
                && !securities.contains(&v.security_id))
        }) {
            report.reasons.push("observed_daily_scope_conflict".into());
        }
    }
    report.universe_size = Some(expected);
    report.expected = Some(expected);
    if let Some(policy) = &input.policies.quality {
        report.status = if report
            .reasons
            .iter()
            .any(|r| r == "observed_daily_scope_conflict")
        {
            QualityState::Insufficient
        } else if report.covered == expected {
            QualityState::Complete
        } else if u64::from(report.covered) * 10000
            >= u64::from(expected) * u64::from(policy.content.minimum_coverage_bps)
        {
            QualityState::Partial
        } else {
            QualityState::Insufficient
        };
    } else {
        report.reasons.push("missing_quality_policy".into());
    }
    if report.interval_exclusions > 0 {
        report.reasons.push("market_interval_exclusions".into());
    }
    report.missing.sort();
    report.reasons.sort();
    report.reasons.dedup();
    report
}
