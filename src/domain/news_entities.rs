//! Direct textual entities, with current-dictionary hints kept separate from history.
use super::{
    error::{DomainError, Result},
    news_input::Article,
    news_text::TextSpan,
    policy::content_hash,
    source_read::exchange_for_code,
    time::{Mode, validate_timestamp},
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntityName {
    pub security_id: String,
    pub names: Vec<String>,
    pub known_at: DateTime<Utc>,
    pub valid_from: Option<DateTime<Utc>>,
    pub valid_to: Option<DateTime<Utc>>,
    pub historical_verified: bool,
    pub evidence: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntityDictionary {
    pub version: String,
    pub observed_at: DateTime<Utc>,
    pub entries: Vec<EntityName>,
}
impl EntityDictionary {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.observed_at, "dictionary.observed_at")?;
        if self.version.is_empty() || self.version.len() > 128 || self.entries.len() > 20_000 {
            return Err(DomainError::invalid(
                "dictionary",
                "bounded versioned dictionary required",
            ));
        }
        if serde_json::to_vec(self)
            .map_err(|_| DomainError::invalid("dictionary", "cannot encode dictionary"))?
            .len()
            > 8 * 1024 * 1024
        {
            return Err(DomainError::new(
                "capacity_exceeded",
                "dictionary",
                "dictionary exceeds 8 MiB",
            ));
        }
        for e in &self.entries {
            exchange_for_code(&e.security_id)?;
            validate_timestamp(e.known_at, "name.known_at")?;
            if e.names.is_empty()
                || e.names.len() > 16
                || e.names
                    .iter()
                    .any(|n| n.chars().count() < 2 || n.len() > 256)
                || e.evidence.trim().is_empty()
                || e.evidence.len() > 1024
                || e.historical_verified && e.valid_from.is_none()
                || e.valid_to
                    .zip(e.valid_from)
                    .is_some_and(|(to, from)| to <= from)
            {
                return Err(DomainError::invalid(
                    "dictionary",
                    "invalid name validity or evidence",
                ));
            }
            if let Some(at) = e.valid_from {
                validate_timestamp(at, "name.valid_from")?;
            }
            if let Some(at) = e.valid_to {
                validate_timestamp(at, "name.valid_to")?;
            }
        }
        Ok(())
    }
    pub fn fingerprint(&self) -> Result<String> {
        self.validate()?;
        content_hash(self)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct EntityMatch {
    pub securities: Vec<String>,
    pub span: TextSpan,
    pub method: String,
    pub status: String,
    pub dictionary_version: Option<String>,
}

pub fn match_entities(
    article: &Article,
    span: &TextSpan,
    dictionary: &EntityDictionary,
    mode: Mode,
    as_of: DateTime<Utc>,
) -> Result<Vec<EntityMatch>> {
    dictionary.validate()?;
    match_validated_entities(article, span, dictionary, mode, as_of)
}

pub(crate) fn match_validated_entities(
    article: &Article,
    span: &TextSpan,
    dictionary: &EntityDictionary,
    mode: Mode,
    as_of: DateTime<Utc>,
) -> Result<Vec<EntityMatch>> {
    let text = span.text(article)?;
    let bytes = text.as_bytes();
    let mut matches = Vec::new();
    let usable = |e: &&EntityName| {
        if mode == Mode::Exploratory {
            true
        } else {
            e.known_at <= as_of
                && e.historical_verified
                && e.valid_from.is_some_and(|at| at <= article.published_at)
                && e.valid_to.is_none_or(|at| article.published_at < at)
        }
    };
    let verified = |e: &EntityName| {
        e.historical_verified
            && e.known_at <= as_of
            && e.valid_from.is_some_and(|at| at <= article.published_at)
            && e.valid_to.is_none_or(|at| article.published_at < at)
    };
    for (index, _) in text.char_indices() {
        if index > 0 && bytes[index - 1].is_ascii_alphanumeric() {
            continue;
        }
        if let Some(code) = text.get(index..index + 9)
            && exchange_for_code(code).is_ok()
            && bytes
                .get(index + 9)
                .is_none_or(|c| !c.is_ascii_alphanumeric())
        {
            matches.push(EntityMatch {
                securities: vec![code.into()],
                span: TextSpan {
                    field: span.field.clone(),
                    start: span.start + index,
                    end: span.start + index + 9,
                },
                method: "full_code".into(),
                status: "explicit".into(),
                dictionary_version: None,
            });
            continue;
        }
        let Some(code) = text.get(index..index + 6) else {
            continue;
        };
        if bytes.get(index + 6) == Some(&b'.')
            || !code.bytes().all(|c| c.is_ascii_digit())
            || bytes.get(index + 6).is_some_and(u8::is_ascii_alphanumeric)
        {
            continue;
        }
        let prefix = &text[..index];
        let context = prefix
            .chars()
            .rev()
            .take(12)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<String>();
        if !["证券代码", "股票代码", "股票", "代码"]
            .iter()
            .any(|c| context.contains(c))
        {
            continue;
        }
        let found = dictionary
            .entries
            .iter()
            .filter(usable)
            .filter(|e| e.security_id.starts_with(code))
            .collect::<Vec<_>>();
        if !found.is_empty() {
            let ids = found
                .iter()
                .map(|e| e.security_id.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect::<Vec<_>>();
            matches.push(EntityMatch {
                status: if ids.len() > 1 {
                    "ambiguous"
                } else if found.iter().all(|e| verified(e)) {
                    "verified"
                } else {
                    "current_dictionary_hint"
                }
                .into(),
                securities: ids,
                span: TextSpan {
                    field: span.field.clone(),
                    start: span.start + index,
                    end: span.start + index + 6,
                },
                method: "contextual_code".into(),
                dictionary_version: Some(dictionary.version.clone()),
            });
        }
    }
    let mut names = BTreeMap::<(usize, usize), Vec<&EntityName>>::new();
    for e in dictionary.entries.iter().filter(usable) {
        for name in &e.names {
            for (offset, _) in text.match_indices(name) {
                names
                    .entry((offset, offset + name.len()))
                    .or_default()
                    .push(e);
            }
        }
    }
    let all_spans = names.keys().copied().collect::<Vec<_>>();
    for ((start, end), entries) in names {
        if all_spans
            .iter()
            .any(|&(a, b)| a <= start && b >= end && (a, b) != (start, end))
        {
            continue;
        }
        let ids = entries
            .iter()
            .map(|e| e.security_id.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        let overlap = all_spans.iter().any(|&(a, b)| {
            a < end && b > start && (a, b) != (start, end) && !(a >= start && b <= end)
        });
        matches.push(EntityMatch {
            status: if ids.len() > 1 || overlap {
                "ambiguous"
            } else if entries.iter().all(|e| verified(e)) {
                "verified"
            } else {
                "current_dictionary_hint"
            }
            .into(),
            securities: ids,
            span: TextSpan {
                field: span.field.clone(),
                start: span.start + start,
                end: span.start + end,
            },
            method: "name".into(),
            dictionary_version: Some(dictionary.version.clone()),
        });
    }
    matches.sort_by(|a, b| a.span.cmp(&b.span).then(a.method.cmp(&b.method)));
    matches.dedup();
    Ok(matches)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn dictionary() -> EntityDictionary {
        let at = "2026-11-18T00:00:00Z".parse().unwrap();
        EntityDictionary {
            version: "current-v1".into(),
            observed_at: at,
            entries: vec![
                EntityName {
                    security_id: "000001.SZ".into(),
                    names: vec!["平安".into(), "平安银行".into()],
                    known_at: at,
                    valid_from: None,
                    valid_to: None,
                    historical_verified: false,
                    evidence: "current stock_info".into(),
                },
                EntityName {
                    security_id: "601318.SH".into(),
                    names: vec!["平安".into()],
                    known_at: at,
                    valid_from: None,
                    valid_to: None,
                    historical_verified: false,
                    evidence: "current stock_info".into(),
                },
            ],
        }
    }
    fn run(text: &str, mode: Mode) -> Vec<EntityMatch> {
        let a = Article {
            public_id: "a".into(),
            source: "p".into(),
            source_item_id: "a".into(),
            published_at: "2026-11-16T00:00:00Z".parse().unwrap(),
            title: Some(text.into()),
            content: None,
            source_url: None,
        };
        match_entities(
            &a,
            &TextSpan {
                field: super::super::news_text::TextField::Title,
                start: 0,
                end: text.len(),
            },
            &dictionary(),
            mode,
            "2026-11-17T00:00:00Z".parse().unwrap(),
        )
        .unwrap()
    }
    #[test]
    fn full_codes_context_longest_names_ambiguity_and_history_are_distinct() {
        assert_eq!(
            run("000001.SZ", Mode::HistoricalPublic)[0].status,
            "explicit"
        );
        assert!(run("订单编号000001", Mode::Exploratory).is_empty());
        assert!(run("证券代码000001.US", Mode::Exploratory).is_empty());
        assert_eq!(
            run("证券代码000001", Mode::Exploratory)[0].status,
            "current_dictionary_hint"
        );
        let longest = run("平安银行", Mode::Exploratory);
        assert_eq!(longest.len(), 1);
        assert_eq!(longest[0].securities, vec!["000001.SZ"]);
        assert_eq!(run("平安", Mode::Exploratory)[0].status, "ambiguous");
        assert!(run("平安银行", Mode::HistoricalPublic).is_empty());
        assert!(run("证券代码000001", Mode::StrictLive).is_empty());
    }
}
