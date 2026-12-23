//! Port of `odoo/exceptions.py`: the exception types understood by the RPC layer.
//!
//! Python has one class per exception; here they are variants of a single enum,
//! so that `Result<T, OdooError>` works everywhere without boxing. Where Python
//! code does `except UserError`, match on [`OdooError::is_user_error`]: in Python
//! `ValidationError`, `AccessError`, `AccessDenied`, `MissingError` and
//! `LockError` are all subclasses of `UserError`.

use std::fmt;

use crate::value::{Object, Value};

pub type OdooResult<T> = Result<T, OdooError>;

/// The class of a PostgreSQL error, named like `psycopg2.errorcodes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SqlErrorKind {
    UniqueViolation,
    ForeignKeyViolation,
    NotNullViolation,
    CheckViolation,
    ExclusionViolation,
    SerializationFailure,
    DeadlockDetected,
    LockNotAvailable,
    QueryCanceled,
    SyntaxError,
    UndefinedTable,
    UndefinedColumn,
    DuplicateTable,
    DuplicateColumn,
    DuplicateDatabase,
    InsufficientPrivilege,
    InvalidPassword,
    InvalidAuthorizationSpecification,
    ConnectionException,
    ConnectionFailure,
    SqlClientUnableToEstablishSqlConnection,
    InvalidTextRepresentation,
    InvalidBinaryRepresentation,
    NumericValueOutOfRange,
    DatetimeFieldOverflow,
    DivisionByZero,
    CharacterNotInRepertoire,
    FeatureNotSupported,
    ProgramLimitExceeded,
    OperatorIntervention,
    AdminShutdown,
    InternalError,
    Other,
}

impl SqlErrorKind {
    /// One of the three classes after which `odoo.service.model.retrying` retries.
    pub fn is_concurrency(self) -> bool {
        matches!(
            self,
            SqlErrorKind::LockNotAvailable | SqlErrorKind::SerializationFailure | SqlErrorKind::DeadlockDetected
        )
    }

    /// `psycopg2.errorcodes.lookup` equivalent: the error name for a SQLSTATE code.
    pub fn from_sqlstate(code: &str) -> SqlErrorKind {
        match code {
            "23505" => SqlErrorKind::UniqueViolation,
            "23503" => SqlErrorKind::ForeignKeyViolation,
            "23502" => SqlErrorKind::NotNullViolation,
            "23514" => SqlErrorKind::CheckViolation,
            "23P01" => SqlErrorKind::ExclusionViolation,
            "40001" => SqlErrorKind::SerializationFailure,
            "40P01" => SqlErrorKind::DeadlockDetected,
            "55P03" => SqlErrorKind::LockNotAvailable,
            "57014" => SqlErrorKind::QueryCanceled,
            "42601" => SqlErrorKind::SyntaxError,
            "42P01" => SqlErrorKind::UndefinedTable,
            "42703" => SqlErrorKind::UndefinedColumn,
            "42P07" => SqlErrorKind::DuplicateTable,
            "42701" => SqlErrorKind::DuplicateColumn,
            "42P04" => SqlErrorKind::DuplicateDatabase,
            "42501" => SqlErrorKind::InsufficientPrivilege,
            "28P01" => SqlErrorKind::InvalidPassword,
            "28000" => SqlErrorKind::InvalidAuthorizationSpecification,
            "08000" => SqlErrorKind::ConnectionException,
            "08006" => SqlErrorKind::ConnectionFailure,
            "08001" => SqlErrorKind::SqlClientUnableToEstablishSqlConnection,
            "22P02" => SqlErrorKind::InvalidTextRepresentation,
            "22P03" => SqlErrorKind::InvalidBinaryRepresentation,
            "22003" => SqlErrorKind::NumericValueOutOfRange,
            "22008" => SqlErrorKind::DatetimeFieldOverflow,
            "22012" => SqlErrorKind::DivisionByZero,
            "22021" => SqlErrorKind::CharacterNotInRepertoire,
            "0A000" => SqlErrorKind::FeatureNotSupported,
            "54000" => SqlErrorKind::ProgramLimitExceeded,
            "57P01" => SqlErrorKind::AdminShutdown,
            "XX000" => SqlErrorKind::InternalError,
            _ => {
                if code.starts_with("08") {
                    SqlErrorKind::ConnectionException
                } else if code.starts_with("42") {
                    SqlErrorKind::SyntaxError
                } else {
                    SqlErrorKind::Other
                }
            }
        }
    }

