//! Frozen real-input measurement; never relaxes the price/activity screens.
use dx::domain::{
    market_correlation::CorrelationSeries, market_numeric as n, market_result::MarketRunResult,
    policy::content_hash,
};
fn main() -> anyhow::Result<()> {
    let path = std::env::args()
        .nth(1)
        .ok_or_else(|| anyhow::anyhow!("provide frozen MarketRunResult JSON"))?;
    let result: MarketRunResult = serde_json::from_reader(std::fs::File::open(path)?)?;
    let rows = result
        .features
        .features
        .iter()
        .filter(|s| s.graph_qualified && s.candidate)
        .map(|s| {
            s.residuals
                .iter()
                .map(|p| p.residual.as_deref().map(n::number).transpose())
                .collect::<Result<Vec<_>, _>>()
        })
        .collect::<Result<Vec<_>, _>>()?;
    let start = std::time::Instant::now();
    let mut reference = Vec::new();
    let mut missing_pairs = 0;
    for (i, a) in rows.iter().enumerate() {
        for b in &rows[i + 1..] {
            let pairs = a
                .iter()
                .zip(b)
                .filter_map(|(x, y)| Some(((*x)?, (*y)?)))
                .collect::<Vec<_>>();
            missing_pairs += usize::from(pairs.len() != a.len());
            reference.push(n::correlation(&pairs)?);
        }
    }
    let seconds = start.elapsed().as_secs_f64();
    let start = std::time::Instant::now();
    let prepared = rows
        .iter()
        .cloned()
        .map(CorrelationSeries::new)
        .collect::<Result<Vec<_>, _>>()?;
    let mut optimized = Vec::new();
    for (i, a) in prepared.iter().enumerate() {
        for b in &prepared[i + 1..] {
            optimized.push(a.raw(b)?.map(n::quantize).transpose()?);
        }
    }
    let optimized_seconds = start.elapsed().as_secs_f64();
    anyhow::ensure!(
        reference == optimized,
        "optimized correlations differ from reference"
    );
    println!(
        "{}",
        serde_json::json!({"kind":"frozen_candidate_correlation_reference","date":result.run.session_date,
        "candidates":rows.len(),"pairs":reference.len(),"pairs_with_missing":missing_pairs,"reference_seconds":seconds,
        "correlation_hash":content_hash(&reference)?,"source_rule_hash":result.features.rule_hash,
        "optimized_seconds":optimized_seconds,"same_correlations":true})
    );
    if std::env::args().nth(2).as_deref() == Some("--graph") {
        use dx::domain::{market_graph::graph, market_rules::MarketRules};
        let rules = MarketRules::baseline();
        let mut legacy = rules.clone();
        legacy.version = "m1-baseline-v1".into();
        legacy.graph_candidate_cap = 256;
        legacy.null_pair_product_budget = 700_000_000;
        anyhow::ensure!(
            result.features.rule_hash == rules.fingerprint()?
                || result.features.rule_hash == legacy.fingerprint()?,
            "only baseline/capacity rules may reuse fitted residuals"
        );
        let mut features = result.features;
        features.rule_hash = rules.fingerprint()?;
        let start = std::time::Instant::now();
        let output = graph(&features, &rules, result.run.session_date, || {
            start.elapsed().as_secs() >= rules.null_seconds_budget
        })?;
        let seconds = start.elapsed().as_secs_f64();
        let start = std::time::Instant::now();
        let repeat = graph(&features, &rules, result.run.session_date, || {
            start.elapsed().as_secs() >= rules.null_seconds_budget
        })?;
        let repeat_equal = content_hash(&output)? == content_hash(&repeat)?;
        anyhow::ensure!(repeat_equal, "fixed input graph mismatch");
        println!(
            "{}",
            serde_json::json!({"kind":"registered_capacity_graph","rules":rules,"seconds":seconds,"repeat_equal":repeat_equal,"graph":output})
        );
    }
    Ok(())
}
