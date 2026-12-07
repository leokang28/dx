use crate::domain::error::DomainError;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("bounded work unit timed out")]
    WorkTimeout,
    #[error(transparent)]
    Domain(#[from] DomainError),
    #[error("database operation failed ({code})")]
    Storage { code: String, retryable: bool },
    #[error("resource not found")]
    NotFound,
}
impl AppError {
    pub fn code(&self) -> &str {
        match self {
            Self::WorkTimeout => "work_timeout",
            Self::Domain(e) => &e.code,
            Self::Storage { .. } => "storage_unavailable",
            Self::NotFound => "not_found",
        }
    }
    pub fn retryable(&self) -> bool {
        matches!(
            self,
            Self::Storage {
                retryable: true,
                ..
            } | Self::WorkTimeout
        )
    }
}
pub type Result<T> = std::result::Result<T, AppError>;
