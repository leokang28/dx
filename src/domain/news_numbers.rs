//! Conservative numeric extraction. Unparsed evidence is retained, never guessed.
use super::{
    error::{DomainError, Result},
    news_input::Article,
    news_text::TextSpan,
    value::Exact,
};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct NumericMention {
    pub span: TextSpan,
    pub raw: String,
    pub number_text: String,
    pub value: Option<String>,
    pub magnitude: String,
    pub unit: Option<String>,
    pub currency: Option<String>,
    pub status: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct NumericRange {
    pub left: usize,
    pub right: usize,
    pub connector: TextSpan,
    pub status: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct NumericEvidence {
    pub mentions: Vec<NumericMention>,
    pub ranges: Vec<NumericRange>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct NamedEvidence {
    pub name: String,
    pub span: TextSpan,
}
pub fn qualifiers(article: &Article, span: &TextSpan) -> Result<Vec<NamedEvidence>> {
    named_terms(
        article,
        span,
        &[
            "拟",
            "计划",
            "意向",
            "终止",
            "取消",
            "尚未",
            "未签署",
            "不涉及",
            "不存在",
            "不是",
            "并非",
            "否认",
            "澄清",
            "亏损",
            "扭亏",
            "同比",
            "环比",
            "预计",
            "预期",
            "不低于",
            "不超过",
            "至少",
            "至多",
        ],
    )
}
fn named_terms(article: &Article, span: &TextSpan, terms: &[&str]) -> Result<Vec<NamedEvidence>> {
    let text = span.text(article)?;
    let mut found = Vec::new();
    for term in terms {
        for (offset, _) in text.match_indices(term) {
            found.push(NamedEvidence {
                name: (*term).into(),
                span: TextSpan {
                    field: span.field.clone(),
                    start: span.start + offset,
                    end: span.start + offset + term.len(),
                },
            });
        }
    }
    found.sort_by(|a, b| a.span.cmp(&b.span));
    Ok(found)
}
pub fn periods(article: &Article, span: &TextSpan) -> Result<Vec<NamedEvidence>> {
    let mut result = named_terms(
        article,
        span,
        &[
            "前三季度",
            "第一季度",
            "第二季度",
            "第三季度",
            "第四季度",
            "一季度",
            "二季度",
            "三季度",
            "四季度",
            "上半年",
            "下半年",
            "年度",
            "本期",
            "去年",
            "今年",
            "上年同期",
        ],
    )?;
    let text = span.text(article)?;
    for (index, _) in text.char_indices() {
        if text
            .as_bytes()
            .get(index..index + 4)
            .is_some_and(|s| s.iter().all(u8::is_ascii_digit))
            && text.get(index + 4..).is_some_and(|s| s.starts_with('年'))
            && (index == 0 || !text.as_bytes()[index - 1].is_ascii_digit())
        {
            result.push(NamedEvidence {
                name: text[index..index + 7].into(),
                span: TextSpan {
                    field: span.field.clone(),
                    start: span.start + index,
                    end: span.start + index + 7,
                },
            });
        }
    }
    result.sort_by(|a, b| a.span.cmp(&b.span));
    let copy = result.clone();
    result.retain(|short| {
        !copy.iter().any(|long| {
            long.span.start <= short.span.start
                && long.span.end >= short.span.end
                && long.span != short.span
        })
    });
    Ok(result)
}

fn suffix(
    text: &str,
) -> (
    usize,
    &'static str,
    Option<&'static str>,
    Option<&'static str>,
) {
    let spaces = text.len() - text.trim_start().len();
    let text = &text[spaces..];
    let mut used = 0;
    let mut scale = "1";
    for (word, multiplier) in [
        ("万亿", "1000000000000"),
        ("亿", "100000000"),
        ("万", "10000"),
        ("千", "1000"),
    ] {
        if text.starts_with(word) {
            used = word.len();
            scale = multiplier;
            break;
        }
    }
    let remaining = &text[used..];
    let mut unit = None;
    let mut currency = None;
    for (word, kind, money) in [
        ("个百分点", "percentage_point", None),
        ("人民币", "money", Some("CNY")),
        ("美元", "money", Some("USD")),
        ("元", "money", Some("CNY")),
        ("股", "share", None),
        ("吨", "tonne", None),
        ("台", "device", None),
        ("套", "set", None),
        ("辆", "vehicle", None),
        ("%", "percent", None),
        ("％", "percent", None),
        ("年", "year", None),
    ] {
        if remaining.starts_with(word) {
            used += word.len();
            unit = Some(kind);
            currency = money;
            break;
        }
    }
    (
        if used > 0 { spaces + used } else { 0 },
        scale,
        unit,
        currency,
    )
}
fn exact_number(text: &str) -> Option<Decimal> {
    let text = text.strip_prefix('+').unwrap_or(text);
    if text.contains(',') {
        let unsigned = text.strip_prefix('-').unwrap_or(text);
        let mut parts = unsigned.split('.');
        let integer = parts.next()?;
        if let Some(fraction) = parts.next()
            && fraction.contains(',')
        {
            return None;
        }
        if parts.next().is_some() {
            return None;
        }
        let groups = integer.split(',').collect::<Vec<_>>();
        if groups[0].is_empty()
            || groups[0].len() > 3
            || groups
                .iter()
                .skip(1)
                .any(|g| g.len() != 3 || !g.bytes().all(|c| c.is_ascii_digit()))
        {
            return None;
        }
    }
    let plain = text.replace(',', "");
    Exact::parse(&plain).ok()?;
    Decimal::from_str_exact(&plain).ok()
}
fn set_value(mention: &mut NumericMention) {
    mention.value = exact_number(&mention.number_text)
        .and_then(|v| v.checked_mul(Decimal::from_str_exact(&mention.magnitude).ok()?))
        .map(|v| v.normalize().to_string());
    mention.status = if mention.value.is_none() {
        "numeric_unparsed"
    } else if mention.unit.is_none() {
        "unit_unknown"
    } else {
        "parsed"
    }
    .into();
}
pub fn numbers(article: &Article, span: &TextSpan) -> Result<NumericEvidence> {
    let text = span.text(article)?;
    let mut mentions: Vec<NumericMention> = Vec::new();
    let mut index = 0;
    while index < text.len() {
        let c = text[index..].chars().next().expect("character boundary");
        let signed = (c == '-' || c == '+')
            && text
                .as_bytes()
                .get(index + 1)
                .is_some_and(u8::is_ascii_digit)
            && mentions
                .last()
                .is_none_or(|m| m.span.end != span.start + index);
        let chinese = "零〇一二三四五六七八九十百千两".contains(c);
        if !c.is_ascii_digit() && !signed && !chinese {
            index += c.len_utf8();
            continue;
        }
        let start = index;
        let mut end = index + c.len_utf8();
        if chinese {
            while end < text.len() {
                let c = text[end..].chars().next().unwrap();
                if !"零〇一二三四五六七八九十百千万亿两点".contains(c) {
                    break;
                }
                end += c.len_utf8();
            }
        } else {
            while end < text.len() {
                let b = text.as_bytes()[end];
                if b.is_ascii_digit()
                    || (b == b'.' || b == b',')
                        && text.as_bytes().get(end + 1).is_some_and(u8::is_ascii_digit)
                {
                    end += 1;
                } else {
                    break;
                }
            }
        }
        let number = &text[start..end];
        let (extra, scale, unit, currency) = suffix(&text[end..]);
        if chinese && extra == 0 {
            index = end;
            continue;
        }
        let mut mention = NumericMention {
            span: TextSpan {
                field: span.field.clone(),
                start: span.start + start,
                end: span.start + end + extra,
            },
            raw: text[start..end + extra].into(),
            number_text: number.into(),
            value: None,
            magnitude: scale.into(),
            unit: unit.map(str::to_owned),
            currency: currency.map(str::to_owned),
            status: String::new(),
        };
        set_value(&mut mention);
        mentions.push(mention);
        index = end + extra;
        if mentions.len() > 4096 {
            return Err(DomainError::new(
                "capacity_exceeded",
                "numeric_mentions",
                "article clause exceeds numeric budget",
            ));
        }
    }
    let mut ranges = Vec::new();
    for right in 1..mentions.len() {
        let left = right - 1;
        let start = mentions[left].span.end - span.start;
        let end = mentions[right].span.start - span.start;
        let connector = text[start..end].trim();
        if ["-", "—", "–", "~", "～", "至", "到"].contains(&connector) {
            if mentions[left].unit.is_none() && mentions[right].unit.is_some() {
                mentions[left].unit = mentions[right].unit.clone();
                mentions[left].currency = mentions[right].currency.clone();
                if mentions[left].magnitude == "1" {
                    mentions[left].magnitude = mentions[right].magnitude.clone();
                }
                set_value(&mut mentions[left]);
            } else if mentions[right].unit.is_none() && mentions[left].unit.is_some() {
                mentions[right].unit = mentions[left].unit.clone();
                mentions[right].currency = mentions[left].currency.clone();
                if mentions[right].magnitude == "1" {
                    mentions[right].magnitude = mentions[left].magnitude.clone();
                }
                set_value(&mut mentions[right]);
            }
            let compatible = mentions[left].unit == mentions[right].unit
                && mentions[left].currency == mentions[right].currency;
            ranges.push(NumericRange {
                left,
                right,
                connector: TextSpan {
                    field: span.field.clone(),
                    start: span.start + start,
                    end: span.start + end,
                },
                status: if compatible {
                    "reported_range"
                } else {
                    "unit_mismatch"
                }
                .into(),
            });
        }
    }
    Ok(NumericEvidence { mentions, ranges })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn extract(text: &str) -> NumericEvidence {
        let a = Article {
            public_id: "a".into(),
            source: "p".into(),
            source_item_id: "a".into(),
            published_at: "2026-11-16T00:00:00Z".parse().unwrap(),
            title: Some(text.into()),
            content: None,
            source_url: None,
        };
        let span = TextSpan {
            field: super::super::news_text::TextField::Title,
            start: 0,
            end: text.len(),
        };
        let result = numbers(&a, &span).unwrap();
        for n in &result.mentions {
            assert_eq!(n.span.text(&a).unwrap(), n.raw);
        }
        result
    }
    #[test]
    fn currencies_scales_percentages_ranges_and_negative_values_remain_distinct() {
        let r = extract(
            "订单1.25万亿元，成本2万美元，同比增长10%-20%，增加3个百分点，净利润-1,250.5万元。",
        );
        assert_eq!(
            r.mentions
                .iter()
                .map(|n| n.value.as_deref().unwrap())
                .collect::<Vec<_>>(),
            vec!["1250000000000", "20000", "10", "20", "3", "-12505000"]
        );
        assert_eq!(r.mentions[1].currency.as_deref(), Some("USD"));
        assert_eq!(r.mentions[2].unit.as_deref(), Some("percent"));
        assert_eq!(r.mentions[4].unit.as_deref(), Some("percentage_point"));
        assert_eq!(r.ranges.len(), 1);
        let range = extract("合同1至2亿元");
        assert_eq!(range.mentions[0].value.as_deref(), Some("100000000"));
        assert_eq!(range.mentions[1].value.as_deref(), Some("200000000"));
        let mixed = extract("预计合同金额5000万至1亿元");
        assert_eq!(mixed.mentions[0].value.as_deref(), Some("50000000"));
        assert_eq!(mixed.mentions[0].currency.as_deref(), Some("CNY"));
        assert_eq!(mixed.mentions[1].value.as_deref(), Some("100000000"));
        assert_eq!(mixed.ranges[0].status, "reported_range");
    }
    #[test]
    fn unsupported_or_malformed_values_are_not_guessed() {
        let r = extract("一亿元、1,22元、0.12345678901元、1.2亿、99未知单位、1.2,3亿元");
        assert_eq!(r.mentions[0].status, "numeric_unparsed");
        assert_eq!(r.mentions[1].status, "numeric_unparsed");
        assert_eq!(r.mentions[2].status, "numeric_unparsed");
        assert_eq!(r.mentions[3].currency, None);
        assert_eq!(r.mentions[4].unit, None);
        assert_eq!(r.mentions[5].status, "numeric_unparsed");
    }
    #[test]
    fn periods_and_qualifiers_retain_original_evidence() {
        let text = "预计2026年前三季度净利润同比扭亏，但尚未签署拟议合同";
        let a = Article {
            public_id: "a".into(),
            source: "p".into(),
            source_item_id: "a".into(),
            published_at: "2026-11-16T00:00:00Z".parse().unwrap(),
            title: Some(text.into()),
            content: None,
            source_url: None,
        };
        let span = TextSpan {
            field: super::super::news_text::TextField::Title,
            start: 0,
            end: text.len(),
        };
        let ps = periods(&a, &span).unwrap();
        assert_eq!(
            ps.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            vec!["2026年", "前三季度"]
        );
        let qs = qualifiers(&a, &span).unwrap();
        assert!(qs.iter().any(|q| q.name == "尚未"));
        assert!(qs.iter().any(|q| q.name == "拟"));
        for term in ps.iter().chain(&qs) {
            assert_eq!(term.span.text(&a).unwrap(), term.name);
        }
    }
}
