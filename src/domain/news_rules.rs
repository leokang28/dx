use super::{
    error::{DomainError, Result},
    news_text::NORMALIZER,
    policy::content_hash,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    Order,
    Earnings,
    CapacityProduct,
    PolicyRegulation,
    ClarificationRisk,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventRule {
    pub kind: EventKind,
    pub priority: u8,
    pub phrases: Vec<String>,
    pub context_any: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewsRules {
    pub version: String,
    pub normalizer: String,
    pub numeric_parser: String,
    pub dedup_window_seconds: i64,
    pub near_duplicate_milli: u16,
    pub near_pair_budget: usize,
    pub rules: Vec<EventRule>,
}
impl NewsRules {
    pub fn baseline() -> Self {
        let rule = |kind, priority, phrases: &[&str], context: &[&str]| EventRule {
            kind,
            priority,
            phrases: phrases.iter().map(|s| s.to_string()).collect(),
            context_any: context.iter().map(|s| s.to_string()).collect(),
        };
        Self {
            version: "m1-news-baseline-v1".into(),
            normalizer: NORMALIZER.into(),
            numeric_parser: "news-numeric-v1".into(),
            dedup_window_seconds: 604800,
            near_duplicate_milli: 850,
            near_pair_budget: 100_000,
            rules: vec![
                rule(
                    EventKind::ClarificationRisk,
                    1,
                    &["澄清", "否认", "不存在", "不涉及", "风险提示"],
                    &[],
                ),
                rule(EventKind::Order, 2, &["签订", "中标", "合同", "订单"], &[]),
                rule(EventKind::Earnings, 3, &["营收", "净利润", "业绩预告"], &[]),
                rule(
                    EventKind::CapacityProduct,
                    4,
                    &["投产", "扩产", "产能", "发布产品", "新品", "新产品"],
                    &[],
                ),
                rule(
                    EventKind::PolicyRegulation,
                    5,
                    &["发布", "印发", "征求意见", "监管", "处罚"],
                    &[
                        "政策",
                        "监管",
                        "处罚",
                        "政府",
                        "国务院",
                        "办法",
                        "意见",
                        "通知",
                        "条例",
                        "规则",
                        "规定",
                        "财政部",
                        "工信部",
                        "证监会",
                    ],
                ),
            ],
        }
    }
    pub fn validate(&self) -> Result<()> {
        if self.version.trim().is_empty()
            || self.version.len() > 128
            || self.normalizer != NORMALIZER
            || self.numeric_parser != "news-numeric-v1"
            || !(1..=604800).contains(&self.dedup_window_seconds)
            || !(1..=1000).contains(&self.near_duplicate_milli)
            || !(1..=1_000_000).contains(&self.near_pair_budget)
            || self.rules.len() != 5
        {
            return Err(DomainError::invalid(
                "news_rules",
                "complete versioned news rules required",
            ));
        }
        let mut kinds = BTreeSet::new();
        let mut priorities = BTreeSet::new();
        for rule in &self.rules {
            if !kinds.insert(rule.kind)
                || !priorities.insert(rule.priority)
                || rule.phrases.is_empty()
                || rule.phrases.len() > 64
                || rule.context_any.len() > 64
                || rule
                    .phrases
                    .iter()
                    .chain(&rule.context_any)
                    .any(|p| p.trim().is_empty() || p.len() > 128)
            {
                return Err(DomainError::invalid(
                    "news_rules",
                    "duplicate or missing rule, priority or bounded phrase",
                ));
            }
        }
        Ok(())
    }
    pub fn fingerprint(&self) -> Result<String> {
        self.validate()?;
        content_hash(self)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn frozen_rules_are_complete_and_changes_have_new_fingerprints() {
        let base = NewsRules::baseline();
        base.validate().unwrap();
        let mut changed = base.clone();
        changed.rules[0].phrases.push("重大风险".into());
        assert_ne!(base.fingerprint().unwrap(), changed.fingerprint().unwrap());
        let mut absent = base.clone();
        absent.rules.pop();
        assert!(absent.validate().is_err());
        let mut duplicate = base.clone();
        duplicate.rules[0].priority = duplicate.rules[1].priority;
        assert!(duplicate.validate().is_err());
        let mut unknown = base;
        unknown.numeric_parser = "unregistered".into();
        assert!(unknown.validate().is_err());
    }
}
