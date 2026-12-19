//! Pure business rules for the OpenProject-compatible Rust implementation.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiErrorKind {
    Unauthenticated,
    InvalidCredentials,
    MissingPermission,
    NotFound,
    InvalidQuery,
    BadRequest,
    InvalidSignal,
    MultipleErrors,
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    kind: ApiErrorKind,
    message: String,
    errors: Vec<ApiError>,
}

impl ApiError {
    pub fn unauthenticated() -> Self {
        Self {
            kind: ApiErrorKind::Unauthenticated,
            message: "You need to be authenticated to access this resource.".into(),
            errors: Vec::new(),
        }
    }

    pub fn invalid_credentials() -> Self {
        Self {
            kind: ApiErrorKind::InvalidCredentials,
            message: "You did not provide the correct credentials.".into(),
            errors: Vec::new(),
        }
    }

    pub fn missing_permission() -> Self {
        Self {
            kind: ApiErrorKind::MissingPermission,
            message: "You are not authorized to access this resource.".into(),
            errors: Vec::new(),
        }
    }

    pub fn not_found() -> Self {
        Self {
            kind: ApiErrorKind::NotFound,
            message: "The requested resource could not be found.".into(),
            errors: Vec::new(),
        }
    }

    pub fn invalid_query(message: impl Into<String>) -> Self {
        Self {
            kind: ApiErrorKind::InvalidQuery,
            message: message.into(),
            errors: Vec::new(),
        }
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self {
            kind: ApiErrorKind::BadRequest,
            message: message.into(),
            errors: Vec::new(),
        }
    }

    pub fn invalid_signal(message: impl Into<String>) -> Self {
        Self {
            kind: ApiErrorKind::InvalidSignal,
            message: message.into(),
            errors: Vec::new(),
        }
    }

    pub fn not_found_with(message: impl Into<String>) -> Self {
        Self {
            kind: ApiErrorKind::NotFound,
            message: message.into(),
            errors: Vec::new(),
        }
    }

    pub fn internal() -> Self {
        Self {
            kind: ApiErrorKind::Internal,
            message: "An internal error has occurred.".into(),
            errors: Vec::new(),
        }
    }

    pub fn kind(&self) -> ApiErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn status_code(&self) -> u16 {
        match self.kind {
            ApiErrorKind::Unauthenticated | ApiErrorKind::InvalidCredentials => 401,
            ApiErrorKind::MissingPermission => 403,
            ApiErrorKind::NotFound => 404,
            ApiErrorKind::InvalidQuery | ApiErrorKind::BadRequest | ApiErrorKind::InvalidSignal => {
                400
            }
            ApiErrorKind::MultipleErrors => 422,
            ApiErrorKind::Internal => 500,
        }
    }

    pub fn localized_message(&self, locale: &str) -> &str {
        if matches!(
            self.kind,
            ApiErrorKind::InvalidQuery
                | ApiErrorKind::BadRequest
                | ApiErrorKind::InvalidSignal
                | ApiErrorKind::MultipleErrors
        ) {
            return &self.message;
        }
        let language = locale.to_ascii_lowercase();
        match language.as_str() {
            "de" | "de-de" => match self.kind {
                ApiErrorKind::Unauthenticated => {
                    "Sie müssen sich authentifizieren, um auf die Ressource zugreifen zu können."
                }
                ApiErrorKind::InvalidCredentials => {
                    "Die von Ihnen benutzten Zugangsdaten sind nicht korrekt."
                }
                ApiErrorKind::MissingPermission => {
                    "Sie sind nicht berechtigt auf diese Ressource zuzugreifen."
                }
                ApiErrorKind::NotFound => {
                    "Die angeforderte Ressource konnte nicht gefunden werden."
                }
                ApiErrorKind::InvalidQuery
                | ApiErrorKind::BadRequest
                | ApiErrorKind::InvalidSignal
                | ApiErrorKind::MultipleErrors => &self.message,
                ApiErrorKind::Internal => "Ein interner Fehler ist aufgetreten.",
            },
            "zh-cn" | "zh" => match self.kind {
                ApiErrorKind::Unauthenticated => "你需要被授权访问该资源。",
                ApiErrorKind::InvalidCredentials => "你没有提供正确的凭据。",
                ApiErrorKind::MissingPermission => "您无权访问此资源。",
                ApiErrorKind::NotFound => "找不到所请求的资源。",
                ApiErrorKind::InvalidQuery
                | ApiErrorKind::BadRequest
                | ApiErrorKind::InvalidSignal
                | ApiErrorKind::MultipleErrors => &self.message,
                ApiErrorKind::Internal => "发生内部错误。",
            },
            _ => self.message(),
        }
    }

