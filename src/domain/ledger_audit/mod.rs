//! Pure domain engine for Trading Charter v1.0 brokerage ledger auditing.
//!
//! - Uses `rust_decimal::Decimal` for all cash, price, quantity, and fee accounting.
//! - Uses strictly finite `f64` (never `NaN`/`Inf`) for statistical ratios and chart coordinates.
//! - Stateless and read-only: processes uploaded UTF-8 broker TSV/CSV text in memory without
//!   persisting any personal brokerage data to disk or PostgreSQL.
mod cycles;
mod evaluator;
mod parser;
mod report;
#[cfg(test)]
mod tests;
mod types;

pub use cycles::extract_ledger_market_scope;
pub use evaluator::{audit_broker_ledger, audit_broker_ledger_with_policy};
pub use parser::to_ts_code;
pub use types::{
    AuditedTradeItem, BriefDayContext, CharterGateCheck, EquityCurvePoint, FrictionSummary,
    LedgerAuditOptions, LedgerAuditReport, LedgerGroupMetrics, LedgerMarketBar,
    LedgerMarketContext, LedgerMarketScope, OpenPositionReminder, ViolationCountItem,
};
