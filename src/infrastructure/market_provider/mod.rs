//! Unified upstream market data contract adapter (RFC-0008 §2.1 & §3.5):
//! 1. `MarketSqlProfile`: single-source-of-truth SQL dialect selector supporting both the local
//!    legacy `ifind_db` schema and the canonical BYO-Data `dx-market-contract v1` views.
//! 2. `MarketReadHttpClient`: optional HTTP read-only `MarketRead v1` client reusing
//!    `OutboundHttpClient` (TLS/Auth/Keep-Alive/CircuitBreaker), strictly enforcing
//!    `price_basis == "raw"` and normalizing `turnover_unit` (`"decimal"` -> `"percent"`).
mod http_client;
mod sql_profile;
#[cfg(test)]
mod tests;

pub use http_client::MarketReadHttpClient;
pub use sql_profile::MarketSqlProfile;