    pub fn identifier(&self) -> &'static str {
        match self.kind {
            ApiErrorKind::Unauthenticated | ApiErrorKind::InvalidCredentials => {
                "urn:openproject-org:api:v3:errors:Unauthenticated"
            }
            ApiErrorKind::MissingPermission => {
                "urn:openproject-org:api:v3:errors:MissingPermission"
            }
            ApiErrorKind::NotFound => "urn:openproject-org:api:v3:errors:NotFound",
            ApiErrorKind::InvalidQuery => "urn:openproject-org:api:v3:errors:InvalidQuery",
            ApiErrorKind::BadRequest => "urn:openproject-org:api:v3:errors:BadRequest",
            ApiErrorKind::InvalidSignal => "urn:openproject-org:api:v3:errors:InvalidSignal",
            ApiErrorKind::MultipleErrors => "urn:openproject-org:api:v3:errors:MultipleErrors",
            ApiErrorKind::Internal => "urn:openproject-org:api:v3:errors:InternalServerError",
        }
    }

    pub fn multiple_errors(mut errors: Vec<ApiError>) -> Self {
        if errors.is_empty() {
            return Self::internal();
        }
        if errors.len() == 1 {
            return errors.remove(0);
        }
        Self {
            kind: ApiErrorKind::MultipleErrors,
            message: "Multiple field constraints have been violated.".into(),
            errors,
        }
    }

    pub fn errors(&self) -> &[ApiError] {
        &self.errors
    }
}

/// A principal row loaded from the legacy users table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserRecord {
    pub id: i64,
    pub login: Option<String>,
    pub user_type: Option<String>,
    pub admin: bool,
    pub status: i32,
    pub language: Option<String>,
}

impl UserRecord {
    pub fn is_anonymous(&self) -> bool {
        self.user_type.as_deref() == Some("AnonymousUser")
    }

    pub fn is_locked(&self) -> bool {
        self.status == 3 && self.user_type.as_deref() != Some("SystemUser")
    }

    pub fn is_deleted(&self) -> bool {
        self.status == 5 || self.user_type.as_deref() == Some("DeletedUser")
    }

    pub fn is_active(&self) -> bool {
        self.status == 1
    }

    pub fn active_admin(&self) -> bool {
        self.admin && self.is_active()
    }

    pub fn logged_in(&self) -> bool {
        !self.is_anonymous()
    }

    pub fn authorizable(&self) -> bool {
        !(self.is_locked() || self.is_deleted()) || self.user_type.as_deref() == Some("SystemUser")
    }
}

/// Feature gates that mirror legitimate OpenProject entitlement flags.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Entitlements {
    pub readonly_work_packages: bool,
}

/// Row of statuses joined with colors.hexcode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusRecord {
    pub id: i64,
    pub name: String,
    pub category: Option<String>,
    pub is_default: bool,
    pub position: Option<i32>,
    pub default_done_ratio: i32,
    pub color_hexcode: Option<String>,
    pub is_readonly: Option<bool>,
    pub excluded_from_totals: bool,
}

/// API representation prepared by the application layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusView {
    pub id: i64,
    pub name: String,
    pub category: Option<String>,
    pub is_closed: bool,
    pub color: Option<String>,
    pub is_default: bool,
    pub is_readonly: Option<bool>,
    pub excluded_from_totals: bool,
    pub default_done_ratio: i32,
    pub position: Option<i32>,
}

impl StatusRecord {
    pub fn into_view(self, entitlements: Entitlements) -> StatusView {
        let is_closed = self.category.as_deref() == Some("closed");
        // Status#is_readonly returns false unless EnterpriseToken allows
        // :readonly_work_packages. With a legitimate entitlement the stored
        // value (including NULL) is passed through.
        let is_readonly = if entitlements.readonly_work_packages {
            self.is_readonly
        } else {
            Some(false)
        };
        StatusView {
            id: self.id,
            name: self.name,
            category: self.category,
            is_closed,
            color: self.color_hexcode,
            is_default: self.is_default,
            is_readonly,
            excluded_from_totals: self.excluded_from_totals,
            default_done_ratio: self.default_done_ratio,
            position: self.position,
        }
    }
}
