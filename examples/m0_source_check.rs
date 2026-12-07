//! Bounded source acceptance helper: freeze captured inputs, repeat a strict-live
//! read, and retain unknown research qualification. Never contacts source DBs.
use dx::{
    application::{
        datasets::{DatasetRepository, SealRequest},
        reading::InputRepository,
        snapshots::build_snapshot,
    },
    domain::{policy::*, record::Provenance, snapshot::Snapshot, time::Mode},
    infrastructure::{
        calendar_source, database, facts::PgStore, market_source, news_source, security_source,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

fn frozen<T: serde::Serialize>(name: &str, content: T) -> anyhow::Result<Frozen<T>> {
    let hash = content_hash(&content)?;
    Ok(Frozen::new(
        format!("capture-check-{name}-{}", &hash[..16]),
        content,
    )?)
}
fn write(path: &Path, value: &impl serde::Serialize) -> anyhow::Result<()> {
    std::fs::write(path, serde_json::to_vec_pretty(value)?)?;
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let [_, action, directory, rest @ ..] = args.as_slice() else {
        anyhow::bail!("usage: m0_source_check freeze|verify DIR [calendar-import-receipt.json]");
    };
    let dir = Path::new(directory);
    std::fs::create_dir_all(dir)?;
    let pool = database::connect(&std::env::var("DATABASE_URL")?).await?;
    let store = PgStore::new(pool.clone());
    match action.as_str() {
        "freeze" => {
            anyhow::ensure!(
                !dir.join("snapshot.json").exists(),
                "use a fresh output directory; preserve prior evidence"
            );
            let receipt: serde_json::Value = serde_json::from_slice(&std::fs::read(
                rest.first()
                    .ok_or_else(|| anyhow::anyhow!("calendar receipt required"))?,
            )?)?;
            let ids: BTreeSet<uuid::Uuid> =
                serde_json::from_value(receipt["revision_ids"].clone())?;
            anyhow::ensure!(
                !ids.is_empty() && ids.len() <= 21,
                "expected bounded real calendar receipt"
            );
            let parsers: BTreeMap<String, String> = [
                (calendar_source::SOURCE, calendar_source::PARSER),
                (market_source::SOURCE, market_source::PARSER),
                (news_source::SOURCE, news_source::PARSER),
                (security_source::SOURCE, security_source::PARSER),
            ]
            .into_iter()
            .map(|(s, p)| (s.into(), p.into()))
            .collect();
            let request = SealRequest {
                policies:Policies {
                    // StrictLive uses durable capture, not simulated source delays.
                    availability:frozen("availability",AvailabilityPolicy { source_delays_seconds:parsers.keys().map(|s|(s.clone(),0)).collect() })?,
                    selection:frozen("selection",SelectionPolicy { source_priority:parsers.keys().map(|s|(s.clone(),0)).collect(), parser_versions:parsers })?,
                    calendar:frozen("calendar",CalendarPolicy { revision_ids:ids })?,
                    universe:frozen("universe",UniversePolicy { observed_daily: None, securities:None, evidence:"historical universe, ST and suspension coverage unverified; capture acceptance only".into() })?,
                    quality:None,
                },
                provenance:Provenance::Source, expected_members:None,
            };
            write(&dir.join("seal.json"), &request)?;
            let dataset = store.seal(request).await?;
            anyhow::ensure!(dataset.member_count > 0, "real source members required");
            write(&dir.join("dataset.json"), &dataset)?;
            let context = ReadContext {
                as_of: sqlx::query_scalar("SELECT clock_timestamp()")
                    .fetch_one(&pool)
                    .await?,
                mode: Mode::StrictLive,
                data_version: dataset.id,
                availability_policy_version: dataset.policies.availability.version.clone(),
                source_selection_policy_version: dataset.policies.selection.version.clone(),
                calendar_version: dataset.policies.calendar.version.clone(),
                universe_version: dataset.policies.universe.version.clone(),
            };
            let input = store.load(context.clone()).await?;
            anyhow::ensure!(
                !input.news().is_empty()
                    && !input.market().0.is_empty()
                    && !input.securities().is_empty()
                    && !input.calendars().is_empty(),
                "all four real input kinds required"
            );
            let snapshot = build_snapshot(&input)?;
            anyhow::ensure!(
                snapshot.content.quality.research_blocked,
                "unknown coverage must block research"
            );
            write(&dir.join("context.json"), &context)?;
            write(&dir.join("snapshot.json"), &snapshot)?;
            println!(
                "{}",
                serde_json::json!({"data_version":dataset.id,"member_count":dataset.member_count,"as_of":context.as_of,"hash":snapshot.content_hash,"observations":snapshot.content.observation_count,"quality":snapshot.content.quality.status,"research_blocked":true})
            );
        }
        "verify" => {
            let context: ReadContext =
                serde_json::from_slice(&std::fs::read(dir.join("context.json"))?)?;
            anyhow::ensure!(
                context.mode == Mode::StrictLive,
                "capture check only supports strict_live"
            );
            let expected: Snapshot =
                serde_json::from_slice(&std::fs::read(dir.join("snapshot.json"))?)?;
            expected.validate()?;
            let actual = build_snapshot(&store.load(context).await?)?;
            anyhow::ensure!(actual == expected, "frozen captured input changed");
            write(
                &dir.join("verified.json"),
                &serde_json::json!({"data_version":actual.content.read_context.data_version,"hash":actual.content_hash,"equal":true,"research_blocked":actual.content.quality.research_blocked}),
            )?;
            println!(
                "{}",
                serde_json::json!({"hash":actual.content_hash,"equal":true,"research_blocked":actual.content.quality.research_blocked})
            );
        }
        _ => anyhow::bail!("unknown action"),
    }
    pool.close().await;
    Ok(())
}