    /// The error name as psycopg2 reports it (`e.diag.sqlstate` looked up), e.g.
    /// `"unique_violation"`.
    pub fn name(self) -> &'static str {
        match self {
            SqlErrorKind::UniqueViolation => "unique_violation",
            SqlErrorKind::ForeignKeyViolation => "foreign_key_violation",
            SqlErrorKind::NotNullViolation => "not_null_violation",
            SqlErrorKind::CheckViolation => "check_violation",
            SqlErrorKind::ExclusionViolation => "exclusion_violation",
            SqlErrorKind::SerializationFailure => "serialization_failure",
            SqlErrorKind::DeadlockDetected => "deadlock_detected",
            SqlErrorKind::LockNotAvailable => "lock_not_available",
            SqlErrorKind::QueryCanceled => "query_canceled",
            SqlErrorKind::SyntaxError => "syntax_error",
            SqlErrorKind::UndefinedTable => "undefined_table",
            SqlErrorKind::UndefinedColumn => "undefined_column",
            SqlErrorKind::DuplicateTable => "duplicate_table",
            SqlErrorKind::DuplicateColumn => "duplicate_column",
            SqlErrorKind::DuplicateDatabase => "duplicate_database",
            SqlErrorKind::InsufficientPrivilege => "insufficient_privilege",
            SqlErrorKind::InvalidPassword => "invalid_password",
            SqlErrorKind::InvalidAuthorizationSpecification => "invalid_authorization_specification",
            SqlErrorKind::ConnectionException => "connection_exception",
            SqlErrorKind::ConnectionFailure => "connection_failure",
            SqlErrorKind::SqlClientUnableToEstablishSqlConnection => "sqlclient_unable_to_establish_sqlconnection",
            SqlErrorKind::InvalidTextRepresentation => "invalid_text_representation",
            SqlErrorKind::InvalidBinaryRepresentation => "invalid_binary_representation",
            SqlErrorKind::NumericValueOutOfRange => "numeric_value_out_of_range",
            SqlErrorKind::DatetimeFieldOverflow => "datetime_field_overflow",
            SqlErrorKind::DivisionByZero => "division_by_zero",
            SqlErrorKind::CharacterNotInRepertoire => "character_not_in_repertoire",
            SqlErrorKind::FeatureNotSupported => "feature_not_supported",
            SqlErrorKind::ProgramLimitExceeded => "program_limit_exceeded",
            SqlErrorKind::OperatorIntervention => "operator_intervention",
            SqlErrorKind::AdminShutdown => "admin_shutdown",
            SqlErrorKind::InternalError => "internal_error",
            SqlErrorKind::Other => "other",
        }
    }
}

/// A PostgreSQL error: `psycopg2.Error` with the `diag` fields Odoo code reads.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct SqlError {
    pub message: String,
    /// SQLSTATE code, empty for client-side errors.
    pub code: String,
    pub kind: SqlErrorKind,
    pub constraint_name: Option<String>,
    pub table_name: Option<String>,
    pub column_name: Option<String>,
    pub detail: Option<String>,
    pub hint: Option<String>,
}

impl SqlError {
    /// `psycopg2.errors.LockNotAvailable`, `SerializationFailure` and
    /// `DeadlockDetected`: the transaction may be retried.
    pub fn is_concurrency_error(&self) -> bool {
        matches!(
            self.kind,
            SqlErrorKind::LockNotAvailable | SqlErrorKind::SerializationFailure | SqlErrorKind::DeadlockDetected
        )
    }

    pub fn is_connection_error(&self) -> bool {
        matches!(
            self.kind,
            SqlErrorKind::ConnectionException
                | SqlErrorKind::ConnectionFailure
                | SqlErrorKind::SqlClientUnableToEstablishSqlConnection
                | SqlErrorKind::AdminShutdown
                | SqlErrorKind::OperatorIntervention
        )
    }

