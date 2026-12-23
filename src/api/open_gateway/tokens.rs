//! Scoped API / MCP token generation, SHA-256 hashing, and `0600` file persistence.
use super::rules::{ALL_SCOPES, SCOPE_AUDIT_LEDGER};
use crate::{application::error::Result, domain::error::DomainError};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Api,
    Mcp,
}

impl TokenKind {
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Api => "dx_",
            Self::Mcp => "dxmcp_",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StoredApiToken {
    pub id: String,
    pub name: String,
    pub prefix: String,
    pub token_sha256: String,
    pub scopes: Vec<String>,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub revoked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_limit_per_min: Option<u32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(super) struct TokenFileEnvelope {
    #[serde(default)]
    pub(super) tokens: Vec<StoredApiToken>,
}

pub fn sha256_hex(raw: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(raw.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Generate a fresh 256-bit token with strict prefix and scope enforcement.
/// `dxmcp_` tokens strictly refuse `audit:ledger` (RFC-0011 §2.2).
pub fn generate_api_token(
    kind: TokenKind,
    name: &str,
    scopes: Vec<String>,
    rate_limit_per_min: Option<u32>,
) -> Result<(String, StoredApiToken)> {
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err(DomainError::invalid("name", "token name must not be empty").into());
    }
    if scopes.is_empty() {
        return Err(DomainError::invalid("scopes", "at least one scope is required").into());
    }
    for s in &scopes {
        if !ALL_SCOPES.contains(&s.as_str()) {
            return Err(DomainError::invalid("scopes", &format!("unknown scope '{s}'")).into());
        }
        if kind == TokenKind::Mcp && s == SCOPE_AUDIT_LEDGER {
            return Err(DomainError::invalid(
                "scopes",
                "MCP tokens (dxmcp_) are forbidden from receiving audit:ledger scope",
            )
            .into());
        }
    }

    let u1 = uuid::Uuid::new_v4().simple().to_string();
    let u2 = uuid::Uuid::new_v4().simple().to_string();
    let plaintext = format!("{}{u1}{u2}", kind.prefix());
    let hash = sha256_hex(&plaintext);
    let stored = StoredApiToken {
        id: uuid::Uuid::new_v4().to_string(),
        name: clean_name.to_string(),
        prefix: kind.prefix().to_string(),
        token_sha256: hash,
        scopes,
        created_at: Utc::now(),
        revoked: false,
        rate_limit_per_min,
    };
    Ok((plaintext, stored))
}

/// Persist a new hashed token into `tokens_file` with `0600` Unix permissions.
pub fn save_token_to_file(path: &Path, token: StoredApiToken) -> Result<()> {
    let mut env = if path.is_file() {
        let raw = std::fs::read_to_string(path).map_err(|e| {
            DomainError::invalid("tokens_file", &format!("failed to read tokens file: {e}"))
        })?;
        serde_json::from_str::<TokenFileEnvelope>(&raw).unwrap_or_default()
    } else {
        TokenFileEnvelope::default()
    };
    env.tokens.push(token);
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| {
            DomainError::invalid("tokens_file", &format!("failed to create directory: {e}"))
        })?;
    }
    let body = serde_json::to_string_pretty(&env).expect("valid token json");
    std::fs::write(path, body).map_err(|e| {
        DomainError::invalid("tokens_file", &format!("failed to write tokens file: {e}"))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}
