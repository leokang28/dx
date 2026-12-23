//! PostgreSQL adapters, read-only upstream loaders, and service gateways.
pub mod cache;
pub mod capability_matrix;
pub mod concepts_import;
pub mod daily_brief;
pub mod database;
pub mod deploy_config;
pub mod http_client;
pub mod knowledge_gateway;
pub mod ledger_audit;
pub mod mcp_server;
pub mod news_enrichment;
pub mod notify;
pub mod ports;
pub mod source_database;
pub mod stock_xray;
pub mod store;
pub mod verify_deps;
