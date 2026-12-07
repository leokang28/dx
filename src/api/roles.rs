use super::error::ApiError;
use crate::{
    application::roles::{RoleRulesView, query_roles, role_rules},
    domain::{error::DomainError, role_request::RoleRequest, role_result::RoleResult},
    infrastructure::facts::PgStore,
};
use axum::{
    Json,
    extract::{State, rejection::JsonRejection},
};
pub async fn rules() -> Result<Json<RoleRulesView>, ApiError> {
    Ok(Json(role_rules()?))
}
pub async fn query(
    State(store): State<PgStore>,
    body: Result<Json<RoleRequest>, JsonRejection>,
) -> Result<Json<RoleResult>, ApiError> {
    let Json(request) = body
        .map_err(|_| ApiError(DomainError::invalid("body", "invalid role request JSON").into()))?;
    Ok(Json(query_roles(&store, &request).await?))
}
