//! Core serialized data types for `DailyLinkageBrief`.
mod board;
mod market;

pub use board::*;
pub use market::*;

pub const DAILY_BRIEF_VERSION: &str = "dx-daily-brief-v1";

pub(super) fn is_false(v: &bool) -> bool {
    !*v
}

pub(super) fn is_zero(v: &usize) -> bool {
    *v == 0
}
