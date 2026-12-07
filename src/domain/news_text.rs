//! Loss-aware comparison and spans into unchanged UTF-8 source text.
use super::{
    error::{DomainError, Result},
    news_input::{Article, NewsReference},
    policy::content_hash,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const NORMALIZER: &str = "news-whitespace-v1";
pub fn normalize(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum TextField {
    Title,
    Body,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextSpan {
    pub field: TextField,
    pub start: usize,
    pub end: usize,
}
impl TextSpan {
    pub fn text<'a>(&self, article: &'a Article) -> Result<&'a str> {
        let text = match self.field {
            TextField::Title => article.title.as_deref(),
            TextField::Body => article.content.as_deref(),
        }
        .ok_or_else(|| DomainError::invalid("span", "missing evidence field"))?;
        if self.start >= self.end {
            return Err(DomainError::invalid("span", "empty evidence span"));
        }
        text.get(self.start..self.end)
            .ok_or_else(|| DomainError::invalid("span", "invalid UTF-8 evidence bounds"))
    }
}
pub fn sentences(article: &Article) -> Vec<TextSpan> {
    let mut out = Vec::new();
    if let Some(title) = &article.title {
        push_trimmed(&mut out, TextField::Title, title, 0, title.len());
    }
    if let Some(body) = &article.content {
        let mut start = 0;
        for (offset, c) in body.char_indices() {
            if ['。', '！', '？', '；', '\n', '!', '?', ';'].contains(&c) {
                let end = offset + c.len_utf8();
                push_trimmed(&mut out, TextField::Body, body, start, end);
                start = end;
            }
        }
        push_trimmed(&mut out, TextField::Body, body, start, body.len());
    }
    out
}
fn push_trimmed(out: &mut Vec<TextSpan>, field: TextField, text: &str, start: usize, end: usize) {
    let part = &text[start..end];
    let leading = part.len() - part.trim_start().len();
    let trimmed = part.trim();
    if !trimmed.is_empty() {
        out.push(TextSpan {
            field,
            start: start + leading,
            end: start + leading + trimmed.len(),
        });
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArticleObservation {
    pub input_unit_id: Uuid,
    pub member_ordinal: usize,
    pub first_read_at: DateTime<Utc>,
    pub eligible_at: DateTime<Utc>,
    pub reference: NewsReference,
    pub article: Article,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DuplicateGroup {
    pub fingerprint: String,
    pub anchor: usize,
    pub members: Vec<usize>,
    pub title_only: bool,
}
pub fn article_signature(article: &Article) -> Result<String> {
    let title_only = article.title_only();
    let text = if title_only {
        article.title.as_deref().unwrap_or("")
    } else {
        article.content.as_deref().expect("nonempty body")
    };
    content_hash(&(NORMALIZER, title_only, normalize(text)))
}
pub fn duplicate_groups(
    input: &[ArticleObservation],
    window_seconds: i64,
) -> Result<Vec<DuplicateGroup>> {
    if !(1..=604800).contains(&window_seconds) {
        return Err(DomainError::invalid(
            "dedup_window",
            "dedup window must be 1..604800 seconds",
        ));
    }
    let mut order = (0..input.len()).collect::<Vec<_>>();
    order.sort_by_key(|&i| {
        (
            input[i].eligible_at,
            input[i].article.source.clone(),
            input[i].article.public_id.clone(),
        )
    });
    let mut groups: Vec<DuplicateGroup> = Vec::new();
    let mut bounds: Vec<(DateTime<Utc>, DateTime<Utc>)> = Vec::new();
    let mut by_hash = std::collections::BTreeMap::<String, Vec<usize>>::new();
    for i in order {
        input[i].article.validate()?;
        let signature = article_signature(&input[i].article)?;
        let at = input[i].article.published_at;
        let existing = by_hash.get(&signature).and_then(|indices| {
            indices.iter().copied().find(|&g| {
                // Bounds use all publications in the group, preventing chained drift.
                let (low, high) = bounds[g];
                high.max(at) - low.min(at) < chrono::Duration::seconds(window_seconds)
            })
        });
        if let Some(g) = existing {
            groups[g].members.push(i);
            bounds[g] = (bounds[g].0.min(at), bounds[g].1.max(at));
        } else {
            by_hash
                .entry(signature.clone())
                .or_default()
                .push(groups.len());
            groups.push(DuplicateGroup {
                fingerprint: signature,
                anchor: i,
                members: vec![i],
                title_only: input[i].article.title_only(),
            });
            bounds.push((at, at));
        }
    }
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn article() -> Article {
        Article {
            public_id: "a".into(),
            source: "provider".into(),
            source_item_id: "a".into(),
            published_at: "2026-11-16T00:00:00Z".parse().unwrap(),
            title: Some(" 标题：并非利好 ".into()),
            content: Some("  公司拟签订单1.5亿元；\r\n尚未签署。\n2026年业绩不是亏损！ ".into()),
            source_url: None,
        }
    }
    #[test]
    fn normalization_keeps_semantic_differences_and_original_bytes() {
        let original = "  2026年\r\n不是\u{3000}1.5亿元；  ".to_string();
        let copy = original.clone();
        assert_eq!(normalize(&original), "2026年 不是 1.5亿元；");
        assert_eq!(original, copy);
        for changed in [
            "2025年 不是 1.5亿元；",
            "2026年 是 1.5亿元；",
            "2026年 不是 1.6亿元；",
            "2026年 不是 1.5万美元；",
            "2026年 不是 1.5亿元。",
        ] {
            assert_ne!(normalize(&original), normalize(changed));
        }
    }
    #[test]
    fn evidence_offsets_point_back_to_original_utf8_and_field() {
        let a = article();
        let spans = sentences(&a);
        let text = spans
            .iter()
            .map(|s| s.text(&a).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(
            text,
            vec![
                "标题：并非利好",
                "公司拟签订单1.5亿元；",
                "尚未签署。",
                "2026年业绩不是亏损！"
            ]
        );
        assert_eq!(spans[0].field, TextField::Title);
        assert_eq!(spans[1].field, TextField::Body);
        assert!(
            TextSpan {
                field: TextField::Body,
                start: 3,
                end: 4
            }
            .text(&a)
            .is_err()
        );
    }
    #[test]
    fn hundred_reposts_retain_references_and_do_not_absorb_title_only_or_late_article() {
        let mut input = Vec::new();
        for i in 0..100 {
            let mut a = article();
            a.public_id = format!("a{i:03}");
            a.source = format!("source-{i}");
            input.push(ArticleObservation {
                input_unit_id: Uuid::nil(),
                member_ordinal: i,
                first_read_at: a.published_at,
                eligible_at: a.published_at,
                reference: NewsReference {
                    key: a.key(),
                    source_content_hash: a.fingerprint().unwrap(),
                },
                article: a,
            });
        }
        let groups = duplicate_groups(&input, 604800).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].members.len(), 100);
        let mut title = input[0].clone();
        title.article.content = None;
        input.push(title);
        let mut late = input[0].clone();
        late.article.published_at += chrono::Duration::days(7);
        late.eligible_at = late.article.published_at;
        input.push(late);
        assert_eq!(duplicate_groups(&input, 604800).unwrap().len(), 3);
    }
}
