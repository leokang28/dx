//! Registered economic statement direction, not sentiment, truth, or subsequent price impact.
use super::{
    comparison_features::feature_conflict,
    comparison_news_facts::{ComparisonNewsDirection as Direction, ComparisonNewsRuleMatch},
    error::Result,
    news_input::Article,
    news_numbers,
    news_result::FactEvidence,
    news_rules::EventKind,
    news_text::{TextField, TextSpan},
    policy::content_hash,
    state_numeric as n,
};
use rust_decimal::Decimal;

pub(super) struct Interpretation {
    pub concrete: bool,
    pub direction: Direction,
    pub matches: Vec<ComparisonNewsRuleMatch>,
    pub reasons: Vec<String>,
}
impl Interpretation {
    pub fn unknown(reason: &str) -> Self {
        Self {
            concrete: false,
            direction: Direction::Unknown,
            matches: vec![],
            reasons: vec![reason.into()],
        }
    }
}

pub(super) fn combine(directions: impl IntoIterator<Item = Direction>) -> Direction {
    let (mut positive, mut negative, mut unknown, mut any) = (false, false, false, false);
    for direction in directions {
        any = true;
        match direction {
            Direction::Positive => positive = true,
            Direction::Negative => negative = true,
            Direction::Mixed => {
                positive = true;
                negative = true;
            }
            Direction::Unknown => unknown = true,
        }
    }
    if !any || unknown {
        Direction::Unknown
    } else if positive && negative {
        Direction::Mixed
    } else if positive {
        Direction::Positive
    } else {
        Direction::Negative
    }
}

/// Reparse the complete bounded original excerpt, then restore original UTF-8 offsets.
/// This validates the numeric value, unit, raw text and range without allocating a source-sized prefix.
fn verify_numbers(fact: &FactEvidence) -> Result<()> {
    let article = Article {
        public_id: "comparison-numeric-check".into(),
        source: "internal".into(),
        source_item_id: "comparison-numeric-check".into(),
        published_at: chrono::DateTime::UNIX_EPOCH,
        title: (fact.fact.evidence.field == TextField::Title).then(|| fact.quote.clone()),
        content: (fact.fact.evidence.field == TextField::Body).then(|| fact.quote.clone()),
        source_url: None,
    };
    let span = TextSpan {
        field: fact.fact.evidence.field.clone(),
        start: 0,
        end: fact.quote.len(),
    };
    let mut expected = news_numbers::numbers(&article, &span)?;
    let restore = |span: &mut TextSpan| -> Result<()> {
        span.start = span
            .start
            .checked_add(fact.fact.evidence.start)
            .ok_or_else(|| feature_conflict("comparison_news_numeric_span"))?;
        span.end = span
            .end
            .checked_add(fact.fact.evidence.start)
            .ok_or_else(|| feature_conflict("comparison_news_numeric_span"))?;
        Ok(())
    };
    for mention in &mut expected.mentions {
        restore(&mut mention.span)?;
    }
    for range in &mut expected.ranges {
        restore(&mut range.connector)?;
    }
    if content_hash(&expected)? != content_hash(&fact.fact.numbers)? {
        return Err(feature_conflict("comparison_news_numeric_evidence"));
    }
    Ok(())
}

fn blockers(text: &str) -> bool {
    [
        "未能",
        "未获",
        "未中标",
        "未签订",
        "未签署",
        "未披露",
        "未出现",
        "未达成",
        "未完成",
        "无法",
        "拒绝",
        "放弃",
        "并未",
        "尚未",
        "不是",
        "并非",
        "不涉及",
        "不存在",
        "否认",
        "不代表",
        "不保证",
        "不构成",
        "并不",
        "如果",
        "假如",
        "倘若",
        "一旦",
        "若能",
        "是否",
        "能否",
        "有望",
        "可能",
        "预计",
        "预期",
        "业绩预告",
        "预测",
        "计划",
        "意向",
        "拟签",
        "拟中标",
    ]
    .iter()
    .any(|term| text.contains(term))
}

