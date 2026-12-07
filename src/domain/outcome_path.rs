//! Equal initial units over already qualified, cumulative security factors.
//!
//! Columns retain the same securities throughout the common close path. This
//! module neither selects facts nor infers missing prices, actions or calendars.
use super::{
    error::{DomainError, Result},
    state_numeric as n,
};
use rust_decimal::Decimal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutcomeFactorPoint {
    pub factor: Option<Decimal>,
    pub sample_count: usize,
    pub denominator: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutcomeFactorPath {
    points: Vec<OutcomeFactorPoint>,
}

impl OutcomeFactorPath {
    /// Read-only points preserve the shape and anchor checks made by factor_path.
    pub fn points(&self) -> &[OutcomeFactorPoint] {
        &self.points
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutcomePathStatistics {
    pub endpoint_return: Option<Decimal>,
    pub close_mfe: Option<Decimal>,
    pub close_mae: Option<Decimal>,
    pub close_max_drawdown: Option<Decimal>,
}

fn invalid(reason: &str) -> DomainError {
    DomainError::invalid("outcome_path", reason)
}

fn arithmetic(mut error: DomainError) -> DomainError {
    error.field = "outcome_path".into();
    error
}

/// Aggregate 1..=11 common closes, including the anchor, with a frozen column
/// count. Known anchor factors must equal one; an unknown anchor never recovers.
/// Integer weight units avoid rounding 1/N before computing the mean at G12.
pub fn factor_path(
    rows: &[Vec<Option<Decimal>>],
    maximum_members: usize,
) -> Result<OutcomeFactorPath> {
    if rows.is_empty() || rows.len() > 11 || maximum_members > 10000 {
        return Err(invalid(
            "1..11 rows and a member limit no larger than 10000 required",
        ));
    }
    let anchor = &rows[0];
    let denominator = anchor.len();
    if denominator > maximum_members || rows.iter().any(|row| row.len() != denominator) {
        return Err(invalid(
            "bounded, fixed security columns required for every close",
        ));
    }
    if anchor
        .iter()
        .flatten()
        .any(|factor| *factor != Decimal::ONE)
    {
        return Err(invalid("known anchor factors must equal one"));
    }
    let mut points = Vec::with_capacity(rows.len());
    for row in rows {
        for (factor, anchor_factor) in row.iter().zip(anchor) {
            if factor.is_some_and(|factor| factor < Decimal::ZERO) {
                return Err(invalid("nonnegative cumulative factors required"));
            }
            if anchor_factor.is_none() && factor.is_some() {
                return Err(invalid(
                    "a missing anchor cannot recover from a later factor",
                ));
            }
        }
        let sample_count = row.iter().flatten().count();
        let factor = if denominator > 0 && sample_count == denominator {
            let total = n::sum(row.iter().flatten().copied()).map_err(arithmetic)?;
            Some(n::divide(total, Decimal::from(denominator)).map_err(arithmetic)?)
        } else {
            None
        };
        points.push(OutcomeFactorPoint {
            factor,
            sample_count,
            denominator,
        });
    }
    Ok(OutcomeFactorPath { points })
}

/// Compute only the inclusive prefix ending at end_index. A complete endpoint
/// retains its return across intermediate gaps; path risks require every close.
pub fn path_statistics(
    path: &OutcomeFactorPath,
    end_index: usize,
) -> Result<OutcomePathStatistics> {
    let end = path
        .points
        .get(end_index)
        .ok_or_else(|| invalid("endpoint index must select an existing close"))?;
    let mut result = OutcomePathStatistics {
        endpoint_return: end
            .factor
            .map(|factor| n::difference(factor, Decimal::ONE))
            .transpose()
            .map_err(arithmetic)?,
        close_mfe: None,
        close_mae: None,
        close_max_drawdown: None,
    };
    let prefix = &path.points[..=end_index];
    if prefix.iter().any(|point| point.factor.is_none()) {
        return Ok(result);
    }
    // The complete path includes its unit anchor. A zero current valuation is
    // valid; the running high is at least one and is never a zero denominator.
    let mut high = Decimal::ONE;
    let mut mfe = Decimal::ZERO;
    let mut mae = Decimal::ZERO;
    let mut drawdown = Decimal::ZERO;
    for factor in prefix.iter().filter_map(|point| point.factor) {
        high = high.max(factor);
        if factor > Decimal::ONE {
            mfe = mfe.max(n::difference(factor, Decimal::ONE).map_err(arithmetic)?);
        } else {
            mae = mae.max(n::difference(Decimal::ONE, factor).map_err(arithmetic)?);
        }
        let relative = n::divide(factor, high).map_err(arithmetic)?;
        drawdown = drawdown.max(n::difference(Decimal::ONE, relative).map_err(arithmetic)?);
    }
    result.close_mfe = Some(mfe);
    result.close_mae = Some(mae);
    result.close_max_drawdown = Some(drawdown);
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic cumulative factors only; no claim of source or time validity.
    fn d(value: &str) -> Decimal {
        Decimal::from_str_exact(value).unwrap()
    }

    fn row(values: &[&str]) -> Vec<Option<Decimal>> {
        values
            .iter()
            .map(|value| match *value {
                "?" => None,
                value => Some(d(value)),
            })
            .collect()
    }

    fn assert_error<T: std::fmt::Debug>(result: Result<T>, code: &str) {
        let error = result.unwrap_err();
        assert_eq!(error.field, "outcome_path");
        assert_eq!(error.code, code);
    }

    fn zero_statistics() -> OutcomePathStatistics {
        OutcomePathStatistics {
            endpoint_return: Some(Decimal::ZERO),
            close_mfe: Some(Decimal::ZERO),
            close_mae: Some(Decimal::ZERO),
            close_max_drawdown: Some(Decimal::ZERO),
        }
    }

    #[test]
    fn initial_units_remain_fixed_instead_of_daily_equal_rebalancing() {
        let path = factor_path(&[row(&["1", "1"]), row(&["2", "1"]), row(&["1", "2"])], 2).unwrap();
        assert_eq!(path.points()[1].factor, Some(d("1.5")));
        assert_eq!(path.points()[2].factor, Some(d("1.5")));
        // Daily rebalancing would instead produce 1.5 * ((0.5 + 2)/2)=1.875.
        assert_eq!(
            path_statistics(&path, 2).unwrap(),
            OutcomePathStatistics {
                endpoint_return: Some(d("0.5")),
                close_mfe: Some(d("0.5")),
                close_mae: Some(Decimal::ZERO),
                close_max_drawdown: Some(Decimal::ZERO),
            }
        );
    }

    #[test]
    fn missing_members_keep_the_original_denominator_without_renormalizing() {
        let path = factor_path(&[row(&["1", "1", "1"]), row(&["2", "?", "0"])], 3).unwrap();
        assert_eq!(
            path.points()[1],
            OutcomeFactorPoint {
                factor: None,
                sample_count: 2,
                denominator: 3,
            }
        );
        let stats = path_statistics(&path, 1).unwrap();
        assert_eq!(stats.endpoint_return, None);
        assert_eq!(stats.close_mfe, None);
        assert_eq!(stats.close_mae, None);
        assert_eq!(stats.close_max_drawdown, None);
    }

    #[test]
    fn complete_endpoint_recovers_after_a_gap_but_path_risks_do_not() {
        let path = factor_path(
            &[row(&["1", "1"]), row(&["2", "?"]), row(&["1.2", "0.8"])],
            2,
        )
        .unwrap();
        assert_eq!(path.points()[1].sample_count, 1);
        assert_eq!(path.points()[2].sample_count, 2);
        assert_eq!(
            path_statistics(&path, 2).unwrap(),
            OutcomePathStatistics {
                endpoint_return: Some(Decimal::ZERO),
                close_mfe: None,
                close_mae: None,
                close_max_drawdown: None,
            }
        );
        assert_eq!(path_statistics(&path, 0).unwrap(), zero_statistics());
    }

    #[test]
    fn alternating_security_extremes_never_form_a_fictitious_common_extreme() {
        let path = factor_path(&[row(&["1", "1"]), row(&["2", "0"]), row(&["0", "2"])], 2).unwrap();
        assert!(
            path.points()
                .iter()
                .all(|point| point.factor == Some(Decimal::ONE))
        );
        assert_eq!(path_statistics(&path, 2).unwrap(), zero_statistics());
    }

    #[test]
    fn drawdown_uses_the_running_high_and_only_the_selected_prefix() {
        let path = factor_path(
            &[
                row(&["1"]),
                row(&["2"]),
                row(&["1.5"]),
                row(&["3"]),
                row(&["2"]),
                row(&["?"]),
            ],
            1,
        )
        .unwrap();
        let short = path_statistics(&path, 2).unwrap();
        assert_eq!(short.endpoint_return, Some(d("0.5")));
        assert_eq!(short.close_mfe, Some(Decimal::ONE));
        assert_eq!(short.close_mae, Some(Decimal::ZERO));
        assert_eq!(short.close_max_drawdown, Some(d("0.25")));
        let longer = path_statistics(&path, 4).unwrap();
        assert_eq!(longer.endpoint_return, Some(Decimal::ONE));
        assert_eq!(longer.close_mfe, Some(d("2")));
        assert_eq!(longer.close_max_drawdown, Some(d("0.333333333333")));
        // Future gaps and future peaks never enter an earlier window.
        assert_eq!(path_statistics(&path, 0).unwrap(), zero_statistics());
    }

    #[test]
    fn anchor_keeps_excursions_nonnegative_and_zero_values_are_real_losses() {
        let down = factor_path(&[row(&["1"]), row(&["0.8"])], 1).unwrap();
        assert_eq!(
            path_statistics(&down, 1).unwrap(),
            OutcomePathStatistics {
                endpoint_return: Some(d("-0.2")),
                close_mfe: Some(Decimal::ZERO),
                close_mae: Some(d("0.2")),
                close_max_drawdown: Some(d("0.2")),
            }
        );
        let lost = factor_path(&[row(&["1"]), row(&["0"]), row(&["0"])], 1).unwrap();
        assert_eq!(
            path_statistics(&lost, 2).unwrap(),
            OutcomePathStatistics {
                endpoint_return: Some(d("-1")),
                close_mfe: Some(Decimal::ZERO),
                close_mae: Some(Decimal::ONE),
                close_max_drawdown: Some(Decimal::ONE),
            }
        );
        let half = factor_path(&[row(&["1", "1"]), row(&["0", "1"])], 2).unwrap();
        assert_eq!(
            half.points()[1],
            OutcomeFactorPoint {
                factor: Some(d("0.5")),
                sample_count: 2,
                denominator: 2,
            }
        );
    }

    #[test]
    fn empty_pool_has_no_factor_or_statistics_not_a_zero_return() {
        let path = factor_path(&[vec![], vec![]], 0).unwrap();
        assert_eq!(
            path.points(),
            &[OutcomeFactorPoint {
                factor: None,
                sample_count: 0,
                denominator: 0,
            }; 2]
        );
        for end in 0..2 {
            assert_eq!(
                path_statistics(&path, end).unwrap(),
                OutcomePathStatistics {
                    endpoint_return: None,
                    close_mfe: None,
                    close_mae: None,
                    close_max_drawdown: None,
                }
            );
        }
    }

    #[test]
    fn unknown_anchor_cannot_be_recovered_or_removed_from_the_pool() {
        let path = factor_path(&[row(&["1", "?"]), row(&["2", "?"])], 2).unwrap();
        assert!(path.points().iter().all(|point| point.factor.is_none()
            && point.denominator == 2
            && point.sample_count == 1));
        for later in ["0", "1", "2"] {
            assert_error(
                factor_path(&[row(&["1", "?"]), row(&["2", later])], 2),
                "invalid_schema",
            );
        }
        for anchor in ["0", "0.9", "-1"] {
            assert_error(factor_path(&[row(&[anchor])], 1), "invalid_schema");
        }
    }

    #[test]
    fn integer_weight_units_and_one_mean_rounding_preserve_three_member_totals() {
        let path = factor_path(&[row(&["1", "1", "1"]), row(&["1", "2", "3"])], 3).unwrap();
        assert_eq!(path.points()[0].factor, Some(Decimal::ONE));
        assert_eq!(path.points()[1].factor, Some(d("2")));
        for (factor, expected) in [
            ("0.000000000001", "0"),
            ("0.000000000003", "0.000000000002"),
            ("0.0000000000010000000000000001", "0.000000000001"),
        ] {
            let path = factor_path(&[row(&["1", "1"]), row(&[factor, "0"])], 2).unwrap();
            assert_eq!(path.points()[1].factor, Some(d(expected)));
        }
    }

    #[test]
    fn full_registered_capacity_is_complete_and_excess_shape_is_rejected() {
        let rows = vec![vec![Some(Decimal::ONE); 10000]; 11];
        let path = factor_path(&rows, 10000).unwrap();
        assert_eq!(path.points().len(), 11);
        assert!(path.points().iter().all(|point| point.sample_count == 10000
            && point.denominator == 10000
            && point.factor == Some(Decimal::ONE)));
        assert_eq!(path_statistics(&path, 10).unwrap(), zero_statistics());
        assert_error(path_statistics(&path, 11), "invalid_schema");
        assert_error(path_statistics(&path, usize::MAX), "invalid_schema");
        assert_error(factor_path(&[], 10000), "invalid_schema");
        assert_error(factor_path(&[vec![]], 10001), "invalid_schema");
        assert_error(factor_path(&vec![vec![]; 12], 10000), "invalid_schema");
        assert_error(
            factor_path(&[vec![Some(Decimal::ONE); 10001]], 10000),
            "invalid_schema",
        );
        assert_error(factor_path(&[row(&["1", "1"])], 1), "invalid_schema");
        assert_error(factor_path(&[row(&["1"])], 0), "invalid_schema");
        assert_error(
            factor_path(&[row(&["1", "1"]), row(&["1"])], 2),
            "invalid_schema",
        );
        assert_error(
            factor_path(&[row(&["1"]), row(&["-0.1"])], 1),
            "invalid_schema",
        );
    }

    #[test]
    fn unrepresentable_exact_sums_fail_instead_of_silently_rounding() {
        let anchor = vec![Some(Decimal::ONE); 2];
        for row in [
            vec![Some(Decimal::MAX), Some(Decimal::MAX)],
            vec![
                Some(Decimal::MAX),
                Some(d("0.0000000000000000000000000001")),
            ],
        ] {
            assert_error(factor_path(&[anchor.clone(), row], 2), "numeric_overflow");
        }
    }
}