    /// `cr.connection.closed` after a failed query: true when the server went away.
    pub fn client_side(message: impl Into<String>) -> SqlError {
        SqlError {
            message: message.into(),
            code: String::new(),
            kind: SqlErrorKind::Other,
            constraint_name: None,
            table_name: None,
            column_name: None,
            detail: None,
            hint: None,
        }
    }
}

/// Every error that Odoo code can raise or catch.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum OdooError {
    /// `UserError`: shown to the user as is. HTTP 422.
    #[error("{0}")]
    UserError(String),
    /// `ValidationError`: a Python constraint failed. HTTP 422.
    #[error("{0}")]
    ValidationError(String),
    /// `AccessError`: access rights error. HTTP 403.
    #[error("{0}")]
    AccessError(String),
    /// `AccessDenied`: login/password error. HTTP 403.
    #[error("{0}")]
    AccessDenied(String),
    /// `MissingError`: missing record(s). HTTP 404.
    #[error("{0}")]
    MissingError(String),
    /// `LockError`: record(s) could not be locked. HTTP 409.
    #[error("{0}")]
    LockError(String),
    /// `RedirectWarning`: a warning with a button redirecting to an action.
    #[error("{message}")]
    RedirectWarning {
        message: String,
        action: Value,
        button_text: String,
        additional_context: Value,
    },
    /// `UnlinkBlockedError` (a `UserError`): records cannot be deleted because
    /// other records reference them; `context` carries what the client's
    /// dialog reads — `archivable`, `model_name`, `res_model`, `res_ids`,
    /// `blocked_ids` (web/models/models.py:367-374). HTTP 422.
    #[error("{message}")]
    UnlinkBlockedError {
        message: String,
        context: Object,
    },
    /// `ConcurrencyError`: the transaction should be retried.
    #[error("{0}")]
    ConcurrencyError(String),
    /// `CacheMiss` (`KeyError`): a value is not in the cache; internal to the ORM.
    #[error("cache miss: {0}")]
    CacheMiss(String),
    /// `psycopg2.Error`.
    #[error(transparent)]
    Sql(#[from] SqlError),
    /// Any other Python exception (`ValueError`, `KeyError`, `RuntimeError`, ...):
    /// a "Server error" for the RPC layer.
    #[error("{0}")]
    Internal(String),
}

impl OdooError {
    pub fn user(message: impl Into<String>) -> Self {
        OdooError::UserError(message.into())
    }

    pub fn validation(message: impl Into<String>) -> Self {
        OdooError::ValidationError(message.into())
    }

    pub fn access(message: impl Into<String>) -> Self {
        OdooError::AccessError(message.into())
    }

    /// `AccessDenied()` with its default message.
    pub fn access_denied() -> Self {
        OdooError::AccessDenied("Access Denied".to_string())
    }

    pub fn missing(message: impl Into<String>) -> Self {
        OdooError::MissingError(message.into())
    }

    pub fn lock(message: impl Into<String>) -> Self {
        OdooError::LockError(message.into())
    }

    pub fn internal(message: impl Into<String>) -> Self {
        OdooError::Internal(message.into())
    }

    pub fn concurrency(message: impl Into<String>) -> Self {
        OdooError::ConcurrencyError(message.into())
    }

    /// `UnlinkBlockedError(message)` with its `context` attribute
    /// (web/models/models.py:363-374).
    pub fn unlink_blocked(message: impl Into<String>, context: Object) -> Self {
        OdooError::UnlinkBlockedError { message: message.into(), context }
    }

    pub fn cache_miss(what: impl fmt::Display) -> Self {
        OdooError::CacheMiss(what.to_string())
    }

