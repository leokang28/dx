//! Deterministic reported-event candidates, independent of price response.
use super::{
    error::Result,
    news_input::Article,
    news_numbers::{self, NamedEvidence, NumericEvidence},
    news_rules::*,
    news_text::*,
    policy::content_hash,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EventFact {
    pub kind: EventKind,
    pub evidence: TextSpan,
    pub triggers: Vec<TextSpan>,
    pub numbers: NumericEvidence,
    pub periods: Vec<NamedEvidence>,
    pub qualifiers: Vec<NamedEvidence>,
    pub status: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewsCandidate {
    pub proposed_event_id: String,
    pub kind: Option<EventKind>,
    pub rule_hash: String,
    pub group_fingerprint: String,
    pub anchor: usize,
    pub members: Vec<usize>,
    pub facts: Vec<EventFact>,
    pub title_only: bool,
    pub status: String,
    pub business_signature: String,
}
fn clauses(article: &Article, span: &TextSpan) -> Result<Vec<TextSpan>> {
    let text = span.text(article)?;
    let mut out = Vec::new();
    let mut start = 0;
    for (offset, c) in text.char_indices() {
        // Decimal grouping commas are not clause separators.
        let numeric_comma = c == ','
            && offset > 0
            && text.as_bytes()[offset - 1].is_ascii_digit()
            && text
                .as_bytes()
                .get(offset + 1)
                .is_some_and(u8::is_ascii_digit);
        if c == '，' || c == ',' && !numeric_comma {
            if start < offset {
                out.push(TextSpan {
                    field: span.field.clone(),
                    start: span.start + start,
                    end: span.start + offset,
                });
            }
            start = offset + c.len_utf8();
        }
    }
    if start < text.len() {
        out.push(TextSpan {
            field: span.field.clone(),
            start: span.start + start,
            end: span.end,
        });
    }
    Ok(out)
}
pub fn article_facts(article: &Article, rules: &NewsRules) -> Result<Vec<EventFact>> {
    rules.validate()?;
    let mut facts = Vec::new();
    let mut ordered = rules.rules.iter().collect::<Vec<_>>();
    ordered.sort_by_key(|r| r.priority);
    for sentence in sentences(article) {
        for evidence in clauses(article, &sentence)? {
            let text = evidence.text(article)?;
            for rule in &ordered {
                if !rule.context_any.is_empty()
                    && !rule.context_any.iter().any(|p| text.contains(p))
                {
                    continue;
                }
                let mut triggers = Vec::new();
                for phrase in &rule.phrases {
                    for (offset, _) in text.match_indices(phrase) {
                        triggers.push(TextSpan {
                            field: evidence.field.clone(),
                            start: evidence.start + offset,
                            end: evidence.start + offset + phrase.len(),
                        });
                    }
                }
                if triggers.is_empty() {
                    continue;
                }
                triggers.sort();
                triggers.dedup();
                let qualifiers = news_numbers::qualifiers(article, &evidence)?;
                let has = |word: &str| qualifiers.iter().any(|q| q.name == word);
                let status = if text.contains("并非不存在") || text.contains("不是不") {
                    "ambiguous_negation"
                } else if has("终止") || has("取消") {
                    "cancelled"
                } else if ["不涉及", "不存在", "不是", "并非", "否认", "尚未", "未签署"]
                    .iter()
                    .any(|w| has(w))
                {
                    "negated"
                } else if ["拟", "意向", "计划", "预计", "预期"]
                    .iter()
                    .any(|w| has(w))
                {
                    "planned"
                } else {
                    "reported"
                };
                facts.push(EventFact {
                    kind: rule.kind,
                    evidence: evidence.clone(),
                    triggers,
                    numbers: news_numbers::numbers(article, &evidence)?,
                    periods: news_numbers::periods(article, &evidence)?,
                    qualifiers,
                    status: status.into(),
                });
            }
        }
    }
    Ok(facts)
}
pub fn discover(input: &[ArticleObservation], rules: &NewsRules) -> Result<Vec<NewsCandidate>> {
    rules.validate()?;
    let rule_hash = rules.fingerprint()?;
    let mut candidates = Vec::new();
    for group in duplicate_groups(input, rules.dedup_window_seconds)? {
        let article = &input[group.anchor].article;
        let mut by_kind = BTreeMap::<Option<EventKind>, Vec<EventFact>>::new();
        for fact in article_facts(article, rules)? {
            by_kind.entry(Some(fact.kind)).or_default().push(fact);
        }
        if by_kind.is_empty() {
            by_kind.insert(None, vec![]);
        }
        for (kind, facts) in by_kind {
            // Full proposition text is part of the signature: equal numbers and
            // company names alone do not prove the same contract or project.
            let signature = facts
                .iter()
                .map(|f| {
                    Ok((
                        normalize(f.evidence.text(article)?),
                        &f.status,
                        f.numbers
                            .mentions
                            .iter()
                            .map(|n| (&n.value, &n.unit, &n.currency, &n.status))
                            .collect::<Vec<_>>(),
                        f.periods.iter().map(|p| &p.name).collect::<Vec<_>>(),
                        f.qualifiers.iter().map(|q| &q.name).collect::<Vec<_>>(),
                    ))
                })
                .collect::<Result<Vec<_>>>()?;
            let business_signature = content_hash(&(kind, signature))?;
            let proposed_event_id =
                content_hash(&(kind, &input[group.anchor].reference, &rule_hash))?;
            candidates.push(NewsCandidate {
                proposed_event_id,
                kind,
                rule_hash: rule_hash.clone(),
                group_fingerprint: group.fingerprint.clone(),
                anchor: group.anchor,
                members: group.members.clone(),
                facts,
                title_only: group.title_only,
                status: if kind.is_none() {
                    "unclassified_article"
                } else {
                    "candidate"
                }
                .into(),
                business_signature,
            });
        }
    }
    candidates.sort_by(|a, b| a.proposed_event_id.cmp(&b.proposed_event_id));
    Ok(candidates)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn article(body: &str) -> Article {
        Article {
            public_id: "a".into(),
            source: "provider".into(),
            source_item_id: "a".into(),
            published_at: "2026-11-16T00:00:00Z".parse().unwrap(),
            title: Some("快讯".into()),
            content: Some(body.into()),
            source_url: None,
        }
    }
    #[test]
    fn five_kinds_keep_numbers_qualifiers_and_local_negation() {
        let a = article(
            "公司不存在财务问题，已签订1亿元合同。预计2026年前三季度净利润增长20%。新产品正式投产。国务院发布监管办法。公司澄清不涉及上述业务。",
        );
        let facts = article_facts(&a, &NewsRules::baseline()).unwrap();
        for kind in [
            EventKind::Order,
            EventKind::Earnings,
            EventKind::CapacityProduct,
            EventKind::PolicyRegulation,
            EventKind::ClarificationRisk,
        ] {
            assert!(facts.iter().any(|f| f.kind == kind));
        }
        let order = facts.iter().find(|f| f.kind == EventKind::Order).unwrap();
        assert_eq!(order.status, "reported");
        assert_eq!(
            order.numbers.mentions[0].value.as_deref(),
            Some("100000000")
        );
        assert!(
            facts
                .iter()
                .any(|f| f.kind == EventKind::ClarificationRisk && f.status == "negated")
        );
        for f in &facts {
            assert!(!f.evidence.text(&a).unwrap().is_empty());
            for trigger in &f.triggers {
                assert!(!trigger.text(&a).unwrap().is_empty());
            }
        }
        let launch =
            article_facts(&article("公司发布产品并正式投产。"), &NewsRules::baseline()).unwrap();
        assert!(launch.iter().all(|f| f.kind != EventKind::PolicyRegulation));
    }
    #[test]
    fn unclassified_and_unmapped_events_do_not_depend_on_market_data() {
        let mut input = Vec::new();
        for (i, body) in ["今天天气晴朗。", "公司拟签订1至2亿元订单。"]
            .iter()
            .enumerate()
        {
            let mut a = article(body);
            a.public_id = format!("a{i}");
            input.push(ArticleObservation {
                input_unit_id: uuid::Uuid::nil(),
                member_ordinal: i,
                first_read_at: a.published_at,
                eligible_at: a.published_at,
                reference: super::super::news_input::NewsReference {
                    key: a.key(),
                    source_content_hash: a.fingerprint().unwrap(),
                },
                article: a,
            });
        }
        let output = discover(&input, &NewsRules::baseline()).unwrap();
        assert_eq!(output.len(), 2);
        assert!(output.iter().any(|e| e.status == "unclassified_article"));
        assert!(
            output
                .iter()
                .any(|e| e.facts.iter().any(|f| f.status == "planned"))
        );
        assert_eq!(
            serde_json::to_value(&output).unwrap(),
            serde_json::to_value(discover(&input, &NewsRules::baseline()).unwrap()).unwrap()
        );
    }
}
