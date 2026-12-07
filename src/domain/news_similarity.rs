use super::{
    error::{DomainError, Result},
    news_entities::*,
    news_events::*,
    news_rules::NewsRules,
    news_text::*,
    policy::content_hash,
    time::Mode,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MappedCandidate {
    pub candidate: NewsCandidate,
    pub entities: Vec<EntityMatch>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SimilaritySuggestion {
    pub left: String,
    pub right: String,
    pub shared_grams: usize,
    pub total_grams: usize,
    pub automatic: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SimilarityResult {
    pub status: String,
    pub comparisons: usize,
    pub suggestions: Vec<SimilaritySuggestion>,
}

pub fn map_candidates(
    input: &[ArticleObservation],
    candidates: Vec<NewsCandidate>,
    dictionary: &EntityDictionary,
    mode: Mode,
    as_of: DateTime<Utc>,
) -> Result<Vec<MappedCandidate>> {
    // The immutable dictionary is shared by all spans in this computation.
    dictionary.validate()?;
    let mut output = Vec::new();
    for candidate in candidates {
        let article = &input
            .get(candidate.anchor)
            .ok_or_else(|| DomainError::invalid("anchor", "unknown article anchor"))?
            .article;
        let spans = if candidate.facts.is_empty() {
            sentences(article)
        } else {
            candidate.facts.iter().map(|f| f.evidence.clone()).collect()
        };
        let mut entities = Vec::new();
        for span in spans {
            entities.extend(match_validated_entities(
                article, &span, dictionary, mode, as_of,
            )?);
        }
        entities.sort_by(|a, b| a.span.cmp(&b.span).then(a.method.cmp(&b.method)));
        entities.dedup();
        output.push(MappedCandidate {
            candidate,
            entities,
        });
    }
    Ok(output)
}
fn critical_signature(mapped: &MappedCandidate) -> Result<String> {
    let codes = mapped
        .entities
        .iter()
        .filter(|m| m.status != "ambiguous")
        .flat_map(|m| m.securities.iter())
        .collect::<BTreeSet<_>>();
    let facts = mapped
        .candidate
        .facts
        .iter()
        .map(|f| {
            (
                &f.status,
                f.numbers
                    .mentions
                    .iter()
                    .map(|n| {
                        (
                            &n.value,
                            &n.unit,
                            &n.currency,
                            &n.status,
                            if n.value.is_none() {
                                Some(&n.raw)
                            } else {
                                None
                            },
                        )
                    })
                    .collect::<Vec<_>>(),
                f.periods.iter().map(|p| &p.name).collect::<Vec<_>>(),
                f.qualifiers.iter().map(|q| &q.name).collect::<Vec<_>>(),
            )
        })
        .collect::<Vec<_>>();
    content_hash(&(mapped.candidate.kind, codes, facts))
}
fn grams(text: &str) -> BTreeSet<[char; 3]> {
    let chars = text.chars().collect::<Vec<_>>();
    if chars.len() < 3 {
        return chars.iter().map(|&c| [c, '\0', '\0']).collect();
    }
    chars.windows(3).map(|w| [w[0], w[1], w[2]]).collect()
}
pub fn suggestions(
    input: &[ArticleObservation],
    mapped: &[MappedCandidate],
    rules: &NewsRules,
) -> Result<SimilarityResult> {
    rules.validate()?;
    let mut buckets = BTreeMap::<String, Vec<usize>>::new();
    let mut tokens = Vec::new();
    for (i, c) in mapped.iter().enumerate() {
        let article = &input
            .get(c.candidate.anchor)
            .ok_or_else(|| DomainError::invalid("anchor", "unknown article"))?
            .article;
        let text = c
            .candidate
            .facts
            .iter()
            .map(|f| f.evidence.text(article).map(normalize))
            .collect::<Result<Vec<_>>>()?
            .join(" ");
        tokens.push(grams(&text));
        if c.candidate.kind.is_some()
            && c.entities
                .iter()
                .any(|m| m.status != "ambiguous" && !m.securities.is_empty())
        {
            buckets.entry(critical_signature(c)?).or_default().push(i);
        }
    }
    let mut result = SimilarityResult {
        status: "complete".into(),
        comparisons: 0,
        suggestions: vec![],
    };
    for indices in buckets.values() {
        for (position, &left) in indices.iter().enumerate() {
            for &right in &indices[position + 1..] {
                if result.comparisons == rules.near_pair_budget {
                    result.status = "comparison_budget_exceeded".into();
                    result
                        .suggestions
                        .sort_by(|a, b| (&a.left, &a.right).cmp(&(&b.left, &b.right)));
                    return Ok(result);
                }
                result.comparisons += 1;
                let shared = tokens[left].intersection(&tokens[right]).count();
                let total = tokens[left].len() + tokens[right].len() - shared;
                if total == 0 || shared * 1000 < total * usize::from(rules.near_duplicate_milli) {
                    continue;
                }
                result.suggestions.push(SimilaritySuggestion {
                    left: mapped[left].candidate.proposed_event_id.clone(),
                    right: mapped[right].candidate.proposed_event_id.clone(),
                    shared_grams: shared,
                    total_grams: total,
                    automatic: mapped[left].candidate.business_signature
                        == mapped[right].candidate.business_signature,
                });
            }
        }
    }
    result
        .suggestions
        .sort_by(|a, b| (&a.left, &a.right).cmp(&(&b.left, &b.right)));
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn similar_prose_cannot_hide_numeric_period_negation_or_subject_differences() {
        let now = "2026-11-16T00:00:00Z".parse().unwrap();
        let dictionary = EntityDictionary {
            version: "empty-v1".into(),
            observed_at: now,
            entries: vec![],
        };
        let texts = [
            "000001.SZ签订2026年度100亿元项目建设合同并将推进后续工作。",
            "000001.SZ签订2026年度100亿元项目建设合同并将推进后续工作。来源甲",
            "000001.SZ签订2026年度101亿元项目建设合同并将推进后续工作。",
            "000001.SZ尚未签订2026年度100亿元项目建设合同并将推进后续工作。",
            "000001.SZ签订2025年度100亿元项目建设合同并将推进后续工作。",
            "600000.SH签订2026年度100亿元项目建设合同并将推进后续工作。",
        ];
        let input = texts
            .iter()
            .enumerate()
            .map(|(i, text)| {
                let article = super::super::news_input::Article {
                    public_id: format!("a{i}"),
                    source: "p".into(),
                    source_item_id: format!("a{i}"),
                    published_at: now,
                    title: Some("快讯".into()),
                    content: Some((*text).into()),
                    source_url: None,
                };
                ArticleObservation {
                    input_unit_id: uuid::Uuid::nil(),
                    member_ordinal: i,
                    first_read_at: now,
                    eligible_at: now,
                    reference: super::super::news_input::NewsReference {
                        key: article.key(),
                        source_content_hash: article.fingerprint().unwrap(),
                    },
                    article,
                }
            })
            .collect::<Vec<_>>();
        let rules = NewsRules::baseline();
        let candidates = map_candidates(
            &input,
            discover(&input, &rules).unwrap(),
            &dictionary,
            Mode::Exploratory,
            now,
        )
        .unwrap();
        let result = suggestions(&input, &candidates, &rules).unwrap();
        assert_eq!(result.suggestions.len(), 1);
        assert!(result.suggestions[0].automatic);
        let joined = result.suggestions[0].clone();
        let anchors = candidates
            .iter()
            .filter(|c| {
                [joined.left.as_str(), joined.right.as_str()]
                    .contains(&c.candidate.proposed_event_id.as_str())
            })
            .map(|c| c.candidate.anchor)
            .collect::<BTreeSet<_>>();
        assert_eq!(anchors, BTreeSet::from([0, 1]));
    }
}
