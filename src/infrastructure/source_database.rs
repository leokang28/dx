//! Explicit local source configuration. Never interpolate dollar signs or log secrets.
use crate::{application::error::Result, domain::error::DomainError};
use sqlx::{
    ConnectOptions, PgPool,
    postgres::{PgConnectOptions, PgPoolOptions},
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

/// Single source of truth for locating the read-only source database env file
/// (`DX_SOURCE_ENV_FILE` -> `/run/dx/source.env` -> `.env`).
pub fn resolve_source_env_file() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("DX_SOURCE_ENV_FILE") {
        let pb = PathBuf::from(p.trim());
        if pb.is_file() {
            return Some(pb);
        }
    }
    for candidate in ["/run/dx/source.env", ".env"] {
        let pb = PathBuf::from(candidate);
        if pb.is_file() {
            return Some(pb);
        }
    }
    None
}

pub fn news_options(path: &Path) -> Result<PgConnectOptions> {
    source_options(path, "NEWS_DB_", false)
}

pub fn market_options(path: &Path) -> Result<PgConnectOptions> {
    // Default keeps legacy `$$ -> $` decoding for backward compatibility with local `.env`;
    // external deployments can set `legacy_dollar_escape = false` in `dx-deploy.toml`.
    market_options_with_escape(path, true)
}

pub fn market_options_with_escape(path: &Path, decode_dollar: bool) -> Result<PgConnectOptions> {
    source_options(path, "EXTERNAL_DB_", decode_dollar)
}

fn source_options(path: &Path, prefix: &str, decode_password: bool) -> Result<PgConnectOptions> {
    let text = std::fs::read_to_string(path)
        .map_err(|_| DomainError::invalid("env_file", "cannot read source configuration"))?;
    let values = literal_values(&text, prefix)?;
    let field = |key: &str| {
        values
            .get(&format!("{prefix}{key}"))
            .filter(|v| !v.is_empty())
            .ok_or_else(|| DomainError::invalid(key, "missing source configuration"))
    };
    let port = field("PORT")?
        .parse()
        .map_err(|_| DomainError::invalid("source_port", "invalid port"))?;
    let password = password_value(field("PASSWORD")?, decode_password);
    let loopback_host = std::env::var("DX_SOURCE_LOOPBACK_HOST").ok();
    let host = source_host(field("HOST")?, loopback_host.as_deref());
    Ok(PgConnectOptions::new()
        .host(host)
        .port(port)
        .username(field("USERNAME")?)
        .password(&password)
        .database(field("DATABASE")?)
        .application_name("dx_source_readonly")
        .disable_statement_logging())
}
// Container loopback is not the host's loopback. This opt-in changes only the
// destination of locally configured sources; credentials remain in the file.
fn source_host<'a>(host: &'a str, override_host: Option<&'a str>) -> &'a str {
    if matches!(host, "127.0.0.1" | "localhost" | "::1") {
        override_host.filter(|s| !s.is_empty()).unwrap_or(host)
    } else {
        host
    }
}
fn password_value(value: &str, decode: bool) -> String {
    if decode {
        value.replace("$$", "$")
    } else {
        value.to_owned()
    }
}
fn literal_values(text: &str, prefix: &str) -> Result<BTreeMap<String, String>> {
    let mut values = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.strip_prefix("export ").unwrap_or(line).split_once('=')
        else {
            continue;
        };
        let key = key.trim();
        if !key.starts_with(prefix) {
            continue;
        }
        let mut value = value.trim();
        if let Some(quote) = value.chars().next().filter(|c| *c == '\'' || *c == '"') {
            if value.len() < 2 || !value.ends_with(quote) {
                return Err(DomainError::invalid("env_file", "unclosed source value quote").into());
            }
            value = &value[1..value.len() - 1];
        }
        values.insert(key.to_owned(), value.to_owned());
    }
    Ok(values)
}
pub async fn connect_readonly(options: PgConnectOptions) -> Result<PgPool> {
    Ok(PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(Duration::from_secs(8))
        .after_connect(|connection, _| {
            Box::pin(async move {
                sqlx::query("SET default_transaction_read_only=on")
                    .execute(&mut *connection)
                    .await?;
                sqlx::query("SET statement_timeout='5s'")
                    .execute(&mut *connection)
                    .await?;
                sqlx::query("SET lock_timeout='1s'")
                    .execute(&mut *connection)
                    .await?;
                Ok(())
            })
        })
        .connect_with(options)
        .await?)
}
#[cfg(test)]
mod tests {
    #[test]
    fn container_override_only_changes_explicit_loopback_destinations() {
        for host in ["127.0.0.1", "localhost", "::1"] {
            assert_eq!(
                super::source_host(host, Some("host.docker.internal")),
                "host.docker.internal"
            );
            assert_eq!(super::source_host(host, None), host);
        }
        assert_eq!(
            super::source_host("external.example", Some("host.docker.internal")),
            "external.example"
        );
    }
    #[test]
    fn passwords_are_literal_and_other_source_conventions_are_not_applied() {
        let values = super::literal_values(
            "# ignored\nNEWS_DB_PASSWORD='example$$value#suffix'\nEXTERNAL_DB_PASSWORD=ignored\n",
            "NEWS_DB_",
        )
        .unwrap();
        assert_eq!(values["NEWS_DB_PASSWORD"], "example$$value#suffix");
        assert!(!values.contains_key("EXTERNAL_DB_PASSWORD"));
        assert_eq!(
            super::password_value("example$$value#suffix", false),
            "example$$value#suffix"
        );
        assert_eq!(
            super::password_value("example$$value#suffix", true),
            "example$value#suffix"
        );
    }
}