pub(super) fn interpret(fact: &FactEvidence, title_only: bool) -> Result<Interpretation> {
    if fact.quote_span != fact.fact.evidence {
        return Ok(Interpretation::unknown("fact_excerpt_truncated"));
    }
    verify_numbers(fact)?;
    if title_only || fact.fact.evidence.field != TextField::Body {
        return Ok(Interpretation::unknown("title_is_not_complete_body_fact"));
    }
    if !matches!(fact.fact.status.as_str(), "reported" | "cancelled") || blockers(&fact.quote) {
        return Ok(Interpretation::unknown(
            "statement_not_realized_or_ambiguous",
        ));
    }
    let parsed = fact
        .fact
        .numbers
        .mentions
        .iter()
        .enumerate()
        .filter(|(_, mention)| mention.status == "parsed")
        .map(|(i, mention)| {
            Ok((
                i,
                mention,
                n::number(
                    mention
                        .value
                        .as_deref()
                        .ok_or_else(|| feature_conflict("comparison_news_numeric_evidence"))?,
                )?,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    let positive_money = parsed
        .iter()
        .any(|(_, m, v)| m.unit.as_deref() == Some("money") && *v > Decimal::ZERO);
    let concrete = match fact.fact.kind {
        EventKind::Order => positive_money,
        EventKind::Earnings => {
            fact.fact.status == "reported"
                && parsed.iter().any(|(_, m, v)| {
                    (m.unit.as_deref() == Some("money") && *v > Decimal::ZERO)
                        || (m.unit.as_deref() == Some("percent") && !v.is_zero())
                })
        }
        EventKind::CapacityProduct => {
            fact.fact.status == "reported"
                && parsed.iter().any(|(_, m, v)| {
                    matches!(
                        m.unit.as_deref(),
                        Some("money" | "tonne" | "device" | "set" | "vehicle")
                    ) && *v > Decimal::ZERO
                })
        }
        _ => false,
    };
    let mut matches = Vec::new();
    let mut reasons = Vec::new();
    let mut incomplete_direction = !fact.fact.numbers.ranges.is_empty();
    if incomplete_direction {
        reasons.push("directional_numeric_range_not_resolved".into());
    }
    if !concrete {
        reasons.push("concrete_quantitative_fact_not_established".into());
    }
    match fact.fact.kind {
        EventKind::Earnings if fact.fact.status == "reported" => {
            for (index, mention, value) in &parsed {
                if mention.unit.as_deref() != Some("percent") {
                    continue;
                }
                if value.is_zero() {
                    incomplete_direction = true;
                    reasons.push("zero_metric_change_has_no_direction".into());
                    continue;
                }
                // Ranges need interval interpretation; never select a favorable endpoint.
                if fact
                    .fact
                    .numbers
                    .ranges
                    .iter()
                    .any(|r| r.left == *index || r.right == *index)
                {
                    continue;
                }
                let offset = mention
                    .span
                    .start
                    .checked_sub(fact.fact.evidence.start)
                    .ok_or_else(|| feature_conflict("comparison_news_numeric_span"))?;
                let prefix = fact
                    .quote
                    .get(..offset)
                    .ok_or_else(|| feature_conflict("comparison_news_numeric_span"))?
                    .trim_end()
                    .trim_end_matches([':', '：'])
                    .trim_end();
                let before = matches.len();
                for (ending, increase) in [
                    ("净利润同比增长", true),
                    ("净利润同比增加", true),
                    ("净利润同比下降", false),
                    ("净利润同比减少", false),
                    ("营业收入同比增长", true),
                    ("营业收入同比增加", true),
                    ("营业收入同比下降", false),
                    ("营业收入同比减少", false),
                    ("营收同比增长", true),
                    ("营收同比增加", true),
                    ("营收同比下降", false),
                    ("营收同比减少", false),
                    ("亏损同比收窄", true),
                    ("亏损同比扩大", false),
                ] {
                    if prefix.ends_with(ending) {
                        matches.push(ComparisonNewsRuleMatch {
                            rule: if increase {
                                "earnings_metric_improvement"
                            } else {
                                "earnings_metric_deterioration"
                            }
                            .into(),
                            direction: if (*value > Decimal::ZERO) == increase {
                                Direction::Positive
                            } else {
                                Direction::Negative
                            },
                            numeric_mention: Some(*index),
                        });
                        break;
                    }
                }
                if matches.len() == before {
                    incomplete_direction = true;
                    reasons.push("economic_metric_not_registered".into());
                }
            }
            if positive_money {
                for (term, rule, direction) in [
                    ("扭亏为盈", "earnings_turns_profitable", Direction::Positive),
                    ("由盈转亏", "earnings_turns_loss", Direction::Negative),
                ] {
                    if fact.quote.contains(term) {
                        matches.push(ComparisonNewsRuleMatch {
                            rule: rule.into(),
                            direction,
                            numeric_mention: None,
                        });
                    }
                }
            }
        }
        EventKind::Order if concrete => {
            if fact.fact.status == "cancelled"
                && [
                    "并签订",
                    "同时签订",
                    "又签订",
                    "重新签订",
                    "再次签订",
                    "并中标",
                    "同时中标",
                ]
                .iter()
                .any(|term| fact.quote.contains(term))
            {
                incomplete_direction = true;
                reasons.push("compound_order_actions_not_resolved".into());
            }
            if fact.fact.status == "reported"
                && ["签订", "签署", "中标"]
                    .iter()
                    .any(|term| fact.quote.contains(term))
            {
                matches.push(ComparisonNewsRuleMatch {
                    rule: "reported_new_order".into(),
                    direction: Direction::Positive,
                    numeric_mention: None,
                });
            } else if fact.fact.status == "cancelled"
                && [
                    "取消订单",
                    "订单取消",
                    "终止合同",
                    "合同终止",
                    "取消合同",
                    "合同取消",
                    "终止订单",
                    "订单终止",
                ]
                .iter()
                .any(|term| fact.quote.contains(term))
            {
                matches.push(ComparisonNewsRuleMatch {
                    rule: "reported_order_cancellation".into(),
                    direction: Direction::Negative,
                    numeric_mention: None,
                });
            }
        }
        _ => {}
    }
    let direction = if incomplete_direction {
        Direction::Unknown
    } else {
        combine(matches.iter().map(|m| m.direction))
    };
    if direction == Direction::Unknown {
        reasons.push("economic_direction_not_established".into());
    }
    reasons.sort();
    reasons.dedup();
    Ok(Interpretation {
        concrete,
        direction,
        matches,
        reasons,
    })
}