    /// The Python exception class name, as reported to RPC clients
    /// (`data.exception_type`).
    pub fn exception_type(&self) -> &'static str {
        match self {
            OdooError::UserError(_) => "UserError",
            OdooError::ValidationError(_) => "ValidationError",
            OdooError::AccessError(_) => "AccessError",
            OdooError::AccessDenied(_) => "AccessDenied",
            OdooError::MissingError(_) => "MissingError",
            OdooError::LockError(_) => "LockError",
            OdooError::RedirectWarning { .. } => "RedirectWarning",
            OdooError::UnlinkBlockedError { .. } => "UnlinkBlockedError",
            OdooError::ConcurrencyError(_) => "ConcurrencyError",
            OdooError::CacheMiss(_) => "CacheMiss",
            OdooError::Sql(_) => "psycopg2.Error",
            OdooError::Internal(_) => "RuntimeError",
        }
    }

    /// The HTTP status of the error response.
    pub fn http_status(&self) -> u16 {
        match self {
            OdooError::UserError(_)
            | OdooError::ValidationError(_)
            | OdooError::RedirectWarning { .. }
            | OdooError::UnlinkBlockedError { .. } => 422,
            OdooError::AccessError(_) | OdooError::AccessDenied(_) => 403,
            OdooError::MissingError(_) => 404,
            OdooError::LockError(_) => 409,
            _ => 500,
        }
    }

    /// `except UserError`: all the `UserError` subclasses.
    pub fn is_user_error(&self) -> bool {
        matches!(
            self,
            OdooError::UserError(_)
                | OdooError::ValidationError(_)
                | OdooError::AccessError(_)
                | OdooError::AccessDenied(_)
                | OdooError::MissingError(_)
                | OdooError::LockError(_)
                | OdooError::UnlinkBlockedError { .. }
        )
    }

    /// `getattr(exception, 'context', {})`: the data an exception carries for
    /// the client (only `UnlinkBlockedError` sets one).
    pub fn context(&self) -> Object {
        match self {
            OdooError::UnlinkBlockedError { context, .. } => context.clone(),
            _ => Object::new(),
        }
    }

    /// `getattr(exc, 'conceal_debug_traceback', False)`.
    pub fn conceal_debug_traceback(&self) -> bool {
        matches!(self, OdooError::AccessDenied(_))
    }

    /// The positional arguments of the Python exception (`data.arguments`).
    pub fn args(&self) -> Vec<Value> {
        match self {
            OdooError::RedirectWarning { message, action, button_text, additional_context } => vec![
                Value::from(message.clone()),
                action.clone(),
                Value::from(button_text.clone()),
                additional_context.clone(),
            ],
            other => vec![Value::from(other.to_string())],
        }
    }
}

impl From<std::io::Error> for OdooError {
    fn from(e: std::io::Error) -> Self {
        OdooError::Internal(e.to_string())
    }
}

impl From<serde_json::Error> for OdooError {
    fn from(e: serde_json::Error) -> Self {
        OdooError::Internal(e.to_string())
    }
}

impl From<String> for OdooError {
    fn from(s: String) -> Self {
        OdooError::Internal(s)
    }
}

impl From<&str> for OdooError {
    fn from(s: &str) -> Self {
        OdooError::Internal(s.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_error_family() {
        assert!(OdooError::validation("x").is_user_error());
        assert!(OdooError::access_denied().is_user_error());
        assert!(!OdooError::internal("x").is_user_error());
        assert_eq!(OdooError::missing("x").http_status(), 404);
        assert_eq!(OdooError::access("x").exception_type(), "AccessError");
    }

    /// `UnlinkBlockedError`: a `UserError` with a `context` for the client
    /// (web/models/models.py:363-374).
    #[test]
    fn unlink_blocked_error_family() {
        let mut context = Object::new();
        context.insert("archivable".into(), Value::Bool(true));
        context.insert("res_model".into(), Value::from("res.partner"));
        context.insert("blocked_ids".into(), Value::from_vec([Value::Int(4)]));
        let error = OdooError::unlink_blocked("The operation cannot be completed", context);
        assert!(error.is_user_error());
        assert_eq!(error.http_status(), 422);
        assert_eq!(error.exception_type(), "UnlinkBlockedError");
        assert_eq!(error.to_string(), "The operation cannot be completed");
        assert_eq!(error.args(), vec![Value::from("The operation cannot be completed")]);
        assert_eq!(error.context().get("res_model"), Some(&Value::from("res.partner")));
        // the other exceptions carry no context
        assert!(OdooError::user("x").context().is_empty());
    }

    #[test]
    fn sqlstate_names() {
        assert_eq!(SqlErrorKind::from_sqlstate("23505").name(), "unique_violation");
        assert!(SqlErrorKind::from_sqlstate("40001").is_concurrency());
        assert!(!SqlErrorKind::from_sqlstate("23505").is_concurrency());
    }
}
