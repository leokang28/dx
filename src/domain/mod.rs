//! Pure domain models for DX post-close review, mainline heat tracking,
//! market sentiment, and async news enrichment.
pub mod anomaly;
pub mod daily_brief;
pub mod darkline;
pub mod error;
pub mod ledger_audit;
pub mod market_catalog;
pub mod microstructure;
pub mod news_enrichment;
pub mod news_scoring;
pub mod notify;
pub mod pit_audit;
pub mod policy;
pub mod policy_config;
pub mod scorecard;
