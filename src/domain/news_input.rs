//! Stable final-article business projection. Processing metadata is not evidence.
use super::{
    error::{DomainError, Result},
    policy::content_hash,
    time::validate_timestamp,
};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const SOURCE: &str = "news.postgres.news_article";
pub const PROJECTION: &str = "news-business-v1";
pub const PARSER: &str = "news-direct-v1";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NewsReadRequest {
    pub from: DateTime<Utc>,
    pub to: DateTime<Utc>,
    pub as_of: DateTime<Utc>,
}
impl NewsReadRequest {
    pub fn validate(&self) -> Result<()> {
        for (name, at) in [("from", self.from), ("to", self.to), ("as_of", self.as_of)] {
            validate_timestamp(at, name)?;
        }
        if self.from >= self.to
            || self.to - self.from > chrono::Duration::days(1)
            || self.to > self.as_of
        {
            return Err(DomainError::invalid(
                "window",
                "news requires a nonempty <=24h window ending no later than as_of",
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct NewsKey {
    pub published_at: DateTime<Utc>,
    pub public_id: String,
}
impl NewsKey {
    pub fn validate(&self) -> Result<()> {
        validate_timestamp(self.published_at, "published_at")?;
        if self.public_id.is_empty()
            || self.public_id.len() > 64
            || !self.public_id.bytes().all(|c| c.is_ascii_graphic())
        {
            return Err(DomainError::invalid("public_id", "invalid news identity"));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Article {
    pub public_id: String,
    pub source: String,
    pub source_item_id: String,
    pub published_at: DateTime<Utc>,
    pub title: Option<String>,
    pub content: Option<String>,
    pub source_url: Option<String>,
}
impl Article {
    pub fn key(&self) -> NewsKey {
        NewsKey {
            published_at: self.published_at,
            public_id: self.public_id.clone(),
        }
    }
    pub fn fingerprint(&self) -> Result<String> {
        content_hash(&(PROJECTION, self))
    }
    pub fn validate(&self) -> Result<()> {
        self.key().validate()?;
        if self.source.trim().is_empty()
            || self.source.len() > 64
            || self.source_item_id.trim().is_empty()
            || self.source_item_id.len() > 128
        {
            return Err(DomainError::invalid(
                "source",
                "missing or excessive article source identity",
            ));
        }
        if self.title.as_deref().is_none_or(|s| s.trim().is_empty()) {
            return Err(DomainError::invalid("title", "missing news title"));
        }
        Ok(())
    }
    pub fn title_only(&self) -> bool {
        self.content.as_deref().is_none_or(|s| s.trim().is_empty())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct NewsReference {
    pub key: NewsKey,
    pub source_content_hash: String,
}
#[derive(Clone, Debug)]
pub struct NewsInput {
    pub reference: NewsReference,
    pub article: Article,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NewsRejection {
    pub reference: NewsReference,
    pub error: DomainError,
}
#[derive(Clone, Debug, Serialize)]
pub struct NewsReadSummary {
    pub scope: NewsReadRequest,
    pub source: String,
    pub projection_version: String,
    pub parser_version: String,
    pub started_at: DateTime<Utc>,
    pub first_read_at: DateTime<Utc>,
    pub scanned: usize,
    pub accepted: usize,
    pub rejected: usize,
    pub title_only: usize,
    pub raw_bytes: usize,
    pub pages: usize,
    pub elapsed_ms: u128,
    pub content_hash: String,
    pub scan_complete: bool,
}
pub struct NewsRead {
    pub summary: NewsReadSummary,
    pub accepted: Vec<NewsInput>,
    pub rejected: Vec<NewsRejection>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn business_projection_ignores_processing_but_detects_fact_changes() {
        let mut raw = serde_json::json!({"public_id":"abc","source":"provider","source_item_id":"123","published_at":"2026-11-16T01:00:00Z","title":"订单1亿元","content":"不是2亿元","source_url":null,"score":1,"topics":["old"]});
        let a: Article = serde_json::from_value(raw.clone()).unwrap();
        a.validate().unwrap();
        raw["score"] = 99.into();
        raw["topics"] = serde_json::json!(["new"]);
        raw["updated_at"] = "2026-11-18T00:00:00Z".into();
        assert_eq!(
            a.fingerprint().unwrap(),
            serde_json::from_value::<Article>(raw.clone())
                .unwrap()
                .fingerprint()
                .unwrap()
        );
        for (field, value) in [
            ("title", "订单2亿元"),
            ("content", "是2亿元"),
            ("published_at", "2026-11-17T01:00:00Z"),
        ] {
            let mut changed = raw.clone();
            changed[field] = value.into();
            assert_ne!(
                a.fingerprint().unwrap(),
                serde_json::from_value::<Article>(changed)
                    .unwrap()
                    .fingerprint()
                    .unwrap()
            );
        }
        let mut absent = a.clone();
        absent.content = None;
        assert!(absent.title_only());
        absent.validate().unwrap();
        absent.title = None;
        assert!(absent.validate().is_err());
    }
    #[test]
    fn time_bounds_are_explicit() {
        let valid = NewsReadRequest {
            from: "2026-11-16T00:00:00Z".parse().unwrap(),
            to: "2026-11-17T00:00:00Z".parse().unwrap(),
            as_of: "2026-11-17T00:00:00Z".parse().unwrap(),
        };
        valid.validate().unwrap();
        for (from, to, as_of) in [
            (valid.to, valid.from, valid.as_of),
            (
                valid.from,
                valid.to + chrono::Duration::microseconds(1),
                valid.as_of,
            ),
            (
                valid.from,
                valid.to,
                valid.as_of - chrono::Duration::microseconds(1),
            ),
        ] {
            assert!(NewsReadRequest { from, to, as_of }.validate().is_err());
        }
    }
}
