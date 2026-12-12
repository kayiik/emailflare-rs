use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::json;

#[derive(Debug)]
pub struct AppError {
    pub status: StatusCode,
    pub message: String,
    /// Sent as `Retry-After` when the caller should wait and try again.
    pub retry_after: Option<u64>,
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.status.as_u16(), self.message)
    }
}

pub type AppResult<T> = Result<T, AppError>;

/// The only error fields allowed in service diagnostics are fixed labels
/// and build/source metadata. Never format the error, request or response.
#[track_caller]
pub fn report_internal(operation: &'static str, class: &'static str) {
    let site = std::panic::Location::caller();
    let file = site.file().rsplit(['/', '\\']).next().unwrap_or("unknown");
    tracing::error!(
        operation = %operation, class = %class, file = %file, line = site.line(),
        release = %env!("CARGO_PKG_VERSION"), "internal failure"
    );
}

pub fn http_error_class(err: &reqwest::Error) -> &'static str {
    if err.is_timeout() {
        "timeout"
    } else if err.is_connect() {
        "connect"
    } else if err.is_builder() {
        "invalid_request"
    } else if err.is_decode() {
        "decode"
    } else {
        "transport"
    }
}

impl AppError {
    pub fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
            retry_after: None,
        }
    }
    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(StatusCode::BAD_REQUEST, message)
    }
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(StatusCode::UNAUTHORIZED, message)
    }
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self::new(StatusCode::FORBIDDEN, message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, message)
    }
    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(StatusCode::CONFLICT, message)
    }
    /// 429 with `Retry-After: <secs>`.
    pub fn too_many_requests(message: impl Into<String>, retry_after_secs: u64) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            message: message.into(),
            retry_after: Some(retry_after_secs),
        }
    }
    #[track_caller]
    pub fn internal(
        operation: &'static str,
        class: &'static str,
        message: impl Into<String>,
    ) -> Self {
        report_internal(operation, class);
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, message)
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let body = Json(json!({ "error": self.message }));
        match self.retry_after {
            Some(secs) => {
                let mut response = (self.status, body).into_response();
                if let Ok(value) = HeaderValue::from_str(&secs.to_string()) {
                    response.headers_mut().insert(header::RETRY_AFTER, value);
                }
                response
            }
            None => (self.status, body).into_response(),
        }
    }
}

impl From<sqlx::Error> for AppError {
    #[track_caller]
    fn from(err: sqlx::Error) -> Self {
        match &err {
            sqlx::Error::RowNotFound => AppError::not_found("Not found"),
            sqlx::Error::Database(db) if db.is_unique_violation() => {
                AppError::conflict("A record with that value already exists")
            }
            _ => AppError::internal("database", "sqlx", "Database error"),
        }
    }
}

impl From<reqwest::Error> for AppError {
    #[track_caller]
    fn from(err: reqwest::Error) -> Self {
        AppError::internal(
            "http_client",
            http_error_class(&err),
            "Upstream request failed",
        )
    }
}

impl From<jsonwebtoken::errors::Error> for AppError {
    fn from(_: jsonwebtoken::errors::Error) -> Self {
        AppError::unauthorized("Unauthorized")
    }
}

impl From<serde_json::Error> for AppError {
    fn from(err: serde_json::Error) -> Self {
        AppError::bad_request(format!("Invalid JSON: {}", err))
    }
}

impl From<std::io::Error> for AppError {
    #[track_caller]
    fn from(_: std::io::Error) -> Self {
        AppError::internal("storage", "io", "Storage error")
    }
}
