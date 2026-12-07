//! Exact one-anchor-share accounting for an already validated outcome path.
//!
//! The caller supplies visible, ordered action coverage and valuation evidence.
//! Missing action coverage poisons the active ledger; a missing price only omits
//! that day's valuation. Cash distributions are never reinvested.
use super::{
    error::{DomainError, Result},
    state_numeric as n,
};
use rust_decimal::Decimal;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoldingAction {
    pub share_multiplier: Decimal,
    pub cash_per_pre_action_share: Decimal,
}

impl HoldingAction {
    fn is_identity(&self) -> bool {
        self.share_multiplier == Decimal::ONE && self.cash_per_pre_action_share == Decimal::ZERO
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldingValuation {
    Traded(Decimal),
    /// The caller has verified both historical suspension and marking evidence.
    SuspendedMarked(Decimal),
    /// Terminal recovery cash per current share, after the day's action.
    CashSettled(Decimal),
    Missing,
}

#[derive(Clone, Copy, Debug)]
pub struct OutcomeHolding {
    anchor_close: Decimal,
    shares: Option<Decimal>,
    cash: Option<Decimal>,
    settled: bool,
}

fn invalid(reason: &str) -> DomainError {
    DomainError::invalid("outcome_holding", reason)
}

impl OutcomeHolding {
    pub fn new(anchor_close: Decimal) -> Result<Self> {
        if anchor_close <= Decimal::ZERO {
            return Err(invalid("positive raw anchor close required"));
        }
        // One anchor share avoids rounding an initial reciprocal share count.
        // Divide its accumulated value by anchor_close only at the G12 boundary.
        Ok(Self {
            anchor_close,
            shares: Some(Decimal::ONE),
            cash: Some(Decimal::ZERO),
            settled: false,
        })
    }

    pub fn anchor_factor(&self) -> Decimal {
        Decimal::ONE
    }

    /// Advance once with the next ordered observation. `None` is missing action
    /// coverage, not evidence of no action. Use an explicit (1, 0) for the latter.
    /// Errors leave the entire prior ledger unchanged; missing facts return None.
    pub fn advance(
        &mut self,
        action: Option<&HoldingAction>,
        valuation: &HoldingValuation,
    ) -> Result<Option<Decimal>> {
        let mut next = *self;
        let factor = next.apply(action, valuation).map_err(|mut error| {
            error.field = "outcome_holding".into();
            error
        })?;
        *self = next;
        Ok(factor)
    }

    fn apply(
        &mut self,
        action: Option<&HoldingAction>,
        valuation: &HoldingValuation,
    ) -> Result<Option<Decimal>> {
        if let Some(action) = action
            && (action.share_multiplier <= Decimal::ZERO
                || action.cash_per_pre_action_share < Decimal::ZERO)
        {
            return Err(invalid(
                "positive share multiplier and nonnegative cash required",
            ));
        }
        match valuation {
            HoldingValuation::Traded(price) | HoldingValuation::SuspendedMarked(price)
                if *price <= Decimal::ZERO =>
            {
                return Err(invalid(
                    "positive traded or evidenced marked close required",
                ));
            }
            HoldingValuation::CashSettled(cash) if *cash < Decimal::ZERO => {
                return Err(invalid("nonnegative explicit settlement cash required"));
            }
            _ => {}
        }

        if self.settled {
            if !matches!(valuation, HoldingValuation::Missing)
                || action.is_some_and(|action| !action.is_identity())
            {
                return Err(invalid(
                    "settled holdings accept only cash carry with no new action",
                ));
            }
            return self
                .cash
                .map(|cash| n::divide(cash, self.anchor_close))
                .transpose();
        }

        let (Some(shares), Some(cash), Some(action)) = (self.shares, self.cash, action) else {
            // A later endpoint cannot reconstruct unknown intervening cash or
            // share changes. Even explicit settlement cannot invent its shares.
            self.shares = None;
            self.cash = None;
            self.settled = matches!(valuation, HoldingValuation::CashSettled(_));
            return Ok(None);
        };
        let distribution = n::product(shares, action.cash_per_pre_action_share)?;
        let mut cash = n::sum([cash, distribution])?;
        let mut shares = n::product(shares, action.share_multiplier)?;
        let factor = match valuation {
            HoldingValuation::Traded(price) | HoldingValuation::SuspendedMarked(price) => {
                let value = n::sum([n::product(shares, *price)?, cash])?;
                Some(n::divide(value, self.anchor_close)?)
            }
            HoldingValuation::CashSettled(recovery) => {
                cash = n::sum([cash, n::product(shares, *recovery)?])?;
                shares = Decimal::ZERO;
                self.settled = true;
                Some(n::divide(cash, self.anchor_close)?)
            }
            HoldingValuation::Missing => None,
        };
        self.shares = Some(shares);
        self.cash = Some(cash);
        Ok(factor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // All fixtures are synthetic accounting examples, without source claims.
    fn d(value: &str) -> Decimal {
        Decimal::from_str_exact(value).unwrap()
    }

    fn action(multiplier: &str, cash: &str) -> HoldingAction {
        HoldingAction {
            share_multiplier: d(multiplier),
            cash_per_pre_action_share: d(cash),
        }
    }

    fn assert_error<T: std::fmt::Debug>(result: Result<T>, code: &str) {
        let error = result.unwrap_err();
        assert_eq!(error.field, "outcome_holding");
        assert_eq!(error.code, code);
    }

    #[test]
    fn distributions_use_pre_action_shares_before_splits_and_consolidations() {
        let mut holding = OutcomeHolding::new(d("100")).unwrap();
        assert_eq!(holding.anchor_factor(), Decimal::ONE);
        // One share pays 10 cash, then splits into two shares worth 45 each.
        assert_eq!(
            holding
                .advance(Some(&action("2", "10")), &HoldingValuation::Traded(d("45")))
                .unwrap(),
            Some(Decimal::ONE)
        );
        // Both pre-consolidation shares pay 5, then combine into one worth 80.
        assert_eq!(
            holding
                .advance(
                    Some(&action("0.5", "5")),
                    &HoldingValuation::Traded(d("80"))
                )
                .unwrap(),
            Some(Decimal::ONE)
        );
    }

    #[test]
    fn cash_is_retained_without_reinvestment_or_daily_rebalancing() {
        let mut holding = OutcomeHolding::new(d("10")).unwrap();
        assert_eq!(
            holding
                .advance(Some(&action("1", "2")), &HoldingValuation::Traded(d("8")))
                .unwrap(),
            Some(Decimal::ONE)
        );
        assert_eq!(
            holding
                .advance(Some(&action("1", "0")), &HoldingValuation::Traded(d("16")))
                .unwrap(),
            Some(d("1.8"))
        );
    }

    #[test]
    fn missing_intermediate_prices_preserve_actions_for_a_complete_endpoint() {
        let mut holding = OutcomeHolding::new(d("10")).unwrap();
        assert_eq!(
            holding
                .advance(Some(&action("2", "2")), &HoldingValuation::Missing)
                .unwrap(),
            None
        );
        assert_eq!(
            holding
                .advance(Some(&action("1", "0")), &HoldingValuation::Missing)
                .unwrap(),
            None
        );
        assert_eq!(
            holding
                .advance(Some(&action("1", "0")), &HoldingValuation::Traded(d("6")))
                .unwrap(),
            Some(d("1.4"))
        );
    }

    #[test]
    fn missing_action_coverage_cannot_recover_from_later_prices_or_settlement() {
        let mut holding = OutcomeHolding::new(d("10")).unwrap();
        assert_eq!(
            holding
                .advance(None, &HoldingValuation::Traded(d("10")))
                .unwrap(),
            None
        );
        for valuation in [
            HoldingValuation::Traded(d("20")),
            HoldingValuation::SuspendedMarked(d("20")),
            HoldingValuation::CashSettled(Decimal::ZERO),
        ] {
            assert_eq!(
                holding
                    .advance(Some(&action("1", "0")), &valuation)
                    .unwrap(),
                None
            );
        }
        assert_eq!(
            holding.advance(None, &HoldingValuation::Missing).unwrap(),
            None
        );
        assert_error(
            holding.advance(Some(&action("1", "0")), &HoldingValuation::Traded(d("20"))),
            "invalid_schema",
        );
        let mut replay = OutcomeHolding::new(d("10")).unwrap();
        assert_eq!(
            replay
                .advance(Some(&action("1", "0")), &HoldingValuation::Traded(d("20")))
                .unwrap(),
            Some(d("2"))
        );
    }

    #[test]
    fn suspension_requires_an_explicit_mark_on_each_valuation() {
        let mut holding = OutcomeHolding::new(d("10")).unwrap();
        assert_eq!(
            holding
                .advance(
                    Some(&action("1", "0")),
                    &HoldingValuation::SuspendedMarked(d("9"))
                )
                .unwrap(),
            Some(d("0.9"))
        );
        assert_eq!(
            holding
                .advance(Some(&action("1", "0")), &HoldingValuation::Missing)
                .unwrap(),
            None
        );
        assert_eq!(
            holding
                .advance(
                    Some(&action("1", "0")),
                    &HoldingValuation::SuspendedMarked(d("8"))
                )
                .unwrap(),
            Some(d("0.8"))
        );
    }

    #[test]
    fn unknown_recovery_is_not_zero_and_explicit_zero_preserves_previous_cash() {
        let mut unknown = OutcomeHolding::new(d("10")).unwrap();
        assert_eq!(
            unknown
                .advance(Some(&action("1", "0")), &HoldingValuation::Missing)
                .unwrap(),
            None
        );
        let mut lost = OutcomeHolding::new(d("10")).unwrap();
        assert_eq!(
            lost.advance(
                Some(&action("1", "0")),
                &HoldingValuation::CashSettled(Decimal::ZERO)
            )
            .unwrap(),
            Some(Decimal::ZERO)
        );
        assert_eq!(
            lost.advance(None, &HoldingValuation::Missing).unwrap(),
            Some(Decimal::ZERO)
        );

        let mut distributed = OutcomeHolding::new(d("10")).unwrap();
        distributed
            .advance(Some(&action("1", "2")), &HoldingValuation::Missing)
            .unwrap();
        assert_eq!(
            distributed
                .advance(
                    Some(&action("1", "0")),
                    &HoldingValuation::CashSettled(Decimal::ZERO)
                )
                .unwrap(),
            Some(d("0.2"))
        );
    }

    #[test]
    fn settlement_uses_current_shares_and_carries_cash_without_new_coverage() {
        let mut holding = OutcomeHolding::new(d("10")).unwrap();
        assert_eq!(
            holding
                .advance(
                    Some(&action("2", "1")),
                    &HoldingValuation::CashSettled(d("3"))
                )
                .unwrap(),
            Some(d("0.7"))
        );
        for action in [None, Some(action("1", "0")), None] {
            assert_eq!(
                holding
                    .advance(action.as_ref(), &HoldingValuation::Missing)
                    .unwrap(),
                Some(d("0.7"))
            );
        }
    }

    #[test]
    fn settled_cash_cannot_be_paid_twice_marked_or_revived() {
        let mut holding = OutcomeHolding::new(d("10")).unwrap();
        holding
            .advance(
                Some(&action("1", "0")),
                &HoldingValuation::CashSettled(d("7")),
            )
            .unwrap();
        for valuation in [
            HoldingValuation::Traded(d("1")),
            HoldingValuation::SuspendedMarked(d("1")),
            HoldingValuation::CashSettled(d("7")),
            HoldingValuation::CashSettled(Decimal::ZERO),
        ] {
            assert_error(holding.advance(None, &valuation), "invalid_schema");
        }
        for action in [action("2", "0"), action("1", "1")] {
            assert_error(
                holding.advance(Some(&action), &HoldingValuation::Missing),
                "invalid_schema",
            );
        }
        assert_eq!(
            holding.advance(None, &HoldingValuation::Missing).unwrap(),
            Some(d("0.7"))
        );
    }

    #[test]
    fn invalid_prices_actions_and_anchors_do_not_partially_change_the_ledger() {
        for anchor in [Decimal::ZERO, d("-1")] {
            assert_error(OutcomeHolding::new(anchor), "invalid_schema");
        }
        let mut holding = OutcomeHolding::new(d("10")).unwrap();
        for valuation in [
            HoldingValuation::Traded(Decimal::ZERO),
            HoldingValuation::Traded(d("-1")),
            HoldingValuation::SuspendedMarked(Decimal::ZERO),
            HoldingValuation::SuspendedMarked(d("-1")),
            HoldingValuation::CashSettled(d("-1")),
        ] {
            assert_error(
                holding.advance(Some(&action("2", "2")), &valuation),
                "invalid_schema",
            );
        }
        for action in [action("0", "0"), action("-1", "0"), action("1", "-1")] {
            assert_error(
                holding.advance(Some(&action), &HoldingValuation::Missing),
                "invalid_schema",
            );
        }
        assert_eq!(
            holding
                .advance(Some(&action("1", "0")), &HoldingValuation::Traded(d("10")))
                .unwrap(),
            Some(Decimal::ONE)
        );
    }

    #[test]
    fn overflowing_share_change_does_not_leave_its_cash_distribution_applied() {
        let mut holding = OutcomeHolding::new(Decimal::ONE).unwrap();
        let maximum_split = HoldingAction {
            share_multiplier: Decimal::MAX,
            cash_per_pre_action_share: Decimal::ZERO,
        };
        holding
            .advance(Some(&maximum_split), &HoldingValuation::Missing)
            .unwrap();
        assert_error(
            holding.advance(Some(&action("2", "1")), &HoldingValuation::Missing),
            "numeric_overflow",
        );
        assert_eq!(
            holding
                .advance(
                    Some(&action("1", "0")),
                    &HoldingValuation::CashSettled(Decimal::ZERO)
                )
                .unwrap(),
            Some(Decimal::ZERO)
        );
    }

    #[test]
    fn overflowing_valuation_or_ratio_does_not_apply_an_action_or_settlement() {
        let mut holding = OutcomeHolding::new(Decimal::ONE).unwrap();
        let maximum_cash = HoldingAction {
            share_multiplier: Decimal::ONE,
            cash_per_pre_action_share: Decimal::MAX,
        };
        assert_error(
            holding.advance(Some(&maximum_cash), &HoldingValuation::Traded(Decimal::ONE)),
            "numeric_overflow",
        );
        assert_eq!(
            holding
                .advance(
                    Some(&action("1", "0")),
                    &HoldingValuation::Traded(Decimal::ONE)
                )
                .unwrap(),
            Some(Decimal::ONE)
        );

        let minimum = d("0.0000000000000000000000000001");
        let mut tiny = OutcomeHolding::new(minimum).unwrap();
        assert_error(
            tiny.advance(
                Some(&action("1", "0")),
                &HoldingValuation::CashSettled(Decimal::MAX),
            ),
            "numeric_overflow",
        );
        assert_eq!(
            tiny.advance(Some(&action("1", "0")), &HoldingValuation::Traded(minimum))
                .unwrap(),
            Some(Decimal::ONE)
        );
    }

    #[test]
    fn share_products_remain_exact_below_the_twelve_place_output_boundary() {
        let mut holding = OutcomeHolding::new(Decimal::ONE).unwrap();
        holding
            .advance(
                Some(&action("0.0000000000000000000000000002", "0")),
                &HoldingValuation::Missing,
            )
            .unwrap();
        holding
            .advance(Some(&action("0.5", "0")), &HoldingValuation::Missing)
            .unwrap();
        assert_error(
            holding.advance(Some(&action("0.1", "0")), &HoldingValuation::Missing),
            "numeric_overflow",
        );
        assert_eq!(
            holding
                .advance(
                    Some(&action("10000000000000000000000000000", "0")),
                    &HoldingValuation::Traded(Decimal::ONE)
                )
                .unwrap(),
            Some(Decimal::ONE)
        );
    }

    #[test]
    fn cumulative_factor_rounds_once_to_twelve_places_with_ties_even() {
        for (close, expected) in [
            ("0.000000000001", "0"),
            ("0.000000000003", "0.000000000002"),
            ("0.0000000000010000000000000001", "0.000000000001"),
        ] {
            let mut holding = OutcomeHolding::new(d("2")).unwrap();
            assert_eq!(
                holding
                    .advance(Some(&action("1", "0")), &HoldingValuation::Traded(d(close)))
                    .unwrap(),
                Some(d(expected))
            );
        }
    }
}
