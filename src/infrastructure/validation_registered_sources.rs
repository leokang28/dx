//! One read-only snapshot and one shared source allowance for every declared new-run source.
use super::{facts::PgStore, research_batch_reads::limits};
use crate::application::{
    error::{AppError, Result},
    validation_registered_sources::{
        RegisteredSourceBuilder, RegistrationSourceCheck, ValidationRegisteredSourceQuery,
        ValidationRegisteredSourceRepository, ValidationRegisteredSources,
    },
};
use std::time::{Duration, Instant};

impl ValidationRegisteredSourceRepository for PgStore {
    async fn validation_registered_sources(
        &self,
        query: ValidationRegisteredSourceQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationRegisteredSources> {
        let timeout = Duration::from_secs(query.request.retry.unit_timeout_seconds.into());
        let deadline = Instant::now() + timeout;
        let bounded = || {
            check()?;
            if Instant::now() < deadline {
                Ok(())
            } else {
                Err(AppError::WorkTimeout)
            }
        };
        let builder = RegisteredSourceBuilder::new(&query, &bounded)?;
        let read = read(self, builder, &bounded);
        tokio::pin!(read);
        let mut cancellation = tokio::time::interval(Duration::from_millis(25));
        cancellation.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                result=&mut read=>return result,
                _=cancellation.tick()=>bounded()?,
            }
        }
    }
}
async fn read(
    store: &PgStore,
    mut builder: RegisteredSourceBuilder,
    check: RegistrationSourceCheck<'_>,
) -> Result<ValidationRegisteredSources> {
    check()?;
    let mut tx = store.pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    limits(&mut tx).await?;
    let mut remaining = builder.source_bytes_remaining();
    for index in 0..builder.len() {
        check()?;
        let mut retained = builder.read_allowance()?;
        let source = super::research_source_index::source_index(
            &mut tx,
            builder.research(index)?,
            &mut remaining,
            &mut retained,
        )
        .await?;
        builder.accept(index, source, remaining, check)?;
    }
    let prepared = builder.finish(check)?;
    check()?;
    tx.commit().await?;
    check()?;
    Ok(prepared)
}
