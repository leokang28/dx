//! Read-only acceptance planner; no source changes and no current stock universe.
use dx::{
    domain::{
        direct_inputs::{InputPlan, InputScope},
        market_rules::MarketRules,
        source_read::DailyReadRequest,
        time::Mode,
    },
    infrastructure::{calendar_source, source_database},
};
#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = std::env::args().collect::<Vec<_>>();
    anyhow::ensure!(
        args.len() == 3,
        "usage: m1_market_plan <session_date> <as_of>"
    );
    let date = args[1].parse()?;
    let as_of = args[2].parse()?;
    let rules = MarketRules::baseline();
    rules.validate()?;
    let pool = source_database::connect_readonly(source_database::market_options(
        std::path::Path::new(".env"),
    )?)
    .await?;
    let calendar = calendar_source::market_calendar(&pool, date, rules.required_prices()).await?;
    pool.close().await;
    let mut from = calendar.from;
    let mut units = Vec::new();
    while from < calendar.to {
        let to = (from + chrono::Duration::days(7)).min(calendar.to);
        units.push(InputScope::Market(DailyReadRequest {
            from,
            to,
            as_of,
            securities: None,
        }));
        from = to;
    }
    let plan = InputPlan {
        version: "direct-plan-v1".into(),
        as_of,
        mode: Mode::Exploratory,
        units,
    };
    plan.validate()?;
    println!(
        "{}",
        serde_json::to_string_pretty(
            &serde_json::json!({"calendar":calendar,"rules":rules,"plan":plan})
        )?
    );
    Ok(())
}
