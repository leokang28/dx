//! Reference selection uses only freeze-date exact amounts; missing future peers never change weights.
use super::{
    error::{DomainError, Result},
    market_features::SecurityFeature,
    market_series::MarketReference,
    member_pools::FrozenPools,
    member_rules::MemberRules,
    value::Exact,
};
use chrono::NaiveDate;
use rust_decimal::{Decimal, RoundingStrategy};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceKind {
    PriorValidated,
    Bootstrap,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReferenceMember {
    pub security_id: String,
    pub freeze_amount: String,
    pub reference: MarketReference,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReferenceExclusion {
    pub security_id: String,
    pub reason: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrozenReferences {
    pub session_date: NaiveDate,
    pub formal: Vec<ReferenceMember>,
    pub formal_exclusions: Vec<ReferenceExclusion>,
    pub response_kind: ReferenceKind,
    pub response: Vec<ReferenceMember>,
    pub bootstrap_exclusions: Vec<ReferenceExclusion>,
}
pub(super) fn feature_index(
    features: &[SecurityFeature],
    date: NaiveDate,
) -> Result<BTreeMap<&str, &SecurityFeature>> {
    if features.len() > 10000 {
        return Err(DomainError::new(
            "capacity_exceeded",
            "features",
            "at most 10000 securities",
        ));
    }
    let mut index = BTreeMap::new();
    for f in features {
        if f.session_date != date || index.insert(f.security_id.as_str(), f).is_some() {
            return Err(DomainError::new(
                "context_conflict",
                "features",
                "unique features at the specified session required",
            ));
        }
    }
    Ok(index)
}
fn select(
    codes: impl Iterator<Item = String>,
    features: &BTreeMap<&str, &SecurityFeature>,
    rules: &MemberRules,
) -> Result<(Vec<ReferenceMember>, Vec<ReferenceExclusion>)> {
    let mut ranked = Vec::new();
    let mut exclusions = Vec::new();
    let mut seen = BTreeSet::new();
    for code in codes {
        if !seen.insert(code.clone()) {
            return Err(DomainError::invalid("reference_pool", "duplicate security"));
        }
        let row = features
            .get(code.as_str())
            .and_then(|f| (f.source_status == "accepted").then_some(*f));
        let amount = row.and_then(|f| f.activity.current_amount.as_deref());
        let reference = row
            .and_then(|f| f.price_context.current.as_ref())
            .filter(|p| Some(p.date) == row.map(|f| f.session_date));
        if let (Some(amount), Some(price)) = (amount, reference) {
            let exact = Exact::parse(amount)?;
            exact.nonnegative("freeze_amount")?;
            if exact > Exact::parse("0")? {
                ranked.push((
                    exact,
                    ReferenceMember {
                        security_id: code,
                        freeze_amount: amount.into(),
                        reference: price.reference.clone(),
                    },
                ));
                continue;
            }
            exclusions.push(ReferenceExclusion {
                security_id: code,
                reason: "nonpositive_freeze_amount".into(),
            });
        } else {
            exclusions.push(ReferenceExclusion {
                security_id: code,
                reason: "freeze_amount_unavailable".into(),
            });
        }
    }
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.security_id.cmp(&b.1.security_id)));
    exclusions.extend(
        ranked
            .iter()
            .skip(usize::from(rules.reference_cap))
            .map(|(_, m)| ReferenceExclusion {
                security_id: m.security_id.clone(),
                reason: "reference_cap".into(),
            }),
    );
    exclusions.sort_by(|a, b| a.security_id.cmp(&b.security_id));
    Ok((
        ranked
            .into_iter()
            .take(usize::from(rules.reference_cap))
            .map(|(_, m)| m)
            .collect(),
        exclusions,
    ))
}
pub fn freeze_references(
    pools: &FrozenPools,
    date: NaiveDate,
    features: &[SecurityFeature],
    rules: &MemberRules,
) -> Result<FrozenReferences> {
    rules.validate()?;
    let index = feature_index(features, date)?;
    let (formal, formal_exclusions) = select(pools.validation.iter().cloned(), &index, rules)?;
    let (response_kind, response, bootstrap_exclusions) =
        if formal.len() > usize::from(rules.minimum_peers) {
            (ReferenceKind::PriorValidated, formal.clone(), vec![])
        } else {
            let (bootstrap, excluded) = select(
                pools.discovery.iter().map(|m| m.security_id.clone()),
                &index,
                rules,
            )?;
            (ReferenceKind::Bootstrap, bootstrap, excluded)
        };
    Ok(FrozenReferences {
        session_date: date,
        formal,
        formal_exclusions,
        response_kind,
        response,
        bootstrap_exclusions,
    })
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChangeEvidence {
    pub security_id: String,
    pub adjusted_change: Option<String>,
    pub previous_reference: Option<MarketReference>,
    pub current_reference: Option<MarketReference>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RelativeStrength {
    pub security_id: String,
    pub status: String,
    pub reasons: Vec<String>,
    pub own: ChangeEvidence,
    pub peers: Vec<ChangeEvidence>,
    pub missing_peers: Vec<String>,
    pub denominator: usize,
    pub peer_mean_change: Option<String>,
    pub relative_change: Option<String>,
}
fn change(code: &str, index: &BTreeMap<&str, &SecurityFeature>) -> ChangeEvidence {
    let row = index.get(code).map(|f| &f.price_return);
    let qualified = row.filter(|r| {
        r.status == "qualified" && r.previous_reference.is_some() && r.current_reference.is_some()
    });
    ChangeEvidence {
        security_id: code.into(),
        adjusted_change: qualified.and_then(|r| r.adjusted_change.clone()),
        previous_reference: row.and_then(|r| r.previous_reference.clone()),
        current_reference: row.and_then(|r| r.current_reference.clone()),
    }
}
fn decimal(s: &str) -> Result<Decimal> {
    let d = Decimal::from_str_exact(s)
        .map_err(|_| DomainError::invalid("price_change", "invalid exact analytic change"))?;
    if d.scale() > 12 || s.contains(['e', 'E', '+']) {
        return Err(DomainError::invalid(
            "price_change",
            "registered 12dp decimal string required",
        ));
    }
    Ok(d)
}
fn rounded(d: Decimal) -> String {
    d.round_dp_with_strategy(12, RoundingStrategy::MidpointNearestEven)
        .normalize()
        .to_string()
}
pub fn relative_strength(
    codes: &[String],
    references: &FrozenReferences,
    date: NaiveDate,
    features: &[SecurityFeature],
    rules: &MemberRules,
) -> Result<Vec<RelativeStrength>> {
    rules.validate()?;
    let index = feature_index(features, date)?;
    if codes.len() > rules.max_candidates || date < references.session_date {
        return Err(DomainError::invalid(
            "relative_strength",
            "bounded evaluation after freeze required",
        ));
    }
    let mut output = Vec::new();
    for code in codes {
        let own = change(code, &index);
        let peers = references
            .formal
            .iter()
            .filter(|p| p.security_id != *code)
            .map(|p| change(&p.security_id, &index))
            .collect::<Vec<_>>();
        let missing_peers = peers
            .iter()
            .filter(|p| p.adjusted_change.is_none())
            .map(|p| p.security_id.clone())
            .collect::<Vec<_>>();
        let mut reasons = Vec::new();
        if references.formal.len() <= usize::from(rules.minimum_peers) {
            reasons.push("formal_reference_pool_insufficient".into());
        }
        if peers.len() < usize::from(rules.minimum_peers) {
            reasons.push("leave_one_out_peers_insufficient".into());
        }
        if own.adjusted_change.is_none() {
            reasons.push("own_return_unavailable".into());
        }
        if !missing_peers.is_empty() {
            reasons.push("frozen_peer_return_unavailable".into());
        }
        let mut result = RelativeStrength {
            security_id: code.clone(),
            status: "unknown".into(),
            reasons,
            own,
            denominator: peers.len(),
            peers,
            missing_peers,
            peer_mean_change: None,
            relative_change: None,
        };
        if result.reasons.is_empty() {
            let overflow = || {
                DomainError::new(
                    "numeric_overflow",
                    "relative_strength",
                    "exact arithmetic exceeds decimal capacity",
                )
            };
            let total = result.peers.iter().try_fold(Decimal::ZERO, |acc, p| {
                acc.checked_add(decimal(
                    p.adjusted_change.as_deref().expect("qualified peer"),
                )?)
                .ok_or_else(overflow)
            })?;
            let mean = total
                .checked_div(Decimal::from(result.denominator))
                .ok_or_else(overflow)?;
            let own = decimal(
                result
                    .own
                    .adjusted_change
                    .as_deref()
                    .expect("qualified own return"),
            )?;
            result.relative_change = Some(rounded(own.checked_sub(mean).ok_or_else(overflow)?));
            result.peer_mean_change = Some(rounded(mean));
            result.status = "qualified".into();
        }
        output.push(result);
    }
    Ok(output)
}

#[cfg(test)]
#[path = "member_reference_tests.rs"]
pub(crate) mod tests;
