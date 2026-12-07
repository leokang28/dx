use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{code}: {field}: {reason}")]
pub struct DomainError {
    pub code: String,
    pub field: String,
    pub reason: String,
}

impl DomainError {
    pub fn new(code: &str, field: &str, reason: &str) -> Self {
        Self {
            code: code.into(),
            field: field.into(),
            reason: reason.into(),
        }
    }
    pub fn invalid(field: &str, reason: &str) -> Self {
        Self::new("invalid_schema", field, reason)
    }
}

pub type Result<T> = std::result::Result<T, DomainError>;
