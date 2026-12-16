//! Application use cases and repository ports.

use std::fmt;

use async_trait::async_trait;
use base64::Engine;
use hmac::{Hmac, Mac};
use md5::Md5;
use oprs_domain::{ApiError, Entitlements, StatusRecord, StatusView, UserRecord};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoError {
    message: String,
}

impl RepoError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for RepoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "repository error: {}", self.message)
    }
}

impl std::error::Error for RepoError {}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstanceSettings {
    pub app_title: String,
    pub user_format: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserProfile {
    pub id: i64,
    pub login: Option<String>,
    pub admin: bool,
    pub status: i32,
    pub language: Option<String>,
    pub firstname: String,
    pub lastname: String,
    pub mail: String,
    pub identity_url: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootView {
    pub instance_name: String,
    pub core_version: Option<String>,
    pub memberships: bool,
    pub user: Option<(i64, String)>,
    pub user_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeView {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub color: Option<String>,
    pub position: Option<i32>,
    pub is_default: bool,
    pub is_milestone: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriorityView {
    pub id: i64,
    pub name: String,
    pub position: Option<i32>,
    pub color: Option<String>,
    pub is_default: bool,
    pub is_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedText {
    pub raw: String,
    pub html: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectStatusView {
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRecord {
    pub id: i64,
    pub identifier: Option<String>,
    pub name: Option<String>,
    pub active: bool,
    pub public: bool,
    pub description: Option<String>,
    pub status_explanation: Option<String>,
    pub status_code: Option<i32>,
    pub parent_id: Option<i64>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub favorited: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectDetailView {
    pub favorited: bool,
    pub id: i64,
    pub identifier: Option<String>,
    pub name: Option<String>,
    pub active: bool,
    pub public: bool,
    pub description: Option<FormattedText>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub status_explanation: Option<FormattedText>,
    pub status: Option<ProjectStatusView>,
    pub can_view_project: bool,
    pub can_add_work_packages: bool,
    pub can_view_work_packages: bool,
    pub can_view_file_links: bool,
    pub can_manage_versions: bool,
    pub can_view_members: bool,
    pub can_manage_types: bool,
    pub can_edit_project: bool,
    pub is_admin: bool,
    pub is_logged_in: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserView {
    pub id: i64,
    pub name: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub login: Option<String>,
    pub admin: Option<bool>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub email: Option<String>,
    pub avatar: Option<String>,
    pub status: Option<String>,
    pub identity_url: Option<Option<String>>,
    pub language: Option<String>,
    pub memberships: bool,
    pub show_user: bool,
    pub viewer_is_admin: bool,
    pub lockable: bool,
    pub activatable: bool,
}

#[async_trait]
pub trait StatusRepository: Send + Sync {
    async fn anonymous_user(&self) -> Result<Option<UserRecord>, RepoError>;
    async fn find_user_by_login(&self, login: &str) -> Result<Option<UserRecord>, RepoError>;
    async fn user_has_view_work_packages_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError>;
    async fn user_has_view_work_package(&self, user: &UserRecord) -> Result<bool, RepoError>;
    async fn list_statuses(&self) -> Result<Vec<StatusRecord>, RepoError>;
    async fn find_status(&self, id: i64) -> Result<Option<StatusRecord>, RepoError>;
    async fn instance_settings(&self) -> Result<InstanceSettings, RepoError>;
    async fn user_profile(&self, id: i64) -> Result<Option<UserProfile>, RepoError>;
    async fn visible_user_profile(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<UserProfile>, RepoError>;
    async fn user_can_view_members_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError>;
    async fn user_has_types_permission_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError>;
    async fn list_types(&self) -> Result<Vec<TypeView>, RepoError>;
    async fn find_type(&self, id: i64) -> Result<Option<TypeView>, RepoError>;
    async fn list_priorities(&self) -> Result<Vec<PriorityView>, RepoError>;
    async fn find_priority(&self, id: i64) -> Result<Option<PriorityView>, RepoError>;
    async fn visible_project_detail_record(
        &self,
        viewer: &UserRecord,
        key: &str,
    ) -> Result<Option<ProjectRecord>, RepoError>;
    async fn project_permissions(
        &self,
        viewer: &UserRecord,
        project_id: i64,
    ) -> Result<Vec<String>, RepoError>;
}

/// Authentication settings loaded from the OpenProject settings table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthSettings {
    pub api_tokens_enabled: bool,
    pub hashed_token_pepper: Option<String>,
    pub session_cookie_name: String,
    pub session_ttl_enabled: bool,
    pub session_ttl_minutes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    pub user_id: Option<i64>,
    pub updated_at_epoch: Option<i64>,
    pub user: Option<UserRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionAuthOutcome {
    Authenticated(UserRecord),
    Missing,
    Expired,
    UnknownUser,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordUser {
    pub user: UserRecord,
    pub password_hash: String,
    pub force_password_change: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginOutcome {
    Success {
        cookie_value: String,
        user: UserRecord,
    },
    InvalidCredentials,
    PasswordChangeRequired,
    InactiveAccount,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenLookup {
    /// No unexpired API token matched the presented value.
    NotFound,
    /// Token row matched; the associated User row may be absent (deleted or unknown).
    UserRow(Option<UserRecord>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenAuthOutcome {
    Authenticated(UserRecord),
    InvalidToken,
    UnknownUser,
    InactiveUser,
}

#[async_trait]
pub trait AuthRepository: Send + Sync {
    async fn auth_settings(&self) -> Result<AuthSettings, RepoError>;
    async fn find_token_user(
        &self,
        modern_hash: &str,
        legacy_hash: Option<&str>,
    ) -> Result<TokenLookup, RepoError>;
    async fn find_session(&self, session_id: &str) -> Result<Option<SessionRecord>, RepoError>;
    async fn find_password_user(&self, login: &str) -> Result<Option<PasswordUser>, RepoError>;
    async fn create_session(
        &self,
        session_id: &str,
        user_id: i64,
        data: &str,
    ) -> Result<(), RepoError>;
    async fn delete_session(&self, session_id: &str) -> Result<(), RepoError>;
}

type HmacSha256 = Hmac<Sha256>;

fn marshal_fixnum(value: i64) -> Vec<u8> {
    if value == 0 {
        return vec![0];
    }
    if value > 0 && value < 123 {
        return vec![(value + 5) as u8];
    }
    if value < 0 && value > -124 {
        return vec![(value - 5) as i8 as u8];
    }
    let negative = value < 0;
    let mut n = value.unsigned_abs();
    let mut bytes = Vec::new();
    while n > 0 {
        bytes.push((n & 0xff) as u8);
        n >>= 8;
    }
    let mut out = Vec::with_capacity(bytes.len() + 1);
    let len = bytes.len() as u8;
    out.push(if negative {
        256u16.wrapping_sub(len as u16) as u8
    } else {
        len
    });
    out.extend_from_slice(&bytes);
    out
}

/// Convert Unix epoch seconds into UTC (year, month, day, hour, minute, second).
fn utc_components(epoch_secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = epoch_secs.div_euclid(86_400);
    let secs = epoch_secs.rem_euclid(86_400);
    let hour = (secs / 3600) as u32;
    let minute = ((secs % 3600) / 60) as u32;
    let second = (secs % 60) as u32;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if month <= 2 { y + 1 } else { y };
    (year, month, day, hour, minute, second)
}

/// Extract a named cookie value from an HTTP Cookie header.
pub fn extract_cookie(header: &str, name: &str) -> Option<String> {
    for part in header.split(';') {
        let part = part.trim();
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        if key.trim() == name {
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|inner| inner.strip_suffix('"'))
                .unwrap_or(value);
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// API token authentication mirroring Token::API / HashedToken / Expirable
/// and User.find_by_api_key in OpenProject v18.0.2.
pub struct AuthService<R> {
    repo: R,
    legacy_secret_key_base: Option<String>,
}

impl<R: AuthRepository> AuthService<R> {
    pub fn new(repo: R, legacy_secret_key_base: Option<String>) -> Self {
        Self {
            repo,
            legacy_secret_key_base,
        }
    }

    pub fn modern_token_hash(pepper: &str, plaintext: &str) -> String {
        let mut mac = HmacSha256::new_from_slice(pepper.as_bytes())
            .expect("HMAC-SHA256 accepts keys of any length");
        mac.update(plaintext.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    pub fn legacy_token_hash(secret_key_base: &str, plaintext: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(plaintext.as_bytes());
        hasher.update(secret_key_base.as_bytes());
        hex::encode(hasher.finalize())
    }

    /// Authenticate a Rails/OpenProject ActiveRecord session cookie.
    /// Mirrors Warden Session strategy + Sessions::SqlBypass lookup:
    /// private_id = "2::" + SHA256(cookie_value), TTL from settings.
    pub async fn authenticate_session_cookie(
        &self,
        cookie_header: Option<&str>,
    ) -> Result<SessionAuthOutcome, ApiError> {
        let Some(cookie_header) = cookie_header else {
            return Ok(SessionAuthOutcome::Missing);
        };
        let settings = self
            .repo
            .auth_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let cookie_name = if settings.session_cookie_name.is_empty() {
            "_open_project_session"
        } else {
            settings.session_cookie_name.as_str()
        };
        let Some(cookie_value) = extract_cookie(cookie_header, cookie_name) else {
            return Ok(SessionAuthOutcome::Missing);
        };
        let mut hasher = Sha256::new();
        hasher.update(cookie_value.as_bytes());
        let private_id = format!("2::{}", hex::encode(hasher.finalize()));
        let Some(record) = self
            .repo
            .find_session(&private_id)
            .await
            .map_err(|_| ApiError::internal())?
        else {
            return Ok(SessionAuthOutcome::Missing);
        };
        if settings.session_ttl_enabled && settings.session_ttl_minutes >= 5 {
            let now_epoch = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_secs() as i64)
                .unwrap_or(0);
            match record.updated_at_epoch {
                Some(updated) if updated + settings.session_ttl_minutes * 60 >= now_epoch => {}
                _ => return Ok(SessionAuthOutcome::Expired),
            }
        }
        let Some(user_id) = record.user_id else {
            return Ok(SessionAuthOutcome::Missing);
        };
        match record.user {
            Some(user) if user.id == user_id && !user.is_deleted() => {
                Ok(SessionAuthOutcome::Authenticated(user))
            }
            _ => Ok(SessionAuthOutcome::UnknownUser),
        }
    }

    pub fn session_private_id(cookie_value: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(cookie_value.as_bytes());
        format!("2::{}", hex::encode(hasher.finalize()))
    }

    /// Encode a minimal Rails/OpenProject Marshal session hash:
    /// {"user_id" => Integer, "updated_at" => Time.utc(...)}
    pub fn marshal_session_bytes(user_id: i64, epoch_secs: i64) -> Vec<u8> {
        let (year, month, day, hour, minute, second) = utc_components(epoch_secs);
        let word1: u32 =
            0xC000_0000 | (((year - 1900) as u32) << 14) | ((month - 1) << 10) | (day << 5) | hour;
        let word2: u32 = (minute << 26) | (second << 20);
        let mut out = Vec::new();
        out.extend_from_slice(&[0x04, 0x08, 0x7b, 0x07]);
        out.extend_from_slice(&[0x49, 0x22, 0x0c]);
        out.extend_from_slice(b"user_id");
        out.extend_from_slice(&[0x06, 0x3a, 0x06, 0x45, 0x54, 0x69]);
        out.extend_from_slice(&marshal_fixnum(user_id));
        out.extend_from_slice(&[0x49, 0x22, 0x0f]);
        out.extend_from_slice(b"updated_at");
        out.extend_from_slice(&[0x06, 0x3b, 0x00, 0x54]);
        out.extend_from_slice(&[0x49, 0x75, 0x3a, 0x09]);
        out.extend_from_slice(b"Time");
        out.push(0x0d);
        out.extend_from_slice(&word1.to_le_bytes());
        out.extend_from_slice(&word2.to_le_bytes());
        out.extend_from_slice(&[0x06, 0x3a, 0x09]);
        out.extend_from_slice(b"zone");
        out.extend_from_slice(&[0x49, 0x22, 0x08]);
        out.extend_from_slice(b"UTC");
        out.extend_from_slice(&[0x06, 0x3b, 0x00, 0x46]);
        out
    }

    pub fn marshal_session_data(user_id: i64, epoch_secs: i64) -> String {
        base64::engine::general_purpose::STANDARD
            .encode(Self::marshal_session_bytes(user_id, epoch_secs))
    }

    pub async fn login(&self, login: &str, password: &str) -> Result<LoginOutcome, ApiError> {
        let Some(record) = self
            .repo
            .find_password_user(login)
            .await
            .map_err(|_| ApiError::internal())?
        else {
            return Ok(LoginOutcome::InvalidCredentials);
        };
        let valid = bcrypt::verify(password, &record.password_hash).unwrap_or(false);
        if !valid {
            return Ok(LoginOutcome::InvalidCredentials);
        }
        if record.force_password_change {
            return Ok(LoginOutcome::PasswordChangeRequired);
        }
        if !record.user.is_active() || record.user.is_deleted() {
            return Ok(LoginOutcome::InactiveAccount);
        }
        let random: [u8; 16] = rand::random();
        let cookie_value = hex::encode(random);
        let session_id = Self::session_private_id(&cookie_value);
        let now_epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        let data = Self::marshal_session_data(record.user.id, now_epoch);
        self.repo
            .create_session(&session_id, record.user.id, &data)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(LoginOutcome::Success {
            cookie_value,
            user: record.user,
        })
    }

    pub async fn logout(&self, cookie_value: &str) -> Result<(), ApiError> {
        if cookie_value.is_empty() {
            return Ok(());
        }
        let session_id = Self::session_private_id(cookie_value);
        self.repo
            .delete_session(&session_id)
            .await
            .map_err(|_| ApiError::internal())
    }

    pub async fn logout_from_header(&self, cookie_header: Option<&str>) -> Result<(), ApiError> {
        let Some(cookie_header) = cookie_header else {
            return Ok(());
        };
        let settings = self
            .repo
            .auth_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let cookie_name = if settings.session_cookie_name.is_empty() {
            "_open_project_session"
        } else {
            settings.session_cookie_name.as_str()
        };
        if let Some(cookie_value) = extract_cookie(cookie_header, cookie_name) {
            self.logout(&cookie_value).await?;
        }
        Ok(())
    }

    pub async fn authenticate_api_token(
        &self,
        plaintext: &str,
    ) -> Result<TokenAuthOutcome, ApiError> {
        if plaintext.is_empty() {
            return Ok(TokenAuthOutcome::InvalidToken);
        }
        let settings = self
            .repo
            .auth_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        if !settings.api_tokens_enabled {
            return Ok(TokenAuthOutcome::InvalidToken);
        }
        let Some(pepper) = settings
            .hashed_token_pepper
            .as_deref()
            .filter(|value| !value.is_empty())
        else {
            return Ok(TokenAuthOutcome::InvalidToken);
        };
        let modern_hash = Self::modern_token_hash(pepper, plaintext);
        let legacy_hash = self
            .legacy_secret_key_base
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|secret| Self::legacy_token_hash(secret, plaintext));
        let lookup = self
            .repo
            .find_token_user(&modern_hash, legacy_hash.as_deref())
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(match lookup {
            TokenLookup::NotFound => TokenAuthOutcome::InvalidToken,
            TokenLookup::UserRow(None) => TokenAuthOutcome::UnknownUser,
            TokenLookup::UserRow(Some(user)) if user.is_deleted() => TokenAuthOutcome::UnknownUser,
            TokenLookup::UserRow(Some(user)) if user.is_active() => {
                TokenAuthOutcome::Authenticated(user)
            }
            TokenLookup::UserRow(Some(_)) => TokenAuthOutcome::InactiveUser,
        })
    }
}

pub struct StatusService<R> {
    repo: R,
    entitlements: Entitlements,
}

impl<R: StatusRepository> StatusService<R> {
    pub fn new(repo: R, entitlements: Entitlements) -> Self {
        Self { repo, entitlements }
    }

    pub fn repo(&self) -> &R {
        &self.repo
    }

    pub async fn anonymous_user(&self) -> Result<Option<UserRecord>, ApiError> {
        self.repo
            .anonymous_user()
            .await
            .map_err(|_| ApiError::internal())
    }

    pub async fn user_by_login(&self, login: &str) -> Result<Option<UserRecord>, ApiError> {
        self.repo
            .find_user_by_login(login)
            .await
            .map_err(|_| ApiError::internal())
    }

    /// GET /api/v3/statuses. Mirrors StatusesAPI authorization followed by
    /// Status.visible collection scoping.
    pub async fn list_statuses(&self, user: &UserRecord) -> Result<Vec<StatusView>, ApiError> {
        let can_access = self
            .repo
            .user_has_view_work_package(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !can_access {
            return Err(ApiError::missing_permission());
        }

        let visible_in_any_project = self
            .repo
            .user_has_view_work_packages_in_any_project(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !visible_in_any_project {
            return Ok(Vec::new());
        }

        let rows = self
            .repo
            .list_statuses()
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(rows
            .into_iter()
            .map(|row| row.into_view(self.entitlements))
            .collect())
    }

    /// GET /api/v3/statuses/:id. Mirrors Status.visible.find(params[:id]).
    fn format_user_name(profile: &UserProfile, user_format: &str) -> String {
        let first = profile.firstname.trim();
        let last = profile.lastname.trim();
        match user_format.trim() {
            "lastname_firstname" => format!("{last} {first}"),
            "lastname_n_firstname" => format!("{last}{first}"),
            "lastname_comma_firstname" => format!("{last}, {first}"),
            "firstname" => first.to_string(),
            "username" => profile.login.clone().unwrap_or_default(),
            _ => format!("{first} {last}"),
        }
    }

    fn status_name(status: i32) -> &'static str {
        match status {
            1 => "active",
            2 => "registered",
            3 => "locked",
            4 => "invited",
            5 => "deleted",
            _ => "active",
        }
    }

    /// GET /api/v3. Mirrors RootRepresenter.
    pub async fn root_view(&self, user: &UserRecord) -> Result<RootView, ApiError> {
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let instance_name = if settings.app_title.trim().is_empty() {
            "OpenProject".to_string()
        } else {
            settings.app_title.clone()
        };
        let memberships = self
            .repo
            .user_can_view_members_in_any_project(user)
            .await
            .map_err(|_| ApiError::internal())?;
        let user_link = if user.logged_in() {
            let name = match self
                .repo
                .user_profile(user.id)
                .await
                .map_err(|_| ApiError::internal())?
            {
                Some(profile) => Self::format_user_name(&profile, &settings.user_format),
                None => user.login.clone().unwrap_or_default(),
            };
            Some((user.id, name))
        } else {
            None
        };
        let core_version = if user.active_admin() {
            Some("18.0.2".to_string())
        } else {
            None
        };
        Ok(RootView {
            instance_name,
            core_version,
            memberships,
            user: user_link,
            user_id: user.id,
        })
    }

    /// GET /api/v3/types. Authorization mirrors TypesAPI after_validation.
    pub async fn list_types(&self, user: &UserRecord) -> Result<Vec<TypeView>, ApiError> {
        let allowed = self
            .repo
            .user_has_types_permission_in_any_project(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        self.repo
            .list_types()
            .await
            .map_err(|_| ApiError::internal())
    }

    pub async fn get_type(&self, user: &UserRecord, id: i64) -> Result<TypeView, ApiError> {
        let allowed = self
            .repo
            .user_has_types_permission_in_any_project(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        self.repo
            .find_type(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)
    }

    /// GET /api/v3/priorities. Authorization mirrors authorize_in_any_work_package(:view_work_packages).
    pub async fn list_priorities(&self, user: &UserRecord) -> Result<Vec<PriorityView>, ApiError> {
        let allowed = self
            .repo
            .user_has_view_work_package(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        self.repo
            .list_priorities()
            .await
            .map_err(|_| ApiError::internal())
    }

    pub async fn get_priority(&self, user: &UserRecord, id: i64) -> Result<PriorityView, ApiError> {
        let allowed = self
            .repo
            .user_has_view_work_package(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        self.repo
            .find_priority(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)
    }

    async fn build_user_view(
        &self,
        viewer: &UserRecord,
        profile: UserProfile,
        user_format: &str,
    ) -> Result<UserView, ApiError> {
        let viewer_is_admin = viewer.active_admin();
        let is_self = viewer.id == profile.id;
        let can_manage = viewer_is_admin || is_self;
        let can_see_dates = viewer_is_admin || is_self;
        let can_view_email = viewer_is_admin || is_self;
        let name = Self::format_user_name(&profile, user_format);
        let memberships = self
            .repo
            .user_can_view_members_in_any_project(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        let avatar = if profile.mail.trim().is_empty() {
            None
        } else {
            let hash = hex::encode(Md5::digest(profile.mail.trim().to_lowercase().as_bytes()));
            Some(format!(
                "http://gravatar.com/avatar/{hash}?default=404&secure=false"
            ))
        };
        let show_user = profile.status != 3 && profile.status != 5;
        Ok(UserView {
            id: profile.id,
            name,
            created_at: if can_see_dates {
                profile.created_at
            } else {
                None
            },
            updated_at: if can_see_dates {
                profile.updated_at
            } else {
                None
            },
            login: if can_manage { profile.login } else { None },
            admin: if viewer_is_admin {
                Some(profile.admin)
            } else {
                None
            },
            first_name: can_manage.then(|| profile.firstname.clone()),
            last_name: can_manage.then(|| profile.lastname.clone()),
            email: can_view_email.then(|| profile.mail.clone()),
            avatar,
            status: can_manage.then(|| Self::status_name(profile.status).to_string()),
            identity_url: can_manage.then_some(profile.identity_url),
            language: can_manage.then_some(profile.language).flatten(),
            memberships,
            show_user,
            viewer_is_admin,
            lockable: profile.status == 1,
            activatable: profile.status == 3,
        })
    }

    fn format_plain_markdown(raw: &str) -> FormattedText {
        let trimmed = raw.trim();
        let html = if trimmed.is_empty() {
            String::new()
        } else {
            trimmed
                .split("\n\n")
                .filter(|part| !part.trim().is_empty())
                .map(|part| {
                    let escaped = part
                        .trim()
                        .replace('&', "&amp;")
                        .replace('<', "&lt;")
                        .replace('>', "&gt;");
                    format!("<p class=\"op-uc-p\">{escaped}</p>")
                })
                .collect::<Vec<_>>()
                .join("")
        };
        FormattedText {
            raw: raw.to_string(),
            html,
        }
    }

    fn project_status_name(code: i32) -> Option<&'static str> {
        match code {
            0 => Some("On track"),
            1 => Some("At risk"),
            2 => Some("Off track"),
            3 => Some("Not started"),
            4 => Some("Finished"),
            5 => Some("Discontinued"),
            _ => None,
        }
    }

    /// GET /api/v3/projects/:id. Mirrors ProjectsAPI route_param show + ProjectRepresenter.
    pub async fn project_detail_view(
        &self,
        viewer: &UserRecord,
        key: &str,
    ) -> Result<ProjectDetailView, ApiError> {
        let record = self
            .repo
            .visible_project_detail_record(viewer, key)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let permissions = self
            .repo
            .project_permissions(viewer, record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let is_admin = viewer.active_admin();
        let has = |name: &str| is_admin || permissions.iter().any(|p| p == name);
        let can_view_project = has("view_project");
        let description = can_view_project.then(|| {
            Self::format_plain_markdown(record.description.as_deref().unwrap_or_default())
        });
        let status_explanation = can_view_project.then(|| {
            Self::format_plain_markdown(record.status_explanation.as_deref().unwrap_or_default())
        });
        let status = if can_view_project {
            record.status_code.and_then(|code| {
                Self::project_status_name(code).map(|name| ProjectStatusView {
                    code: match code {
                        0 => "on_track",
                        1 => "at_risk",
                        2 => "off_track",
                        3 => "not_started",
                        4 => "finished",
                        5 => "discontinued",
                        _ => "",
                    }
                    .to_string(),
                    name: name.to_string(),
                })
            })
        } else {
            None
        };
        Ok(ProjectDetailView {
            favorited: record.favorited,
            id: record.id,
            identifier: record.identifier,
            name: record.name,
            active: record.active,
            public: record.public,
            description,
            created_at: record.created_at,
            updated_at: record.updated_at,
            status_explanation,
            status,
            can_view_project,
            can_add_work_packages: has("add_work_packages"),
            can_view_work_packages: has("view_work_packages"),
            can_view_file_links: has("view_file_links"),
            can_manage_versions: has("manage_versions"),
            can_view_members: has("view_members"),
            can_manage_types: has("manage_types"),
            can_edit_project: has("edit_project"),
            is_admin,
            is_logged_in: viewer.logged_in(),
        })
    }

    /// GET /api/v3/users/me. Mirrors UsersAPI route_param :id == "me" + UserRepresenter.
    pub async fn me_view(&self, user: &UserRecord) -> Result<UserView, ApiError> {
        self.user_detail_view(user, user.id).await
    }

    /// GET /api/v3/users/:id. Mirrors User.visible.find_by_unique!(id) + UserRepresenter.
    pub async fn user_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<UserView, ApiError> {
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let profile = self
            .repo
            .visible_user_profile(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        self.build_user_view(viewer, profile, &settings.user_format)
            .await
    }

    pub async fn get_status(&self, user: &UserRecord, id: i64) -> Result<StatusView, ApiError> {
        let can_access = self
            .repo
            .user_has_view_work_package(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !can_access {
            return Err(ApiError::missing_permission());
        }

        let visible_in_any_project = self
            .repo
            .user_has_view_work_packages_in_any_project(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !visible_in_any_project {
            return Err(ApiError::not_found());
        }

        let row = self
            .repo
            .find_status(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        Ok(row.into_view(self.entitlements))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeRepo {
        can_work_package: bool,
        can_any_project: bool,
        rows: Vec<StatusRecord>,
    }

    #[async_trait]
    impl StatusRepository for FakeRepo {
        async fn anonymous_user(&self) -> Result<Option<UserRecord>, RepoError> {
            Ok(None)
        }
        async fn find_user_by_login(&self, _login: &str) -> Result<Option<UserRecord>, RepoError> {
            Ok(None)
        }
        async fn user_has_view_work_packages_in_any_project(
            &self,
            _user: &UserRecord,
        ) -> Result<bool, RepoError> {
            Ok(self.can_any_project)
        }
        async fn user_has_view_work_package(&self, _user: &UserRecord) -> Result<bool, RepoError> {
            Ok(self.can_work_package)
        }
        async fn list_statuses(&self) -> Result<Vec<StatusRecord>, RepoError> {
            Ok(self.rows.clone())
        }
        async fn find_status(&self, id: i64) -> Result<Option<StatusRecord>, RepoError> {
            Ok(self.rows.iter().find(|r| r.id == id).cloned())
        }
        async fn instance_settings(&self) -> Result<InstanceSettings, RepoError> {
            Ok(InstanceSettings {
                app_title: "OpenProject".into(),
                user_format: "firstname_lastname".into(),
            })
        }
        async fn user_profile(&self, _id: i64) -> Result<Option<UserProfile>, RepoError> {
            Ok(None)
        }
        async fn visible_user_profile(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<UserProfile>, RepoError> {
            Ok(None)
        }
        async fn user_can_view_members_in_any_project(
            &self,
            _user: &UserRecord,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn user_has_types_permission_in_any_project(
            &self,
            _user: &UserRecord,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn list_types(&self) -> Result<Vec<TypeView>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_type(&self, _id: i64) -> Result<Option<TypeView>, RepoError> {
            Ok(None)
        }
        async fn list_priorities(&self) -> Result<Vec<PriorityView>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_priority(&self, _id: i64) -> Result<Option<PriorityView>, RepoError> {
            Ok(None)
        }
        async fn visible_project_detail_record(
            &self,
            _viewer: &UserRecord,
            _key: &str,
        ) -> Result<Option<ProjectRecord>, RepoError> {
            Ok(None)
        }
        async fn project_permissions(
            &self,
            _viewer: &UserRecord,
            _project_id: i64,
        ) -> Result<Vec<String>, RepoError> {
            Ok(Vec::new())
        }
    }

    fn user() -> UserRecord {
        UserRecord {
            id: 5,
            login: Some("member".into()),
            user_type: Some("User".into()),
            admin: false,
            status: 1,
            language: Some("en".into()),
        }
    }

    fn row(id: i64, category: &str, readonly: Option<bool>) -> StatusRecord {
        StatusRecord {
            id,
            name: format!("status-{id}"),
            category: Some(category.into()),
            is_default: false,
            position: Some(id as i32),
            default_done_ratio: 0,
            color_hexcode: None,
            is_readonly: readonly,
            excluded_from_totals: false,
        }
    }

    #[test]
    fn api_token_hash_functions_match_reference_algorithms() {
        assert_eq!(
            AuthService::<FakeAuthRepo>::modern_token_hash("pepper", "opapi-test"),
            "f3b7d0b0c1c28253380c0011b8e7cf8e1a98306aed015ce6673f6f193cfcf6fb"
        );
        assert_eq!(
            AuthService::<FakeAuthRepo>::legacy_token_hash("secret", "opapi-test"),
            "80611d3232bffbcb73a50c69a9095fda11ad7f82c1eb725f7ee965f919259365"
        );
    }

    struct FakeAuthRepo;

    #[async_trait]
    impl AuthRepository for FakeAuthRepo {
        async fn auth_settings(&self) -> Result<AuthSettings, RepoError> {
            Ok(AuthSettings {
                api_tokens_enabled: true,
                hashed_token_pepper: Some("pepper".into()),
                session_cookie_name: "_open_project_session".into(),
                session_ttl_enabled: false,
                session_ttl_minutes: 0,
            })
        }
        async fn find_token_user(
            &self,
            _modern_hash: &str,
            _legacy_hash: Option<&str>,
        ) -> Result<TokenLookup, RepoError> {
            Ok(TokenLookup::NotFound)
        }
        async fn find_session(
            &self,
            _session_id: &str,
        ) -> Result<Option<SessionRecord>, RepoError> {
            Ok(None)
        }
        async fn find_password_user(
            &self,
            _login: &str,
        ) -> Result<Option<PasswordUser>, RepoError> {
            Ok(None)
        }
        async fn create_session(
            &self,
            _session_id: &str,
            _user_id: i64,
            _data: &str,
        ) -> Result<(), RepoError> {
            Ok(())
        }
        async fn delete_session(&self, _session_id: &str) -> Result<(), RepoError> {
            Ok(())
        }
    }

    #[test]
    fn marshal_session_bytes_match_ruby_sample() {
        let bytes = AuthService::<FakeAuthRepo>::marshal_session_bytes(5, 2_113_028_750);
        assert_eq!(
            hex::encode(bytes),
            "04087b0749220c757365725f6964063a064554690a49220f757064617465645f6174063b005449753a0954696d650d082e22c000002067063a097a6f6e65492208555443063b0046"
        );
        assert_eq!(utc_components(2_113_028_750), (2036, 12, 16, 8, 25, 50));
    }

    #[tokio::test]
    async fn share_only_scope_returns_empty_list_and_not_found_detail() {
        let repo = FakeRepo {
            can_work_package: true,
            can_any_project: false,
            rows: vec![row(1, "to_do", Some(true))],
        };
        let service = StatusService::new(repo, Entitlements::default());
        assert_eq!(service.list_statuses(&user()).await.unwrap(), Vec::new());
        assert_eq!(
            service.get_status(&user(), 1).await.unwrap_err(),
            ApiError::not_found()
        );
    }

    #[tokio::test]
    async fn missing_work_package_permission_is_rejected() {
        let repo = FakeRepo {
            can_work_package: false,
            can_any_project: true,
            rows: vec![],
        };
        let service = StatusService::new(repo, Entitlements::default());
        assert_eq!(
            service.list_statuses(&user()).await.unwrap_err(),
            ApiError::missing_permission()
        );
    }

    #[tokio::test]
    async fn readonly_flag_requires_entitlement() {
        let unlicensed = StatusService::new(
            FakeRepo {
                can_work_package: true,
                can_any_project: true,
                rows: vec![row(1, "closed", Some(true)), row(2, "to_do", None)],
            },
            Entitlements::default(),
        );
        let views = unlicensed.list_statuses(&user()).await.unwrap();
        assert!(views.iter().all(|v| v.is_readonly == Some(false)));
        assert!(views[0].is_closed);

        let licensed = StatusService::new(
            FakeRepo {
                can_work_package: true,
                can_any_project: true,
                rows: vec![row(1, "closed", Some(true)), row(2, "to_do", None)],
            },
            Entitlements {
                readonly_work_packages: true,
            },
        );
        let views = licensed.list_statuses(&user()).await.unwrap();
        assert_eq!(views[0].is_readonly, Some(true));
        assert_eq!(views[1].is_readonly, None);
    }
}
