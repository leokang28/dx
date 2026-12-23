//! Anti-corruption HTTP/HTTPS service adapters for semantic retrieval, structured event extraction,
//! and authoritative news feed / CDC outbox (`knowledge-platform` V2, `news-feed-service`, & `wire_v1`).
mod knowledge;
mod knowledge_rag;
mod news_feed;
#[cfg(test)]
mod tests;

pub use knowledge::{KnowledgeGateway, StructuredExtractResult};
pub use news_feed::{CdcNewsArticle, CdcOutboxBatch, CdcOutboxItem, NewsFeedClient, NewsPageResp};

pub const DEFAULT_KNOWLEDGE_URL: &str = "http://127.0.0.1:18090";
pub const DEFAULT_NEWS_FEED_URL: &str = "http://127.0.0.1:18040";
