use crate::{application::error::AppError, domain::error::DomainError};
use axum::{
    Json,
    extract::rejection::JsonRejection,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;

pub struct ApiError(pub AppError);
impl From<AppError> for ApiError {
    fn from(value: AppError) -> Self {
        Self(value)
    }
}
#[derive(Serialize)]
pub struct ErrorBody {
    pub error: ErrorDetail,
}
#[derive(Serialize)]
pub struct ErrorDetail {
    pub code: String,
    pub retryable: bool,
    pub field: Option<String>,
}
pub fn response(
    status: StatusCode,
    code: &str,
    retryable: bool,
    field: Option<String>,
) -> Response {
    (
        status,
        Json(ErrorBody {
            error: ErrorDetail {
                code: code.into(),
                retryable,
                field,
            },
        }),
    )
        .into_response()
}
pub(crate) fn json_rejection(rejection: JsonRejection) -> ApiError {
    match rejection {
        JsonRejection::BytesRejection(_) => ApiError(
            DomainError::new(
                "payload_too_large",
                "body",
                "request body exceeds size limit or could not be buffered",
            )
            .into(),
        ),
        _ => ApiError(DomainError::invalid("body", "invalid request JSON").into()),
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match &self.0 {
            AppError::NotFound => StatusCode::NOT_FOUND,
            AppError::Storage { .. } | AppError::WorkTimeout => StatusCode::SERVICE_UNAVAILABLE,
            AppError::Domain(e) => match e.code.as_str() {
                "payload_too_large" => StatusCode::PAYLOAD_TOO_LARGE,
                "invariant_violation" => StatusCode::INTERNAL_SERVER_ERROR,
                "context_conflict"
                | "not_ready"
                | "version_not_visible"
                | "idempotency_conflict"
                | "revision_conflict"
                | "ownership_lost" => StatusCode::CONFLICT,
                "capability_missing" | "capacity_exceeded" => StatusCode::UNPROCESSABLE_ENTITY,
                _ => StatusCode::BAD_REQUEST,
            },
        };
        let field = match &self.0 {
            AppError::Domain(e) => Some(e.field.clone()),
            _ => None,
        };
        response(status, self.0.code(), self.0.retryable(), field)
    }
}
