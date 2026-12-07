//! Explicit capacity experiment over frozen real residuals, not a tuned production rule.
use dx::domain::{market_graph::graph, market_result::MarketRunResult, market_rules::MarketRules};
use rust_decimal::Decimal;
use std::str::FromStr;
fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("provide frozen market-result JSON"))?;
    let result: MarketRunResult = serde_json::from_reader(std::fs::File::open(path)?)?;
    let mut features = result.features;
    // Predeclared tighter screen only for capacity measurement. No searching thresholds.
    let mut rules = MarketRules::baseline();
    rules.version = "capacity-experiment-amount4-z5-v1".into();
    rules.amount_ratio_cutoff = "4".into();
    rules.residual_z_cutoff = "5".into();
    for stock in &mut features.features {
        stock.activity.anomaly = stock
            .activity
            .current_amount
            .as_ref()
            .zip(stock.activity.median_amount.as_ref())
            .is_some_and(|(c, m)| {
                Decimal::from_str(c).unwrap() >= Decimal::from_str(m).unwrap() * Decimal::from(4)
            });
    }
    features.rule_hash = rules.fingerprint()?;
    let start = std::time::Instant::now();
    let out = graph(&features, &rules, result.run.session_date, || {
        start.elapsed().as_secs() >= 120
    })?;
    let seconds = start.elapsed().as_secs_f64();
    let again = graph(&features, &rules, result.run.session_date, || false)?;
    anyhow::ensure!(
        dx::domain::policy::content_hash(&out)? == dx::domain::policy::content_hash(&again)?,
        "fixed input graph mismatch"
    );
    println!(
        "{}",
        serde_json::to_string(
            &serde_json::json!({"kind":"capacity_experiment_not_production_acceptance","rules":rules,"seconds":seconds,"repeat_equal":true,"graph":out})
        )?
    );
    Ok(())
}
