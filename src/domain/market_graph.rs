//! Bounded candidate graph and a registered full-universe conditional null.
use super::{
    error::{DomainError, Result},
    market_correlation::CorrelationSeries,
    market_features::FeatureSet,
    market_numeric as n,
    market_rules::MarketRules,
    policy::content_hash,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CandidateEdge {
    pub left: String,
    pub right: String,
    pub correlation: String,
    pub common_observations: usize,
    pub threshold_status: String,
    pub max_statistic_tail: Option<String>,
    pub status: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CandidateGroup {
    pub id: String,
    pub members: Vec<String>,
    pub name: Option<String>,
    pub status: String,
    pub edge_count: usize,
    pub density: String,
    pub weakest_edge: String,
    pub bridges: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NullSummary {
    pub status: String,
    pub reason: Option<String>,
    pub universe_size: usize,
    pub requested: usize,
    pub completed: usize,
    pub capacity_exceeded: usize,
    pub seed: u64,
    pub pair_products: u64,
    pub pair_comparisons: u64,
    pub fixed_tail_points: usize,
    pub immovable_blocks: usize,
    pub maxima: Vec<String>,
    pub input_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GraphResult {
    pub status: String,
    pub candidate_count: usize,
    pub possible_pairs: usize,
    pub compared_pairs: usize,
    pub insufficient_overlap_pairs: usize,
    pub constant_pairs: usize,
    pub edges: Vec<CandidateEdge>,
    pub groups: Vec<CandidateGroup>,
    pub null: NullSummary,
}
#[derive(Clone, Debug, Serialize)]
struct NullStock {
    code: String,
    values: Vec<Option<f64>>,
    center: f64,
    scale: f64,
    activity_selected: bool,
    dates: Vec<NaiveDate>,
}
fn universe(features: &FeatureSet) -> Result<Vec<NullStock>> {
    let mut out = Vec::new();
    for s in features.features.iter().filter(|s| s.graph_qualified) {
        let latest = s
            .residuals
            .last()
            .ok_or_else(|| DomainError::invalid("residuals", "missing final point"))?;
        let fit = latest
            .fit
            .as_ref()
            .ok_or_else(|| DomainError::invalid("fit", "missing qualified fit"))?;
        if latest
            .fit
            .as_ref()
            .is_some_and(|f| n::number(&f.residual_scale).is_ok_and(|v| v <= 0.))
        {
            return Err(DomainError::invalid(
                "scale",
                "positive frozen scale required",
            ));
        }
        out.push(NullStock {
            code: s.security_id.clone(),
            values: s
                .residuals
                .iter()
                .map(|p| p.residual.as_deref().map(n::number).transpose())
                .collect::<Result<_>>()?,
            center: n::number(&fit.residual_center)?,
            scale: n::number(&fit.residual_scale)?,
            activity_selected: s.activity.anomaly,
            dates: s.residuals.iter().map(|p| p.date).collect(),
        });
    }
    out.sort_by(|a, b| a.code.cmp(&b.code));
    if out
        .windows(2)
        .any(|w| w[0].code == w[1].code || w[0].dates != w[1].dates)
    {
        return Err(DomainError::invalid(
            "graph",
            "duplicate stocks or misaligned dates",
        ));
    }
    Ok(out)
}
fn selected(s: &NullStock, values: &[Option<f64>], rules: &MarketRules) -> Result<bool> {
    let Some(Some(last)) = values.last() else {
        return Ok(false);
    };
    Ok(s.activity_selected
        || n::classification(
            ((last - s.center) / s.scale).abs(),
            n::number(&rules.residual_z_cutoff)?,
            n::number(&rules.boundary_epsilon)?,
        )? == "anomaly")
}
#[cfg(test)]
fn paired(a: &[Option<f64>], b: &[Option<f64>]) -> Vec<(f64, f64)> {
    a.iter()
        .zip(b)
        .filter_map(|(a, b)| Some(((*a)?, (*b)?)))
        .collect()
}
struct Generator(u64);
impl Generator {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }
    fn index(&mut self, n: usize) -> usize {
        let n = n as u64;
        let threshold = n.wrapping_neg() % n;
        loop {
            let x = self.next();
            if x >= threshold {
                return (x % n) as usize;
            }
        }
    }
}
/// Permute whole blocks only within identical masks; no missing slot is imputed.
fn permute(values: &[Option<f64>], block: usize, rng: &mut Generator) -> (Vec<Option<f64>>, usize) {
    let mut groups = BTreeMap::<Vec<bool>, Vec<usize>>::new();
    for (i, b) in values.chunks_exact(block).enumerate() {
        groups
            .entry(b.iter().map(Option::is_some).collect())
            .or_default()
            .push(i);
    }
    let mut out = values.to_vec();
    let mut immovable = 0;
    for indices in groups.values() {
        if indices.len() < 2 {
            immovable += indices.len();
            continue;
        }
        let mut order = indices.clone();
        for i in (1..order.len()).rev() {
            let j = rng.index(i + 1);
            order.swap(i, j);
        }
        for (&dest, &source) in indices.iter().zip(&order) {
            out[dest * block..(dest + 1) * block]
                .copy_from_slice(&values[source * block..(source + 1) * block]);
        }
    }
    (out, immovable)
}
fn tail(exceed: usize, total: usize) -> Result<String> {
    use rust_decimal::Decimal;
    Ok(super::market_series::rounded(
        Decimal::from((exceed + 1) as u64)
            .checked_div(Decimal::from((total + 1) as u64))
            .ok_or_else(|| DomainError::invalid("tail", "invalid null denominator"))?,
    ))
}

pub fn graph(
    features: &FeatureSet,
    rules: &MarketRules,
    date: NaiveDate,
    mut stop: impl FnMut() -> bool,
) -> Result<GraphResult> {
    rules.validate()?;
    if features.rule_hash != rules.fingerprint()? {
        return Err(DomainError::new(
            "context_conflict",
            "rules",
            "graph rules differ from fitted rules",
        ));
    }
    let u = universe(features)?;
    let input_hash = content_hash(&(&u, features.rule_hash.as_str()))?;
    let mut out = GraphResult {
        status: "complete".into(),
        candidate_count: 0,
        possible_pairs: 0,
        compared_pairs: 0,
        insufficient_overlap_pairs: 0,
        constant_pairs: 0,
        edges: vec![],
        groups: vec![],
        null: NullSummary {
            status: "not_evaluated".into(),
            reason: None,
            universe_size: u.len(),
            requested: rules.null_replicates,
            completed: 0,
            capacity_exceeded: 0,
            seed: rules.null_seed,
            pair_products: 0,
            pair_comparisons: 0,
            fixed_tail_points: u.iter().map(|s| s.values.len() % rules.block_length).sum(),
            immovable_blocks: 0,
            maxima: vec![],
            input_hash,
        },
    };
    let candidates = u
        .iter()
        .enumerate()
        .map(|(i, s)| Ok(selected(s, &s.values, rules)?.then_some(i)))
        .collect::<Result<Vec<_>>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    out.candidate_count = candidates.len();
    out.possible_pairs = candidates.len() * (candidates.len().saturating_sub(1)) / 2;
    if candidates.len() > rules.graph_candidate_cap {
        out.status = "graph_capacity_exceeded".into();
        out.null.status = "null_unavailable".into();
        out.null.reason = Some("observed_candidates_over_cap".into());
        return Ok(out);
    }
    let cutoff = n::number(&rules.correlation_cutoff)?;
    let epsilon = n::number(&rules.boundary_epsilon)?;
    let observed = u
        .iter()
        .map(|s| CorrelationSeries::new(s.values.clone()))
        .collect::<Result<Vec<_>>>()?;
    let mut visited = 0usize;
    for (i, &left) in candidates.iter().enumerate() {
        for &right in &candidates[i + 1..] {
            if visited.is_multiple_of(4096) && stop() {
                out.status = "graph_time_or_cancellation_budget".into();
                out.null.status = "null_unavailable".into();
                out.null.reason = Some("observed_time_or_cancellation_budget".into());
                out.edges.clear();
                return Ok(out);
            }
            visited += 1;
            let common = observed[left].overlap(&observed[right]);
            if common < rules.graph_min_overlap {
                out.insufficient_overlap_pairs += 1;
                continue;
            }
            let Some(raw) = observed[left].raw(&observed[right])? else {
                out.constant_pairs += 1;
                continue;
            };
            let r = n::quantize(raw)?;
            out.compared_pairs += 1;
            let status = n::classification(r, cutoff, epsilon)?;
            if status != "normal" {
                out.edges.push(CandidateEdge {
                    left: u[left].code.clone(),
                    right: u[right].code.clone(),
                    correlation: n::store(r)?,
                    common_observations: common,
                    threshold_status: status.into(),
                    max_statistic_tail: None,
                    status: "unvalidated_candidate".into(),
                });
            }
        }
    }
    if u.is_empty() {
        out.null.status = "null_unavailable".into();
        out.null.reason = Some("no_qualified_return_universe".into());
        return Ok(out);
    }
    let mut rng = Generator(rules.null_seed);
    let mut maxima = Vec::new();
    for iteration in 0..rules.null_replicates {
        if stop() {
            out.null.reason = Some("time_or_cancellation_budget".into());
            break;
        }
        let mut resampled = Vec::with_capacity(u.len());
        let mut null_candidates = Vec::new();
        for (i, s) in u.iter().enumerate() {
            let (values, immovable) = permute(&s.values, rules.block_length, &mut rng);
            if iteration == 0 {
                out.null.immovable_blocks += immovable;
            }
            if selected(s, &values, rules)? {
                null_candidates.push(i);
            }
            resampled.push(CorrelationSeries::new(values)?);
        }
        if null_candidates.len() > rules.graph_candidate_cap {
            maxima.push(1.);
            out.null.capacity_exceeded += 1;
            continue;
        }
        let mut maximum: f64 = 0.;
        let mut exhausted = None;
        let mut visited = 0usize;
        'pairs: for (i, &left) in null_candidates.iter().enumerate() {
            for &right in &null_candidates[i + 1..] {
                if visited.is_multiple_of(4096) && stop() {
                    exhausted = Some("time_or_cancellation_budget");
                    break 'pairs;
                }
                visited += 1;
                let common = resampled[left].overlap(&resampled[right]);
                if common < rules.graph_min_overlap {
                    continue;
                }
                let cost = common as u64;
                if out.null.pair_products + cost > rules.null_pair_product_budget {
                    exhausted = Some("pair_product_budget");
                    break 'pairs;
                }
                out.null.pair_products += cost;
                out.null.pair_comparisons += 1;
                if let Some(r) = resampled[left].raw(&resampled[right])? {
                    maximum = maximum.max(r);
                }
            }
        }
        if let Some(reason) = exhausted {
            out.null.reason = Some(reason.into());
            break;
        }
        // Quantization is monotone: max(quantize(r)) == quantize(max(r)).
        maxima.push(n::quantize(maximum)?);
    }
    out.null.completed = maxima.len();
    out.null.maxima = maxima.iter().map(|v| n::store(*v)).collect::<Result<_>>()?;
    out.null.status = if maxima.len() != rules.null_replicates
        || out.null.capacity_exceeded * 20 > rules.null_replicates
    {
        "null_unavailable"
    } else {
        "complete"
    }
    .into();
    if out.null.capacity_exceeded * 20 > rules.null_replicates {
        out.null.reason = Some("more_than_five_percent_null_graphs_over_cap".into());
    }
    if out.null.status == "complete" {
        for edge in &mut out.edges {
            let r = n::number(&edge.correlation)?;
            let p = tail(maxima.iter().filter(|&&m| m >= r).count(), maxima.len())?;
            if edge.threshold_status == "anomaly"
                && n::number(&p)? <= n::number(&rules.null_max_tail_cutoff)?
            {
                edge.status = "passed_registered_null".into();
            }
            edge.max_statistic_tail = Some(p);
        }
    }
    out.groups = groups(date, &features.rule_hash, &out.edges, rules.min_group)?;
    Ok(out)
}
fn groups(
    date: NaiveDate,
    rule: &str,
    edges: &[CandidateEdge],
    minimum: usize,
) -> Result<Vec<CandidateGroup>> {
    let mut output = BTreeMap::new();
    for validated in [false, true] {
        let active = edges
            .iter()
            .filter(|e| {
                e.threshold_status == "anomaly"
                    && (!validated || e.status == "passed_registered_null")
            })
            .collect::<Vec<_>>();
        let mut neighbors = BTreeMap::<String, BTreeSet<String>>::new();
        for edge in &active {
            neighbors
                .entry(edge.left.clone())
                .or_default()
                .insert(edge.right.clone());
            neighbors
                .entry(edge.right.clone())
                .or_default()
                .insert(edge.left.clone());
        }
        let mut seen = BTreeSet::new();
        for start in neighbors.keys() {
            if seen.contains(start) {
                continue;
            }
            let mut pending = vec![start.clone()];
            let mut members = BTreeSet::new();
            while let Some(code) = pending.pop() {
                if !seen.insert(code.clone()) {
                    continue;
                }
                members.insert(code.clone());
                pending.extend(neighbors[&code].iter().cloned());
            }
            if members.len() < minimum {
                continue;
            }
            let links = active
                .iter()
                .filter(|e| members.contains(&e.left) && members.contains(&e.right))
                .copied()
                .collect::<Vec<_>>();
            let members = members.into_iter().collect::<Vec<_>>();
            let weakest = links
                .iter()
                .map(|e| n::number(&e.correlation))
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .min_by(f64::total_cmp)
                .unwrap();
            let group = CandidateGroup {
                id: content_hash(&(date, rule, &members))?,
                status: if validated {
                    "passed_registered_null"
                } else {
                    "unvalidated_candidate"
                }
                .into(),
                name: None,
                edge_count: links.len(),
                density: n::store(
                    2. * links.len() as f64 / (members.len() * (members.len() - 1)) as f64,
                )?,
                weakest_edge: n::store(weakest)?,
                bridges: bridge_count(&members, &links),
                members: members.clone(),
            };
            output.insert(members, group);
        }
    }
    Ok(output.into_values().collect())
}
fn bridge_count(members: &[String], edges: &[&CandidateEdge]) -> usize {
    if members.is_empty() {
        return 0;
    }
    let ids = members
        .iter()
        .enumerate()
        .map(|(i, s)| (s, i))
        .collect::<BTreeMap<_, _>>();
    let mut adj = vec![vec![]; members.len()];
    for e in edges {
        let a = ids[&e.left];
        let b = ids[&e.right];
        adj[a].push(b);
        adj[b].push(a);
    }
    let mut entered = vec![0usize; members.len()];
    let mut low = vec![0usize; members.len()];
    let mut clock = 0usize;
    let mut bridges = 0usize;
    // Iterative Tarjan DFS prevents stack overflow on deep chain graphs.
    let mut stack: Vec<(usize, usize, usize)> = Vec::new();
    for root in 0..members.len() {
        if entered[root] != 0 {
            continue;
        }
        clock += 1;
        entered[root] = clock;
        low[root] = clock;
        stack.push((root, usize::MAX, 0));
        while let Some((v, parent, idx)) = stack.last_mut() {
            let v = *v;
            let parent = *parent;
            if *idx < adj[v].len() {
                let next = adj[v][*idx];
                *idx += 1;
                if next == parent {
                    continue;
                }
                if entered[next] == 0 {
                    clock += 1;
                    entered[next] = clock;
                    low[next] = clock;
                    stack.push((next, v, 0));
                } else {
                    low[v] = low[v].min(entered[next]);
                }
            } else {
                stack.pop();
                if parent != usize::MAX {
                    low[parent] = low[parent].min(low[v]);
                    if low[v] > entered[parent] {
                        bridges += 1;
                    }
                }
            }
        }
    }
    bridges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        market_features::{FitSummary, ResidualPoint, SecurityFeature},
        market_series::{ActivityFeature, ReturnPoint},
    };
    fn fixture(n: usize, rules: &MarketRules, active: bool) -> FeatureSet {
        let start: NaiveDate = "2026-10-01".parse().unwrap();
        let features = (0..n)
            .map(|i| SecurityFeature {
                security_id: format!("{:06}.SZ", i + 1),
                session_date: start + chrono::Duration::days(19),
                source_status: "accepted".into(),
                source_error: None,
                activity: ActivityFeature {
                    status: if active { "anomaly" } else { "normal" }.into(),
                    current_amount: Some("4000000".into()),
                    historical_count: 20,
                    median_amount: Some("2000000".into()),
                    ratio: Some("2".into()),
                    anomaly: active,
                    history_hash: "a".repeat(64),
                },
                price_return: ReturnPoint {
                    status: "qualified".into(),
                    adjusted_change: Some("0.001".into()),
                    raw_close_change: Some("0.001".into()),
                    previous_reference: None,
                    current_reference: None,
                },
                price_context: crate::domain::market_features::PriceContext {
                    current: None,
                    previous_trading_day: None,
                },
                residuals: (0..20)
                    .map(|t| {
                        let r = if t == 19 {
                            0.001
                        } else {
                            ((t * 13) % 19) as f64 / 10000.
                        };
                        ResidualPoint {
                            date: start + chrono::Duration::days(t),
                            status: "normal".into(),
                            residual: Some(n::store(r).unwrap()),
                            z: Some(n::store(r / 0.001).unwrap()),
                            fit: Some(FitSummary {
                                training_from: start - chrono::Duration::days(60),
                                training_to: start - chrono::Duration::days(1),
                                observations: 60,
                                intercept: "0".into(),
                                market_slope: "1".into(),
                                residual_center: "0".into(),
                                residual_scale: "0.001".into(),
                                training_hash: "a".repeat(64),
                            }),
                        }
                    })
                    .collect(),
                graph_qualified: true,
                candidate: active,
            })
            .collect();
        FeatureSet {
            features,
            coverage: vec![],
            factor_level: "market_only".into(),
            rule_hash: rules.fingerprint().unwrap(),
        }
    }
    #[test]
    fn block_permutation_preserves_masks_whole_blocks_and_tail() {
        let values = vec![
            Some(1.),
            None,
            Some(3.),
            Some(4.),
            Some(5.),
            None,
            Some(7.),
            Some(8.),
            Some(9.),
        ];
        let (a, immovable) = permute(&values, 2, &mut Generator(42));
        let (b, _) = permute(&values, 2, &mut Generator(42));
        assert_eq!(a, b);
        assert_eq!(immovable, 0);
        assert_eq!(a[8], Some(9.));
        assert_eq!(
            a.iter().map(Option::is_some).collect::<Vec<_>>(),
            values.iter().map(Option::is_some).collect::<Vec<_>>()
        );
        let mut before = values[..8]
            .chunks(2)
            .map(|b| format!("{b:?}"))
            .collect::<Vec<_>>();
        let mut after = a[..8]
            .chunks(2)
            .map(|b| format!("{b:?}"))
            .collect::<Vec<_>>();
        before.sort();
        after.sort();
        assert_eq!(before, after);
    }
    #[test]
    fn null_uses_unselected_universe_and_fixed_seed_not_only_observed_candidates() {
        let mut rules = MarketRules::baseline();
        rules.null_replicates = 19;
        let mut f = fixture(5, &rules, true);
        f.features[4].activity.anomaly = false;
        f.features[4].candidate = false;
        let date = f.features[0].session_date;
        let a = graph(&f, &rules, date, || false).unwrap();
        let b = graph(&f, &rules, date, || false).unwrap();
        assert_eq!(a.candidate_count, 4);
        assert_eq!(a.null.universe_size, 5);
        assert_eq!(a.null.maxima, b.null.maxima);
        assert_eq!(a.null.completed, 19);
        assert!(
            a.edges
                .iter()
                .all(|e| n::number(e.max_statistic_tail.as_ref().unwrap()).unwrap() > 0.)
        );
        assert!(a.groups.iter().all(|g| g.name.is_none()));
    }
    #[test]
    fn graph_and_null_capacity_budget_and_empty_are_distinct() {
        let mut r = MarketRules::baseline();
        r.null_replicates = 19;
        r.graph_candidate_cap = 3;
        let f = fixture(4, &r, true);
        let date = f.features[0].session_date;
        let observed = graph(&f, &r, date, || false).unwrap();
        assert_eq!(observed.status, "graph_capacity_exceeded");
        assert_eq!(observed.possible_pairs, 6);
        let mut f = fixture(4, &r, false);
        for s in &mut f.features {
            for p in &mut s.residuals[..15] {
                p.residual = Some("0.01".into());
            }
        }
        let out = graph(&f, &r, date, || false).unwrap();
        assert!(out.null.capacity_exceeded > 0);
        assert_eq!(out.null.status, "null_unavailable");
        assert!(out.null.maxima.iter().any(|m| m == "1"));
        r.graph_candidate_cap = 256;
        r.null_pair_product_budget = 1;
        let f = fixture(4, &r, true);
        let out = graph(&f, &r, date, || false).unwrap();
        assert_eq!(out.null.reason.as_deref(), Some("pair_product_budget"));
        assert!(out.edges.iter().all(|e| e.max_statistic_tail.is_none()));
        r.null_pair_product_budget = 700_000_000;
        let f = fixture(4, &r, false);
        let out = graph(&f, &r, date, || false).unwrap();
        assert_eq!(out.null.status, "complete");
        assert!(out.null.maxima.iter().all(|m| m == "0"));
        let out = graph(&f, &r, date, || true).unwrap();
        assert_eq!(
            out.null.reason.as_deref(),
            Some("time_or_cancellation_budget")
        );
    }
    #[test]
    fn common_samples_bridge_chain_and_member_identity_are_explicit() {
        let mut r = MarketRules::baseline();
        r.null_replicates = 19;
        let mut f = fixture(4, &r, true);
        for p in &mut f.features[0].residuals[..6] {
            p.residual = None;
        }
        let out = graph(&f, &r, f.features[0].session_date, || false).unwrap();
        assert_eq!(out.insufficient_overlap_pairs, 3);
        let edge = |a: &str, b: &str| CandidateEdge {
            left: a.into(),
            right: b.into(),
            correlation: "0.8".into(),
            common_observations: 20,
            threshold_status: "anomaly".into(),
            max_statistic_tail: Some("0.01".into()),
            status: "passed_registered_null".into(),
        };
        let edges = vec![edge("a", "b"), edge("b", "c"), edge("c", "d")];
        let groups = groups(f.features[0].session_date, "rule", &edges, 3).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].bridges, 3);
        assert_eq!(groups[0].density, "0.5");
        assert_eq!(groups[0].status, "passed_registered_null");
        assert_eq!(
            groups[0].id,
            content_hash(&(f.features[0].session_date, "rule", vec!["a", "b", "c", "d"])).unwrap()
        );
    }

    #[test]
    fn cached_graph_preserves_reference_edges_null_maxima_and_tail_counts() {
        let mut rules = MarketRules::baseline();
        rules.null_replicates = 19;
        let mut f = fixture(6, &rules, true);
        for (i, s) in f.features.iter_mut().enumerate() {
            for (t, p) in s.residuals.iter_mut().enumerate() {
                if i == 0 && t % 7 == 0 {
                    p.residual = None;
                } else {
                    p.residual = Some(n::store(((t * 13 + i * 7) % 23) as f64 / 10000.).unwrap());
                }
            }
        }
        f.features[5].activity.anomaly = false;
        let u = universe(&f).unwrap();
        let mut rng = Generator(rules.null_seed);
        let mut expected = Vec::new();
        let mut products = 0;
        let mut comparisons = 0;
        for _ in 0..rules.null_replicates {
            let rows = u
                .iter()
                .map(|s| permute(&s.values, rules.block_length, &mut rng).0)
                .collect::<Vec<_>>();
            let candidates = u
                .iter()
                .zip(&rows)
                .enumerate()
                .filter_map(|(i, (s, row))| selected(s, row, &rules).unwrap().then_some(i))
                .collect::<Vec<_>>();
            let mut maximum = 0f64;
            for (i, &left) in candidates.iter().enumerate() {
                for &right in &candidates[i + 1..] {
                    let common = paired(&rows[left], &rows[right]);
                    if common.len() < rules.graph_min_overlap {
                        continue;
                    }
                    comparisons += 1;
                    products += common.len() as u64;
                    if let Some(r) = n::correlation(&common).unwrap() {
                        maximum = maximum.max(r);
                    }
                }
            }
            expected.push(maximum);
        }
        let actual = graph(&f, &rules, f.features[0].session_date, || false).unwrap();
        assert_eq!(actual.null.status, "complete");
        assert_eq!(actual.null.pair_comparisons, comparisons);
        assert_eq!(actual.null.pair_products, products);
        assert_eq!(
            actual.null.maxima,
            expected
                .iter()
                .map(|m| n::store(*m).unwrap())
                .collect::<Vec<_>>()
        );
        for edge in &actual.edges {
            let left = u.iter().find(|s| s.code == edge.left).unwrap();
            let right = u.iter().find(|s| s.code == edge.right).unwrap();
            let r = n::correlation(&paired(&left.values, &right.values))
                .unwrap()
                .unwrap();
            assert_eq!(edge.correlation, n::store(r).unwrap());
            assert_eq!(
                edge.max_statistic_tail,
                Some(tail(expected.iter().filter(|&&m| m >= r).count(), expected.len()).unwrap())
            );
        }
    }
    #[test]
    fn stop_inside_observed_and_null_pair_loops_never_publishes_partial_evidence() {
        let mut rules = MarketRules::baseline();
        rules.null_replicates = 19;
        let f = fixture(100, &rules, true);
        let mut calls = 0;
        let observed = graph(&f, &rules, f.features[0].session_date, || {
            calls += 1;
            calls == 2
        })
        .unwrap();
        assert_eq!(observed.status, "graph_time_or_cancellation_budget");
        assert_eq!(observed.compared_pairs, 4096);
        assert!(observed.edges.is_empty() && observed.groups.is_empty());
        let mut calls = 0;
        let null = graph(&f, &rules, f.features[0].session_date, || {
            calls += 1;
            calls == 5
        })
        .unwrap();
        assert_eq!(null.status, "complete");
        assert_eq!(
            null.null.reason.as_deref(),
            Some("time_or_cancellation_budget")
        );
        assert_eq!(null.null.completed, 0);
        assert_eq!(null.null.pair_comparisons, 4096);
        assert!(null.edges.iter().all(|e| e.max_statistic_tail.is_none()));
    }
    #[test]
    fn iterative_bridge_count_handles_deep_chain_without_stack_overflow() {
        let n = 2500;
        let members: Vec<String> = (0..n).map(|i| format!("{i:06}.SZ")).collect();
        let owned: Vec<CandidateEdge> = (0..n - 1)
            .map(|i| CandidateEdge {
                left: members[i].clone(),
                right: members[i + 1].clone(),
                correlation: "0.9".into(),
                common_observations: 20,
                threshold_status: "above_cutoff".into(),
                max_statistic_tail: None,
                status: "unvalidated_candidate".into(),
            })
            .collect();
        let refs: Vec<&CandidateEdge> = owned.iter().collect();
        assert_eq!(bridge_count(&members, &refs), n - 1);
    }
}
