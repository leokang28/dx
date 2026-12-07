use super::error::ApiError;
use crate::{
    application::explanations::{ExplanationRulesView, explain_security, explanation_rules},
    domain::{
        error::DomainError, explanation_request::ExplanationRequest,
        explanation_result::ExplanationResult,
    },
    infrastructure::facts::PgStore,
};
use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
};
pub async fn rules() -> Result<Json<ExplanationRulesView>, ApiError> {
    Ok(Json(explanation_rules()?))
}
pub async fn query(
    State(store): State<PgStore>,
    body: Result<Json<ExplanationRequest>, JsonRejection>,
) -> Result<Json<ExplanationResult>, ApiError> {
    let Json(request) = body.map_err(|_| {
        ApiError(DomainError::invalid("body", "invalid explanation request JSON").into())
    })?;
    Ok(Json(explain_security(&store, &request).await?))
}
