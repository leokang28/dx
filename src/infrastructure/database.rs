use sqlx::{PgPool, postgres::PgPoolOptions};
use std::time::Duration;

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("./migrations");

impl super::store::PgStore {
    pub async fn ready(&self) -> crate::application::error::Result<()> {
        use sqlx::Row;
        let rows =
            sqlx::query("SELECT version,checksum,success FROM _sqlx_migrations ORDER BY version")
                .fetch_all(&self.pool)
                .await?;
        let expected: Vec<_> = MIGRATOR
            .iter()
            .filter(|m| !m.migration_type.is_down_migration())
            .collect();
        let mut matches = rows.len() == expected.len();
        for (row, migration) in rows.iter().zip(expected) {
            matches &= row.try_get::<i64, _>("version")? == migration.version
                && row.try_get::<Vec<u8>, _>("checksum")?.as_slice() == migration.checksum.as_ref()
                && row.try_get::<bool, _>("success")?;
        }
        if !matches {
            return Err(crate::application::error::AppError::Storage {
                code: "schema_unready".into(),
                retryable: false,
            });
        }
        let family: Option<String> =
            sqlx::query_scalar("SELECT schema_family FROM schema_identity WHERE singleton")
                .fetch_optional(&self.pool)
                .await?;
        if family.as_deref() != Some("dx-v2") {
            return Err(crate::application::error::AppError::Storage {
                code: "schema_family_mismatch".into(),
                retryable: false,
            });
        }
        Ok(())
    }
}

impl From<sqlx::Error> for crate::application::error::AppError {
    fn from(error: sqlx::Error) -> Self {
        // Never expose SQL detail, connection credentials, or offending row payloads.
        let code = error
            .as_database_error()
            .and_then(|e| e.code())
            .map(|v| v.into_owned())
            .unwrap_or_else(|| "connection".into());
        let retryable = matches!(
            code.as_str(),
            "connection" | "40001" | "40P01" | "55P03" | "57014"
        ) || code.starts_with("08");
        Self::Storage { code, retryable }
    }
}

pub async fn connect(url: &str) -> Result<PgPool, sqlx::Error> {
    PgPoolOptions::new()
        .max_connections(12)
        .acquire_timeout(Duration::from_secs(5))
        .idle_timeout(Duration::from_secs(300))
        .max_lifetime(Duration::from_secs(1800))
        .test_before_acquire(true)
        .after_connect(|conn, _| {
            Box::pin(async move {
                sqlx::query("SET statement_timeout = '10s'")
                    .execute(&mut *conn)
                    .await?;
                sqlx::query("SET lock_timeout = '3s'")
                    .execute(&mut *conn)
                    .await?;
                sqlx::query("SET timezone = 'UTC'")
                    .execute(&mut *conn)
                    .await?;
                Ok(())
            })
        })
        .connect(url)
        .await
}
