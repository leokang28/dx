//! DX: Post-close short-term A-share review, mainline heat tracking,
//! market sentiment & single-stock X-Ray terminal.
#[cfg(test)]
extern crate self as dx;
pub mod api;
pub mod application;
pub mod domain;
pub mod infrastructure;
pub const BUILD_FINGERPRINT: &str = env!("DX_BUILD_FINGERPRINT");
