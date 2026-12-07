use super::{
    error::{DomainError, Result},
    market_numeric as n,
    market_rules::{MarketRules, ReturnPolicy},
    market_series::{self, ActivityFeature, AlignedMarket, ReturnPoint},
    policy::content_hash,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FitSummary {
    pub training_from: NaiveDate,
    pub training_to: NaiveDate,
    pub observations: usize,
    pub intercept: String,
    pub market_slope: String,
    pub residual_center: String,
    pub residual_scale: String,
    pub training_hash: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResidualPoint {
    pub date: NaiveDate,
    pub status: String,
    pub residual: Option<String>,
    pub z: Option<String>,
    pub fit: Option<FitSummary>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SecurityFeature {
    pub security_id: String,
    pub session_date: NaiveDate,
    pub source_status: String,
    pub source_error: Option<DomainError>,
    pub activity: ActivityFeature,
    pub price_return: ReturnPoint,
    pub price_context: PriceContext,
    pub residuals: Vec<ResidualPoint>,
    pub graph_qualified: bool,
    pub candidate: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PriceEvidence {
    pub date: NaiveDate,
    pub raw_close: String,
    pub adj_factor: Option<String>,
    pub reference: super::market_series::MarketReference,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PriceContext {
    pub current: Option<PriceEvidence>,
    pub previous_trading_day: Option<PriceEvidence>,
}
fn price_evidence(row: &super::market_series::MarketObservation) -> PriceEvidence {
    PriceEvidence {
        date: row.date,
        raw_close: row.close.clone(),
        adj_factor: row.adj_factor.clone(),
        reference: row.reference.clone(),
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MarketDayCoverage {
    pub date: NaiveDate,
    pub observed_rows: usize,
    pub valid_returns: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FeatureSet {
    pub features: Vec<SecurityFeature>,
    pub coverage: Vec<MarketDayCoverage>,
    pub factor_level: String,
    pub rule_hash: String,
}

pub fn features(
    input: &AlignedMarket,
    rules: &MarketRules,
    policy: &ReturnPolicy,
) -> Result<FeatureSet> {
    rules.validate()?;
    policy.validate()?;
    if input.dates.is_empty() {
        return Err(DomainError::invalid("calendar", "no scoring date"));
    }
    let days = input.dates.len();
    let last = days - 1;
    let mut returns = Vec::new();
    let mut current_returns = Vec::new();
    for points in &input.points {
        let mut series = Vec::new();
        for t in 0..days {
            let value = market_series::price_return(
                t.checked_sub(1).and_then(|p| points[p].as_ref()),
                points[t].as_ref(),
                policy,
            );
            series.push(
                value
                    .adjusted_change
                    .as_deref()
                    .map(n::number)
                    .transpose()?,
            );
            if t == last {
                current_returns.push(value);
            }
        }
        returns.push(series);
    }
    let counts = (0..days)
        .map(|t| returns.iter().filter(|r| r[t].is_some()).count())
        .collect::<Vec<_>>();
    let sums = (0..days)
        .map(|t| n::sum(returns.iter().filter_map(|r| r[t])))
        .collect::<Vec<_>>();
    let mut out = Vec::new();
    for (i, price_return) in current_returns.into_iter().enumerate() {
        let activity = market_series::activity(&input.points[i], last, rules)?;
        let factor = (0..days)
            .map(|t| {
                let own = returns[i][t];
                let count = counts[t] - usize::from(own.is_some());
                let own_row = input.points[i][t].is_some()
                    || input
                        .rejections
                        .contains_key(&(input.securities[i].clone(), input.dates[t]));
                let denominator = input.roster_counts[t].saturating_sub(usize::from(own_row));
                if !input.complete_market_scope
                    || denominator == 0
                    || count < rules.market_min_members
                    || count * 10000 < denominator * usize::from(rules.market_min_coverage_bps)
                {
                    None
                } else {
                    Some((sums[t] - own.unwrap_or(0.)) / count as f64)
                }
            })
            .collect::<Vec<_>>();
        let mut residuals = Vec::new();
        for t in days.saturating_sub(rules.graph_window)..days {
            residuals.push(score_point(input, i, t, &returns[i], &factor, rules)?);
        }
        let current = residuals.last().expect("nonempty dates");
        let graph_qualified = current.fit.is_some() && current.residual.is_some();
        let candidate = current.status == "anomaly" || activity.anomaly;
        let source_status = if input
            .rejections
            .contains_key(&(input.securities[i].clone(), input.dates[last]))
        {
            "rejected_current"
        } else if input.points[i][last].is_none() {
            "missing_current"
        } else {
            "accepted"
        }
        .into();
        out.push(SecurityFeature {
            security_id: input.securities[i].clone(),
            session_date: input.dates[last],
            source_status,
            source_error: input
                .rejections
                .get(&(input.securities[i].clone(), input.dates[last]))
                .cloned(),
            activity,
            price_return,
            price_context: PriceContext {
                current: input.points[i][last].as_ref().map(price_evidence),
                previous_trading_day: last
                    .checked_sub(1)
                    .and_then(|t| input.points[i][t].as_ref())
                    .map(price_evidence),
            },
            residuals,
            graph_qualified,
            candidate,
        });
    }
    Ok(FeatureSet {
        features: out,
        coverage: (0..days)
            .map(|t| MarketDayCoverage {
                date: input.dates[t],
                observed_rows: input.roster_counts[t],
                valid_returns: counts[t],
            })
            .collect(),
        factor_level: if input.complete_market_scope {
            "market_only"
        } else {
            "unsupported_partial_market_scope"
        }
        .into(),
        rule_hash: rules.fingerprint()?,
    })
}
fn score_point(
    input: &AlignedMarket,
    security: usize,
    t: usize,
    returns: &[Option<f64>],
    factor: &[Option<f64>],
    rules: &MarketRules,
) -> Result<ResidualPoint> {
    let mut out = ResidualPoint {
        date: input.dates[t],
        status: "insufficient_history".into(),
        residual: None,
        z: None,
        fit: None,
    };
    if t < rules.fit_days {
        return Ok(out);
    }
    let Some(y) = returns[t] else {
        out.status = "return_unavailable".into();
        return Ok(out);
    };
    let Some(x) = factor[t] else {
        out.status = "factor_coverage_insufficient".into();
        return Ok(out);
    };
    let start = t - rules.fit_days;
    let rows = (start..t)
        .filter_map(|d| Some((d, factor[d]?, returns[d]?)))
        .collect::<Vec<_>>();
    if rows.len() < rules.fit_min_obs {
        return Ok(out);
    }
    let xy = rows.iter().map(|(_, x, y)| (*x, *y)).collect::<Vec<_>>();
    let (a, b) = match n::qr_market(&xy) {
        Ok(v) => v,
        Err(e) if e.code == "singular_design" => {
            out.status = e.code;
            return Ok(out);
        }
        Err(e) => return Err(e),
    };
    // Stored coefficients are also the coefficients used for scoring and null inputs.
    let a = n::quantize(a)?;
    let b = n::quantize(b)?;
    let history = xy.iter().map(|(x, y)| y - (a + b * x)).collect::<Vec<_>>();
    let center = n::quantize(n::median(&history)?)?;
    let mad = n::median(
        &history
            .iter()
            .map(|r| (r - center).abs())
            .collect::<Vec<_>>(),
    )?;
    let scale = n::quantize(
        (mad * n::number(&rules.mad_multiplier)?).max(n::number(&rules.residual_scale_floor)?),
    )?;
    if scale <= 0. {
        return Err(DomainError::invalid(
            "scale",
            "residual scale rounded to zero",
        ));
    }
    let residual = n::quantize(y - (a + b * x))?;
    let z = n::quantize((residual - center) / scale)?;
    out.status = n::classification(
        z.abs(),
        n::number(&rules.residual_z_cutoff)?,
        n::number(&rules.boundary_epsilon)?,
    )?
    .into();
    out.residual = Some(n::store(residual)?);
    out.z = Some(n::store(z)?);
    out.fit = Some(FitSummary {
        training_from: input.dates[start],
        training_to: input.dates[t - 1],
        observations: rows.len(),
        intercept: n::store(a)?,
        market_slope: n::store(b)?,
        residual_center: n::store(center)?,
        residual_scale: n::store(scale)?,
        training_hash: content_hash(&(input.securities[security].as_str(), &rows))?,
    });
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::market_series::{AlignedMarket, MarketObservation, MarketReference};
    use std::collections::BTreeMap;
    fn fixture() -> AlignedMarket {
        let first: NaiveDate = "2026-07-01".parse().unwrap();
        let dates = (0..81)
            .map(|i| first + chrono::Duration::days(i))
            .collect::<Vec<_>>();
        let securities = (1..=101).map(|i| format!("{i:06}.SZ")).collect::<Vec<_>>();
        let points = securities
            .iter()
            .map(|code| {
                let mut price = 10.;
                dates
                    .iter()
                    .enumerate()
                    .map(|(t, d)| {
                        let common = ((t * 17) % 23) as f64 / 10000. - 0.001;
                        if t > 0 {
                            price *= 1. + common;
                        }
                        Some(MarketObservation {
                            security_id: code.clone(),
                            date: *d,
                            close: format!("{price:.10}"),
                            amount: "2000000".into(),
                            adj_factor: Some("1".into()),
                            reference: MarketReference {
                                input_unit_id: uuid::Uuid::nil(),
                                member_ordinal: t,
                                source_content_hash: "a".repeat(64),
                            },
                        })
                    })
                    .collect()
            })
            .collect();
        AlignedMarket {
            dates,
            securities,
            points,
            roster_counts: vec![101; 81],
            rejections: BTreeMap::new(),
            complete_market_scope: true,
        }
    }
    #[test]
    fn common_market_and_zero_mad_do_not_manufacture_candidates() {
        let input = fixture();
        let out = features(
            &input,
            &MarketRules::baseline(),
            &ReturnPolicy::source_verified().unwrap(),
        )
        .unwrap();
        assert_eq!(out.features.len(), 101);
        assert!(
            out.features
                .iter()
                .all(|s| !s.candidate && s.graph_qualified)
        );
        assert!(
            out.features[0]
                .residuals
                .iter()
                .all(|r| r.fit.as_ref().unwrap().residual_scale == "0.001")
        );
    }
    #[test]
    fn scoring_shock_cannot_change_its_own_training_fit_or_enter_loo_benchmark() {
        let input = fixture();
        let rules = MarketRules::baseline();
        let policy = ReturnPolicy::source_verified().unwrap();
        let original = features(&input, &rules, &policy).unwrap();
        let mut shock = fixture();
        shock.points[0][80].as_mut().unwrap().close = "12".into();
        let changed = features(&shock, &rules, &policy).unwrap();
        let a = original.features[0]
            .residuals
            .last()
            .unwrap()
            .fit
            .as_ref()
            .unwrap();
        let b = changed.features[0]
            .residuals
            .last()
            .unwrap()
            .fit
            .as_ref()
            .unwrap();
        assert_eq!(a.training_hash, b.training_hash);
        assert_eq!(a.intercept, b.intercept);
        assert_eq!(a.market_slope, b.market_slope);
        assert!(changed.features[0].candidate);
        assert_eq!(changed.features.iter().filter(|s| s.candidate).count(), 1);
        // Changing tomorrow cannot rewrite a historical point's fitted evidence.
        assert_eq!(
            content_hash(&&original.features[0].residuals[..19]).unwrap(),
            content_hash(&&changed.features[0].residuals[..19]).unwrap()
        );
    }
    #[test]
    fn partial_universe_and_low_daily_coverage_refuse_market_scoring() {
        let mut input = fixture();
        input.complete_market_scope = false;
        let rules = MarketRules::baseline();
        let policy = ReturnPolicy::source_verified().unwrap();
        let out = features(&input, &rules, &policy).unwrap();
        assert!(out.features.iter().all(|s| !s.graph_qualified));
        assert_eq!(out.factor_level, "unsupported_partial_market_scope");
        input.complete_market_scope = true;
        input.points[1][80] = None;
        let out = features(&input, &rules, &policy).unwrap();
        assert!(!out.features[0].graph_qualified);
        assert_eq!(out.features[1].source_status, "missing_current");
    }
}
