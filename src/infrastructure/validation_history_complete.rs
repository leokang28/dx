//! Reuse the single physical snapshot scan and keep its caller deadline through projection.
use super::facts::PgStore;
use crate::{
    application::{
        error::{AppError, Result},
        validation_history_complete::{
            ValidationHistory, ValidationHistoryQuery, ValidationHistoryRepository,
            prepare_validation_history,
        },
        validation_registered_sources::RegistrationSourceCheck,
        validation_research_input_history::space,
        validation_source_history::ValidationSourceHistoryRepository,
    },
    domain::state_inputs::conflict,
};
use std::time::{Duration, Instant};

impl ValidationHistoryRepository for PgStore {
    async fn validation_history(
        &self,
        query: ValidationHistoryQuery<'_>,
        check: RegistrationSourceCheck<'_>,
    ) -> Result<ValidationHistory> {
        check()?;
        if !(1..=300).contains(&query.sources.timeout_seconds)
            || query.sources.previous_visits < query.children.reference_visits()
        {
            return Err(conflict("validation_history_read_scope").into());
        }
        // This outer deadline begins before the source reader's deadline and is supplied to
        // every nested check. Finishing SQL never gives pure preparation a new time budget.
        let deadline = Instant::now() + Duration::from_secs(query.sources.timeout_seconds.into());
        let bounded = || {
            check()?;
            if Instant::now() >= deadline {
                return Err(AppError::WorkTimeout);
            }
            Ok(())
        };
        let ValidationHistoryQuery {
            mut sources,
            children,
        } = query;
        let scopes = sources.scopes;
        let reserved = sources.reserved_bytes;
        sources.reserved_bytes = space(&[reserved, children.retained_bytes()])?;
        let original = self.validation_source_history(sources, &bounded).await?;
        bounded()?;
        let visits = original.reference_visits();
        prepare_validation_history(original, children, scopes, reserved, visits, &bounded)
    }
}
