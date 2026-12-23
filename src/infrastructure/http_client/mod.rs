//! Unified Outbound HTTP/HTTPS Transport Layer (RFC-0007 §2).
//!
//! Pure safe Rust (`unsafe_code = "forbid"`):
//! - Supports both `http://` (Keep-Alive pooled TCP) and `https://` (`tokio-rustls` + `webpki-roots`).
//! - Supports `None`, `Bearer`, and custom `ApiKey` auth headers + `X-Request-Id` propagation.
//! - Distinguishes retryable failures (transport/timeout/408/429/5xx) from non-retryable 4xx.
//! - Lightweight per-client circuit breaker (`Closed -> Open -> HalfOpen`).
//! - Secret redaction (`redact_secrets`) for safe logs and user-facing diagnostics.
#[cfg(test)]
mod tests;
mod transport;
mod url_auth;

pub use transport::{HttpResponse, OutboundHttpClient};
pub(crate) use url_auth::shared_tls_connector;
pub use url_auth::{HttpScheme, OutboundAuth, OutboundRetryPolicy, ParsedUrl, redact_secrets};
