//! Prepare real-source exploratory replay evidence. Missing historical security
//! states stay unknown; this helper cannot grant historical-public qualification.
use dx::{
    application::{
        datasets::{DatasetRepository, SealRequest},
        reading::InputRepository,
    },
    domain::{
        policy::*,
        record::Provenance,
        replay::{JobRequest, RetryPolicy},
        time::Mode,
    },
    infrastructure::{
        calendar_source, database, facts::PgStore, market_source, news_source, security_source,
    },
};
use std::{collections::BTreeMap, path::Path};

fn frozen<T: serde::Serialize>(name: &str, content: T) -> anyhow::Result<Frozen<T>> {
    let hash = content_hash(&content)?;
    Ok(Frozen::new(
        format!("source-exploratory-{name}-{}", &hash[..16]),
        content,
    )?)
}
fn write(dir: &Path, name: &str, value: &impl serde::Serialize) -> anyhow::Result<()> {
    std::fs::write(dir.join(name), serde_json::to_vec_pretty(value)?)?;
    Ok(())
}
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    anyhow::ensure!(
        (4..=5).contains(&args.len()),
        "usage: m0_source_replay OUTPUT_DIR FROM_RFC3339 TO_RFC3339 [SOURCE_COVERAGE_JSON]"
    );
    let (directory, from, to) = (&args[1], &args[2], &args[3]);
    let from = from.parse::<chrono::DateTime<chrono::Utc>>()?;
    let to = to.parse::<chrono::DateTime<chrono::Utc>>()?;
    anyhow::ensure!(
        from < to && to - from <= chrono::Duration::days(7),
        "nonempty verification range <=7 days required"
    );
    let dir = Path::new(directory);
    anyhow::ensure!(
        !dir.exists(),
        "use a fresh directory to preserve previous evidence"
    );
    let pool = database::connect(&std::env::var("DATABASE_URL")?).await?;
    let store = PgStore::new(pool.clone());
    let ids:Vec<uuid::Uuid>=sqlx::query_scalar("SELECT r.id FROM fact_revision r JOIN source_fact_version s ON s.id=r.source_version_id WHERE s.source=$1 AND r.parser_version=$2 AND s.fact_kind='calendar' ORDER BY r.id LIMIT 1001")
        .bind(calendar_source::SOURCE).bind(calendar_source::PARSER).fetch_all(&pool).await?;
    anyhow::ensure!(
        !ids.is_empty() && ids.len() <= 1000,
        "bounded captured calendar required"
    );
    let parsers: BTreeMap<String, String> = [
        (calendar_source::SOURCE, calendar_source::PARSER),
        (market_source::SOURCE, market_source::PARSER),
        (news_source::SOURCE, news_source::PARSER),
        (security_source::SOURCE, security_source::PARSER),
    ]
    .into_iter()
    .map(|(source, parser)| (source.into(), parser.into()))
    .collect();
    let universe = if let Some(path) = args.get(4) {
        let audit: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
        serde_json::from_value::<UniversePolicy>(audit["universe"].clone())?
    } else {
        UniversePolicy {
            observed_daily: None,
            securities: None,
            evidence: "historical scope unknown; no independent source-day roster supplied".into(),
        }
    };
    let policies = Policies {
        availability: frozen(
            "availability",
            AvailabilityPolicy {
                source_delays_seconds: parsers.keys().map(|s| (s.clone(), 0)).collect(),
            },
        )?,
        selection: frozen(
            "selection",
            SelectionPolicy {
                source_priority: parsers.keys().map(|s| (s.clone(), 0)).collect(),
                parser_versions: parsers,
            },
        )?,
        calendar: frozen(
            "calendar",
            CalendarPolicy {
                revision_ids: ids.into_iter().collect(),
            },
        )?,
        universe: frozen("universe", universe)?,
        // Explicit verification policy, not an empirically calibrated research
        // threshold: exact complete coverage is required to call data complete.
        quality: Some(frozen(
            "quality",
            QualityPolicy {
                news_window_seconds: 86400,
                minimum_coverage_bps: 10000,
                news_sources: [news_source::SOURCE.into()].into_iter().collect(),
                allow_title_only: false,
            },
        )?),
    };
    let request = SealRequest {
        policies,
        provenance: Provenance::Source,
        expected_members: None,
    };
    let dataset = store.seal(request.clone()).await?;
    let context = ReadContext {
        as_of: from,
        mode: Mode::Exploratory,
        data_version: dataset.id,
        availability_policy_version: dataset.policies.availability.version.clone(),
        source_selection_policy_version: dataset.policies.selection.version.clone(),
        calendar_version: dataset.policies.calendar.version.clone(),
        universe_version: dataset.policies.universe.version.clone(),
    };
    let ticks = store.load(context.clone()).await?.session_grid(from, to)?;
    anyhow::ensure!(
        !ticks.is_empty(),
        "at least one completed-session tick required"
    );
    std::fs::create_dir_all(dir)?;
    write(dir, "seal.json", &request)?;
    write(dir, "dataset.json", &dataset)?;
    for suffix in ["a", "b"] {
        let job = JobRequest {
            idempotency_key: format!("source-exploratory-{}-{suffix}", dataset.id),
            context: context.clone(),
            range_start: from,
            range_end: to,
            retry: RetryPolicy::default(),
            expected_build: Some(dx::BUILD_FINGERPRINT.into()),
        };
        job.validate()?;
        write(dir, &format!("job-{suffix}.json"), &job)?;
    }
    println!(
        "{}",
        serde_json::json!({"data_version":dataset.id,"member_count":dataset.member_count,"ticks":ticks,"mode":"exploratory","research_blocked":true,"build_fingerprint":dx::BUILD_FINGERPRINT})
    );
    pool.close().await;
    Ok(())
}
