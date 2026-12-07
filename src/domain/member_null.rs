//! Registered family-wise positive-correlation control. Partial computation never yields a valid tail.
use super::{
    error::{DomainError, Result},
    market_numeric as n,
    member_response::{PreparedResponses, ResponseObservation, correlation, peer_mean},
    member_rules::MemberRules,
    policy::content_hash,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberStop {
    Cancelled,
    TimeBudget,
}
impl MemberStop {
    fn reason(self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::TimeBudget => "compute_time_budget",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MemberNullSummary {
    pub status: String,
    pub reason: Option<String>,
    pub method: String,
    pub requested: u16,
    pub completed: usize,
    pub seed: u64,
    pub pair_products: u64,
    pub candidate_count: usize,
    pub eligible_count: usize,
    pub family_hash: String,
    pub input_hash: String,
    pub maxima: Vec<String>,
    pub maxima_hash: String,
    pub limitations: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResponseResult {
    pub observation: ResponseObservation,
    pub max_statistic_tail: Option<String>,
    pub passed: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResponseEvaluation {
    pub null: MemberNullSummary,
    pub results: Vec<ResponseResult>,
}
// SplitMix64 and unbiased Fisher-Yates, fixed to this registered version.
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
fn permute(values: &[f64], block: usize, rng: &mut Generator) -> Vec<f64> {
    let mut order = (0..values.len() / block).collect::<Vec<_>>();
    for i in (1..order.len()).rev() {
        let j = rng.index(i + 1);
        order.swap(i, j);
    }
    order
        .into_iter()
        .flat_map(|b| values[b * block..(b + 1) * block].iter().copied())
        .collect()
}
pub fn evaluate_response(
    prepared: &PreparedResponses,
    rules: &MemberRules,
    stop: impl FnMut() -> Option<MemberStop>,
) -> Result<ResponseEvaluation> {
    rules.validate()?;
    compute(prepared, rules, stop, rules.pair_products_budget)
}
fn compute(
    prepared: &PreparedResponses,
    rules: &MemberRules,
    mut stop: impl FnMut() -> Option<MemberStop>,
    product_budget: u64,
) -> Result<ResponseEvaluation> {
    let days = usize::from(rules.validation_sessions);
    let block = usize::from(rules.null_block_sessions);
    if prepared.observations.len() > rules.max_candidates
        || prepared.series.len() != prepared.securities.len()
        || prepared.series.len() > rules.max_candidates + usize::from(rules.reference_cap)
        || prepared
            .series
            .iter()
            .any(|s| s.len() != days || s.iter().any(|v| !v.is_finite()))
        || prepared.securities.windows(2).any(|c| c[0] >= c[1])
        || prepared.eligible.iter().any(|c| {
            c.own >= prepared.series.len()
                || c.peers.len() < usize::from(rules.minimum_peers)
                || c.peers
                    .iter()
                    .any(|i| *i >= prepared.series.len() || *i == c.own)
        })
    {
        return Err(DomainError::invalid(
            "response_null",
            "bounded complete fixed family required",
        ));
    }
    let family = prepared
        .observations
        .iter()
        .map(|r| &r.security_id)
        .collect::<Vec<_>>();
    let mut out = ResponseEvaluation {
        null: MemberNullSummary {
            status: "incomplete".into(),
            reason: None,
            method: rules.null_method.clone(),
            requested: rules.null_replicates,
            completed: 0,
            seed: rules.null_seed,
            pair_products: 0,
            candidate_count: family.len(),
            eligible_count: prepared.eligible.len(),
            family_hash: content_hash(&family)?,
            input_hash: content_hash(&(
                &prepared.securities,
                &prepared.series,
                &prepared.observations,
                rules.content_hash()?,
            ))?,
            maxima: vec![],
            maxima_hash: String::new(),
            limitations: vec![
                "exploratory_source".into(),
                "market_only_does_not_control_industry_or_style".into(),
                "not_causal_evidence".into(),
                "not_prediction_probability".into(),
                "uncalibrated_block_exchangeability".into(),
            ],
        },
        results: prepared
            .observations
            .iter()
            .cloned()
            .map(|observation| ResponseResult {
                observation,
                max_statistic_tail: None,
                passed: false,
            })
            .collect(),
    };
    if prepared.eligible.is_empty() {
        out.null.status = "unavailable".into();
        out.null.reason = Some("no_complete_nonconstant_response_tests".into());
    } else {
        let mut rng = Generator(rules.null_seed);
        'replicates: for _ in 0..rules.null_replicates {
            if let Some(reason) = stop() {
                out.null.reason = Some(reason.reason().into());
                break;
            }
            let mut resampled = Vec::with_capacity(prepared.series.len());
            for (i, s) in prepared.series.iter().enumerate() {
                if i.is_multiple_of(128)
                    && let Some(reason) = stop()
                {
                    out.null.reason = Some(reason.reason().into());
                    break 'replicates;
                }
                resampled.push(permute(s, block, &mut rng));
            }
            let mut maximum = 0f64;
            for (i, test) in prepared.eligible.iter().enumerate() {
                if i.is_multiple_of(64)
                    && let Some(reason) = stop()
                {
                    out.null.reason = Some(reason.reason().into());
                    break 'replicates;
                }
                if out.null.pair_products + days as u64 > product_budget {
                    out.null.reason = Some("pair_product_budget".into());
                    break 'replicates;
                }
                out.null.pair_products += days as u64;
                let mean = peer_mean(&resampled, &test.peers, days)?;
                let Some(r) = correlation(&resampled[test.own], &mean)? else {
                    out.null.reason = Some("null_constant_reference".into());
                    break 'replicates;
                };
                maximum = maximum.max(r);
            }
            out.null.maxima.push(n::store(maximum)?);
        }
        out.null.completed = out.null.maxima.len();
        if out.null.completed == usize::from(rules.null_replicates) {
            // Cancellation at the completion boundary still prevents a valid tail.
            if let Some(reason) = stop() {
                out.null.reason = Some(reason.reason().into());
            } else {
                out.null.status = "complete".into();
                let maxima = out
                    .null
                    .maxima
                    .iter()
                    .map(|v| n::number(v))
                    .collect::<Result<Vec<_>>>()?;
                for row in &mut out.results {
                    if let Some(observed) = &row.observation.correlation {
                        let observed = n::number(observed)?;
                        let exceeded = maxima.iter().filter(|m| **m >= observed).count();
                        // 1000 is exact in the registered contract; retain exact decimal tail.
                        let tail = rust_decimal::Decimal::from(exceeded + 1)
                            / rust_decimal::Decimal::from(out.null.completed + 1);
                        row.max_statistic_tail = Some(tail.normalize().to_string());
                        row.passed = observed >= n::number(&rules.correlation_cutoff)?
                            && tail
                                <= rust_decimal::Decimal::from_str_exact(&rules.null_tail_cutoff)
                                    .map_err(|_| {
                                    DomainError::invalid("null_tail", "invalid threshold")
                                })?;
                    }
                }
            }
        }
    }
    out.null.maxima_hash = content_hash(&out.null.maxima)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{
        member_reference::ReferenceKind,
        member_response::{prepare_responses, tests::fixture},
    };
    #[test]
    fn registered_null_repeats_exactly_and_keeps_fixed_family_and_limits() {
        let (p, r, w) = fixture();
        let rules = MemberRules::baseline();
        let prepared = prepare_responses(&p, &r, &w, &rules).unwrap();
        let a = evaluate_response(&prepared, &rules, || None).unwrap();
        let b = evaluate_response(&prepared, &rules, || None).unwrap();
        assert_eq!(content_hash(&a).unwrap(), content_hash(&b).unwrap());
        assert_eq!(a.null.completed, 999);
        assert_eq!(a.null.status, "complete");
        assert_eq!(a.null.candidate_count, 7);
        assert_eq!(a.null.eligible_count, 6);
        assert_eq!(a.null.pair_products, 999 * 6 * 20);
        assert!(a.results[0].passed);
        assert!(!a.results[4].passed);
        assert!(!a.results[5].passed);
        assert_eq!(a.results[4].max_statistic_tail.as_deref(), Some("1"));
        assert!(a.results[5].max_statistic_tail.is_none());
        assert!(a.null.limitations.contains(&"not_causal_evidence".into()));
        assert!(
            a.null
                .limitations
                .contains(&"not_prediction_probability".into())
        );
        assert_eq!(
            a.results[0].observation.reference_kind,
            ReferenceKind::PriorValidated
        );
    }
    #[test]
    fn partial_budget_cancellation_and_timeout_never_publish_tails() {
        let (p, r, w) = fixture();
        let rules = MemberRules::baseline();
        let prepared = prepare_responses(&p, &r, &w, &rules).unwrap();
        let limited = compute(&prepared, &rules, || None, 121).unwrap();
        assert_eq!(limited.null.completed, 1);
        assert_eq!(limited.null.reason.as_deref(), Some("pair_product_budget"));
        let mut calls = 0;
        let cancelled = evaluate_response(&prepared, &rules, || {
            calls += 1;
            (calls == 8).then_some(MemberStop::Cancelled)
        })
        .unwrap();
        assert!(cancelled.null.completed > 0);
        assert_eq!(cancelled.null.reason.as_deref(), Some("cancelled"));
        let timed = evaluate_response(&prepared, &rules, || Some(MemberStop::TimeBudget)).unwrap();
        for out in [limited, cancelled, timed] {
            assert_ne!(out.null.status, "complete");
            assert!(
                out.results
                    .iter()
                    .all(|r| !r.passed && r.max_statistic_tail.is_none())
            );
        }
    }
    #[test]
    fn permutation_preserves_whole_blocks_and_changes_security_streams() {
        let v = (0..20).map(f64::from).collect::<Vec<_>>();
        let mut rng = Generator(20261119);
        let a = permute(&v, 5, &mut rng);
        let b = permute(&v, 5, &mut rng);
        assert_ne!(a, b);
        for block in a.chunks(5) {
            assert_eq!(block[0] as usize % 5, 0);
            assert!(block.windows(2).all(|v| v[1] == v[0] + 1.));
        }
        let mut ordered = a;
        ordered.sort_by(f64::total_cmp);
        assert_eq!(ordered, v);
    }
}
