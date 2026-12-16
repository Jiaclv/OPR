//! PostgreSQL repository implementation compatible with the v18.0.2 schema.

use async_trait::async_trait;
use oprs_application::{
    AuthRepository, AuthSettings, InstanceSettings, PasswordUser, PriorityView, ProjectRecord,
    RepoError, SessionRecord, StatusRepository, TokenLookup, TypeView, UserProfile,
};
use oprs_domain::{StatusRecord, UserRecord};
use sqlx::{PgPool, Row};

#[derive(Clone)]
pub struct PgStatusRepository {
    pool: PgPool,
}

impl PgStatusRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &PgPool {
        &self.pool
    }
}

fn repo_error(error: sqlx::Error) -> RepoError {
    RepoError::new(error.to_string())
}

fn user_from_row(row: &sqlx::postgres::PgRow) -> Result<UserRecord, RepoError> {
    let user_type: Option<String> = row.try_get("user_type").map_err(repo_error)?;
    Ok(UserRecord {
        id: row.try_get("id").map_err(repo_error)?,
        login: row.try_get("login").map_err(repo_error)?,
        user_type,
        admin: row.try_get("admin").map_err(repo_error)?,
        status: row.try_get("status").map_err(repo_error)?,
        language: row.try_get("language").map_err(repo_error)?,
    })
}

async fn fetch_user(
    pool: &PgPool,
    sql: &str,
    bind_login: Option<&str>,
) -> Result<Option<UserRecord>, RepoError> {
    let mut query = sqlx::query(sql);
    if let Some(login) = bind_login {
        query = query.bind(login);
    }
    let row = query.fetch_optional(pool).await.map_err(repo_error)?;
    row.as_ref().map(user_from_row).transpose()
}

fn unquote_setting(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 {
        let bytes = trimmed.as_bytes();
        if (bytes[0] == b'\'' && bytes[trimmed.len() - 1] == b'\'')
            || (bytes[0] == b'"' && bytes[trimmed.len() - 1] == b'"')
        {
            return trimmed[1..trimmed.len() - 1].to_string();
        }
    }
    trimmed.to_string()
}

fn parse_bool_setting(value: Option<&str>) -> bool {
    value
        .map(|raw| raw.trim().eq_ignore_ascii_case("true") || raw.trim() == "1")
        .unwrap_or(false)
}

#[async_trait]
impl AuthRepository for PgStatusRepository {
    async fn auth_settings(&self) -> Result<AuthSettings, RepoError> {
        let rows = sqlx::query(
            "SELECT name, value FROM settings WHERE name IN ( \
                'api_tokens_enabled', 'hashed_token_pepper', 'session_cookie_name', \
                'session_ttl_enabled', 'session_ttl')",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut settings = std::collections::HashMap::new();
        for row in rows {
            let name: String = row.try_get("name").map_err(repo_error)?;
            let value: Option<String> = row.try_get("value").map_err(repo_error)?;
            if let Some(value) = value {
                settings.insert(name, unquote_setting(&value));
            }
        }
        let session_cookie_name = settings
            .get("session_cookie_name")
            .filter(|value| !value.is_empty())
            .cloned()
            .unwrap_or_else(|| "_open_project_session".to_string());
        let session_ttl_minutes = settings
            .get("session_ttl")
            .and_then(|value| value.trim().parse::<i64>().ok())
            .unwrap_or(0);
        Ok(AuthSettings {
            api_tokens_enabled: parse_bool_setting(
                settings.get("api_tokens_enabled").map(String::as_str),
            ),
            hashed_token_pepper: settings.get("hashed_token_pepper").cloned(),
            session_cookie_name,
            session_ttl_enabled: parse_bool_setting(
                settings.get("session_ttl_enabled").map(String::as_str),
            ),
            session_ttl_minutes,
        })
    }

    async fn find_session(&self, session_id: &str) -> Result<Option<SessionRecord>, RepoError> {
        let sql = "SELECT s.user_id AS session_user_id, \
                extract(epoch from s.updated_at)::bigint AS updated_epoch, \
                u.id, u.login, u.\"type\" AS user_type, u.admin, u.status, u.language \
            FROM sessions s \
            LEFT JOIN users u ON u.id = s.user_id AND u.\"type\" = 'User' \
            WHERE s.session_id = $1 \
            LIMIT 1";
        let row = sqlx::query(sql)
            .bind(session_id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => {
                let user_id: Option<i64> = row.try_get("session_user_id").map_err(repo_error)?;
                let updated_at_epoch: Option<i64> =
                    row.try_get("updated_epoch").map_err(repo_error)?;
                let joined_user_id: Option<i64> = row.try_get("id").map_err(repo_error)?;
                let user = if joined_user_id.is_some() {
                    Some(user_from_row(&row)?)
                } else {
                    None
                };
                Ok(Some(SessionRecord {
                    user_id,
                    updated_at_epoch,
                    user,
                }))
            }
        }
    }

    async fn find_password_user(&self, login: &str) -> Result<Option<PasswordUser>, RepoError> {
        let sql = "SELECT u.id, u.login, u.\"type\" AS user_type, u.admin, u.status, u.language, \
                u.force_password_change, p.hashed_password \
            FROM users u JOIN user_passwords p ON p.user_id = u.id \
            WHERE lower(u.login) = lower($1) AND u.\"type\" = 'User' AND u.status <> 5 \
            ORDER BY p.id DESC LIMIT 1";
        let row = sqlx::query(sql)
            .bind(login)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => {
                let password_hash: String = row.try_get("hashed_password").map_err(repo_error)?;
                let force_password_change: Option<bool> =
                    row.try_get("force_password_change").map_err(repo_error)?;
                Ok(Some(PasswordUser {
                    user: user_from_row(&row)?,
                    password_hash,
                    force_password_change: force_password_change.unwrap_or(false),
                }))
            }
        }
    }

    async fn create_session(
        &self,
        session_id: &str,
        user_id: i64,
        data: &str,
    ) -> Result<(), RepoError> {
        sqlx::query(
            "INSERT INTO sessions (session_id, data, user_id, updated_at) \
             VALUES ($1, $2, $3, (now() at time zone 'utc'))",
        )
        .bind(session_id)
        .bind(data)
        .bind(user_id)
        .execute(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(())
    }

    async fn delete_session(&self, session_id: &str) -> Result<(), RepoError> {
        sqlx::query("DELETE FROM sessions WHERE session_id = $1")
            .bind(session_id)
            .execute(&self.pool)
            .await
            .map_err(repo_error)?;
        Ok(())
    }

    async fn find_token_user(
        &self,
        modern_hash: &str,
        legacy_hash: Option<&str>,
    ) -> Result<TokenLookup, RepoError> {
        let sql = "SELECT t.id AS token_id, u.id, u.login, u.\"type\" AS user_type, \
                u.admin, u.status, u.language \
            FROM tokens t LEFT JOIN users u ON u.id = t.user_id AND u.\"type\" = 'User' \
            WHERE t.type = 'Token::API' \
              AND (t.value = $1 OR ($2::text IS NOT NULL AND t.value = $2)) \
              AND (t.expires_on IS NULL OR t.expires_on >= now()) \
            ORDER BY t.id LIMIT 1";
        let row = sqlx::query(sql)
            .bind(modern_hash)
            .bind(legacy_hash)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(TokenLookup::NotFound),
            Some(row) => {
                let user_id: Option<i64> = row.try_get("id").map_err(repo_error)?;
                if user_id.is_none() {
                    Ok(TokenLookup::UserRow(None))
                } else {
                    Ok(TokenLookup::UserRow(Some(user_from_row(&row)?)))
                }
            }
        }
    }
}

fn type_from_row(row: &sqlx::postgres::PgRow) -> Result<TypeView, RepoError> {
    Ok(TypeView {
        id: row.try_get("id").map_err(repo_error)?,
        name: row.try_get("name").map_err(repo_error)?,
        description: row.try_get("description").map_err(repo_error)?,
        color: row.try_get("color_hexcode").map_err(repo_error)?,
        position: row.try_get("position").map_err(repo_error)?,
        is_default: row.try_get("is_default").map_err(repo_error)?,
        is_milestone: row.try_get("is_milestone").map_err(repo_error)?,
        created_at: row.try_get("created_at_iso").map_err(repo_error)?,
        updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
    })
}

fn priority_from_row(row: &sqlx::postgres::PgRow) -> Result<PriorityView, RepoError> {
    Ok(PriorityView {
        id: row.try_get("id").map_err(repo_error)?,
        name: row.try_get("name").map_err(repo_error)?,
        position: row.try_get("position").map_err(repo_error)?,
        color: row.try_get("color_hexcode").map_err(repo_error)?,
        is_default: row.try_get("is_default").map_err(repo_error)?,
        is_active: row.try_get("active").map_err(repo_error)?,
    })
}

fn status_from_row(row: &sqlx::postgres::PgRow) -> Result<StatusRecord, RepoError> {
    Ok(StatusRecord {
        id: row.try_get("id").map_err(repo_error)?,
        name: row.try_get("name").map_err(repo_error)?,
        category: row.try_get("category").map_err(repo_error)?,
        is_default: row.try_get("is_default").map_err(repo_error)?,
        position: row.try_get("position").map_err(repo_error)?,
        default_done_ratio: row.try_get("default_done_ratio").map_err(repo_error)?,
        color_hexcode: row.try_get("color_hexcode").map_err(repo_error)?,
        is_readonly: row.try_get("is_readonly").map_err(repo_error)?,
        excluded_from_totals: row.try_get("excluded_from_totals").map_err(repo_error)?,
    })
}

const STATUS_SELECT: &str = "SELECT s.id, s.name, s.category, s.is_default, s.position, \
    s.default_done_ratio, c.hexcode AS color_hexcode, s.is_readonly, s.excluded_from_totals \
    FROM statuses s LEFT JOIN colors c ON c.id = s.color_id";

#[async_trait]
impl StatusRepository for PgStatusRepository {
    async fn anonymous_user(&self) -> Result<Option<UserRecord>, RepoError> {
        fetch_user(
            &self.pool,
            "SELECT id, login, \"type\" AS user_type, admin, status, language FROM users \
             WHERE \"type\" = 'AnonymousUser' ORDER BY id LIMIT 1",
            None,
        )
        .await
    }

    async fn find_user_by_login(&self, login: &str) -> Result<Option<UserRecord>, RepoError> {
        fetch_user(
            &self.pool,
            "SELECT id, login, \"type\" AS user_type, admin, status, language FROM users \
             WHERE login = $1 AND \"type\" = 'User' AND status <> 5 ORDER BY id LIMIT 1",
            Some(login),
        )
        .await
    }

    async fn user_has_view_work_packages_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError> {
        if !user.authorizable() {
            return Ok(false);
        }
        let sql = if user.active_admin() {
            "SELECT EXISTS ( \
                SELECT 1 FROM projects p \
                JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                WHERE p.active = true \
             )"
        } else if user.is_anonymous() {
            "SELECT EXISTS ( \
                SELECT 1 FROM projects p \
                JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                JOIN roles r ON r.builtin = 2 \
                JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_packages' \
                WHERE p.active = true AND p.public = true \
             )"
        } else {
            "SELECT EXISTS ( \
                SELECT 1 FROM projects p \
                JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                WHERE p.active = true AND ( \
                    EXISTS ( \
                        SELECT 1 FROM members m \
                        JOIN member_roles mr ON mr.member_id = m.id \
                        JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_work_packages' \
                        WHERE m.user_id = $1 AND m.project_id = p.id \
                          AND m.entity_type IS NULL AND m.entity_id IS NULL \
                    ) \
                    OR ( \
                        p.public = true \
                        AND NOT EXISTS ( \
                            SELECT 1 FROM members m2 \
                            WHERE m2.user_id = $1 AND m2.project_id = p.id \
                              AND m2.entity_type IS NULL AND m2.entity_id IS NULL \
                        ) \
                        AND EXISTS ( \
                            SELECT 1 FROM roles r \
                            JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_packages' \
                            WHERE r.builtin = 1 \
                        ) \
                    ) \
                ) \
             )"
        };
        let mut query = sqlx::query_scalar::<_, bool>(sql);
        if !user.active_admin() && !user.is_anonymous() {
            query = query.bind(user.id);
        }
        query.fetch_one(&self.pool).await.map_err(repo_error)
    }

    async fn user_has_view_work_package(&self, user: &UserRecord) -> Result<bool, RepoError> {
        if !user.authorizable() {
            return Ok(false);
        }
        // UserPermissibleService#allowed_in_any_project_scoped_entity?:
        // allowed_in_any_project? || entity_class.allowed_to(user, permissions).exists?
        if self
            .user_has_view_work_packages_in_any_project(user)
            .await?
        {
            return Ok(true);
        }
        let sql = if user.active_admin() {
            "SELECT EXISTS ( \
                SELECT 1 FROM work_packages wp \
                JOIN projects p ON p.id = wp.project_id AND p.active = true \
                JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
             )"
        } else if user.is_anonymous() {
            "SELECT EXISTS ( \
                SELECT 1 FROM work_packages wp WHERE wp.project_id IN ( \
                    SELECT p.id FROM projects p \
                    JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                    JOIN roles r ON r.builtin = 2 \
                    JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_packages' \
                    WHERE p.active = true AND p.public = true \
                ) \
             )"
        } else {
            "SELECT EXISTS ( \
                SELECT 1 FROM work_packages wp WHERE \
                    wp.project_id IN ( \
                        SELECT m.project_id FROM members m \
                        JOIN projects p ON p.id = m.project_id AND p.active = true \
                        JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                        JOIN member_roles mr ON mr.member_id = m.id \
                        JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_work_packages' \
                        WHERE m.user_id = $1 AND m.entity_type IS NULL AND m.entity_id IS NULL \
                    ) \
                    OR wp.id IN ( \
                        SELECT m.entity_id FROM members m \
                        JOIN projects p ON p.id = m.project_id AND p.active = true \
                        JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                        JOIN member_roles mr ON mr.member_id = m.id \
                        JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission = 'view_work_packages' \
                        WHERE m.user_id = $1 AND m.entity_type = 'WorkPackage' AND m.entity_id IS NOT NULL \
                    ) \
                    OR wp.project_id IN ( \
                        SELECT p.id FROM projects p \
                        JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' \
                        WHERE p.active = true AND p.public = true \
                        AND NOT EXISTS ( \
                            SELECT 1 FROM members m2 \
                            WHERE m2.user_id = $1 AND m2.project_id = p.id \
                              AND m2.entity_type IS NULL AND m2.entity_id IS NULL \
                        ) \
                        AND EXISTS ( \
                            SELECT 1 FROM roles r \
                            JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_work_packages' \
                            WHERE r.builtin = 1 \
                        ) \
                    ) \
             )"
        };
        let mut query = sqlx::query_scalar::<_, bool>(sql);
        if !user.active_admin() && !user.is_anonymous() {
            query = query.bind(user.id);
        }
        query.fetch_one(&self.pool).await.map_err(repo_error)
    }

    async fn list_statuses(&self) -> Result<Vec<StatusRecord>, RepoError> {
        let sql = format!("{STATUS_SELECT} ORDER BY s.position ASC NULLS LAST");
        let rows = sqlx::query(&sql)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter().map(status_from_row).collect()
    }

    async fn find_status(&self, id: i64) -> Result<Option<StatusRecord>, RepoError> {
        let sql = format!("{STATUS_SELECT} WHERE s.id = $1");
        let row = sqlx::query(&sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(status_from_row).transpose()
    }

    async fn instance_settings(&self) -> Result<InstanceSettings, RepoError> {
        let rows = sqlx::query(
            "SELECT name, value FROM settings WHERE name IN ('app_title', 'user_format')",
        )
        .fetch_all(&self.pool)
        .await
        .map_err(repo_error)?;
        let mut map = std::collections::HashMap::new();
        for row in rows {
            let name: String = row.try_get("name").map_err(repo_error)?;
            let value: Option<String> = row.try_get("value").map_err(repo_error)?;
            if let Some(value) = value {
                map.insert(name, unquote_setting(&value));
            }
        }
        let app_title = map
            .get("app_title")
            .filter(|value| !value.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| "OpenProject".to_string());
        let user_format = map
            .get("user_format")
            .filter(|value| !value.trim().is_empty())
            .cloned()
            .unwrap_or_else(|| "firstname_lastname".to_string());
        Ok(InstanceSettings {
            app_title,
            user_format,
        })
    }

    async fn user_profile(&self, id: i64) -> Result<Option<UserProfile>, RepoError> {
        let sql = "SELECT id, login, admin, status, language, firstname, lastname, mail, identity_url, to_char(created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM users WHERE id = $1 AND \"type\" = 'User' AND status <> 5 LIMIT 1";
        let row = sqlx::query(sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(UserProfile {
                id: row.try_get("id").map_err(repo_error)?,
                login: row.try_get("login").map_err(repo_error)?,
                admin: row.try_get("admin").map_err(repo_error)?,
                status: row.try_get("status").map_err(repo_error)?,
                language: row.try_get("language").map_err(repo_error)?,
                firstname: row.try_get("firstname").map_err(repo_error)?,
                lastname: row.try_get("lastname").map_err(repo_error)?,
                mail: row.try_get("mail").map_err(repo_error)?,
                identity_url: row.try_get("identity_url").map_err(repo_error)?,
                created_at: row.try_get("created_at_iso").map_err(repo_error)?,
                updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
            })),
        }
    }

    async fn visible_user_profile(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<UserProfile>, RepoError> {
        let sql = "SELECT u.id, u.login, u.admin, u.status, u.language, u.firstname, u.lastname, u.mail, u.identity_url, to_char(u.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(u.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM users u WHERE u.id = $2 AND u.\"type\" = 'User' AND u.status <> 5 AND ($3::boolean OR u.id = $1 OR EXISTS (SELECT 1 FROM members m JOIN projects p ON p.id = m.project_id AND p.active = true WHERE m.user_id = u.id AND (p.public = true OR EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id))) OR EXISTS (SELECT 1 FROM group_users g1 JOIN group_users g2 ON g2.group_id = g1.group_id WHERE g1.user_id = $1 AND g2.user_id = u.id)) LIMIT 1";
        let row = sqlx::query(sql)
            .bind(viewer.id)
            .bind(id)
            .bind(viewer.active_admin())
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(UserProfile {
                id: row.try_get("id").map_err(repo_error)?,
                login: row.try_get("login").map_err(repo_error)?,
                admin: row.try_get("admin").map_err(repo_error)?,
                status: row.try_get("status").map_err(repo_error)?,
                language: row.try_get("language").map_err(repo_error)?,
                firstname: row.try_get("firstname").map_err(repo_error)?,
                lastname: row.try_get("lastname").map_err(repo_error)?,
                mail: row.try_get("mail").map_err(repo_error)?,
                identity_url: row.try_get("identity_url").map_err(repo_error)?,
                created_at: row.try_get("created_at_iso").map_err(repo_error)?,
                updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
            })),
        }
    }

    async fn user_can_view_members_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError> {
        if !user.authorizable() {
            return Ok(false);
        }
        if user.active_admin() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects WHERE active = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        if user.is_anonymous() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN roles r ON r.builtin = 2 JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ('view_members', 'manage_members') WHERE p.active = true AND p.public = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM projects p WHERE p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission IN ('view_members', 'manage_members') WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ('view_members', 'manage_members') WHERE r.builtin = 1))))",
        )
        .bind(user.id)
        .fetch_one(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(exists)
    }

    async fn user_has_types_permission_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError> {
        if !user.authorizable() {
            return Ok(false);
        }
        if user.active_admin() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' WHERE p.active = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        if user.is_anonymous() {
            let exists = sqlx::query_scalar::<_, bool>(
                "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' JOIN roles r ON r.builtin = 2 JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ('view_work_packages', 'manage_types') WHERE p.active = true AND p.public = true)",
            )
            .fetch_one(&self.pool)
            .await
            .map_err(repo_error)?;
            return Ok(exists);
        }
        let exists = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS (SELECT 1 FROM projects p JOIN enabled_modules em ON em.project_id = p.id AND em.name = 'work_package_tracking' WHERE p.active = true AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id JOIN role_permissions rp ON rp.role_id = mr.role_id AND rp.permission IN ('view_work_packages', 'manage_types') WHERE m.user_id = $1 AND m.project_id = p.id AND m.entity_type IS NULL AND m.entity_id IS NULL) OR (p.public = true AND NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = p.id AND m2.entity_type IS NULL AND m2.entity_id IS NULL) AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission IN ('view_work_packages', 'manage_types') WHERE r.builtin = 1))))",
        )
        .bind(user.id)
        .fetch_one(&self.pool)
        .await
        .map_err(repo_error)?;
        Ok(exists)
    }

    async fn list_types(&self) -> Result<Vec<TypeView>, RepoError> {
        let sql = "SELECT t.id, t.name, t.description, c.hexcode AS color_hexcode, t.position, t.is_milestone, EXISTS (SELECT 1 FROM type_variants v WHERE v.type_id = t.id AND v.enabled_in_new_projects) AS is_default, to_char(t.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(t.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM types t LEFT JOIN colors c ON c.id = t.color_id ORDER BY t.position ASC";
        let rows = sqlx::query(sql)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter().map(type_from_row).collect()
    }

    async fn find_type(&self, id: i64) -> Result<Option<TypeView>, RepoError> {
        let sql = "SELECT t.id, t.name, t.description, c.hexcode AS color_hexcode, t.position, t.is_milestone, EXISTS (SELECT 1 FROM type_variants v WHERE v.type_id = t.id AND v.enabled_in_new_projects) AS is_default, to_char(t.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(t.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso FROM types t LEFT JOIN colors c ON c.id = t.color_id WHERE t.id = $1 LIMIT 1";
        let row = sqlx::query(sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(type_from_row).transpose()
    }

    async fn list_priorities(&self) -> Result<Vec<PriorityView>, RepoError> {
        let sql = "SELECT e.id, e.name, e.position, c.hexcode AS color_hexcode, e.is_default, e.active FROM enumerations e LEFT JOIN colors c ON c.id = e.color_id WHERE e.type = 'IssuePriority' ORDER BY e.position ASC";
        let rows = sqlx::query(sql)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        rows.iter().map(priority_from_row).collect()
    }

    async fn find_priority(&self, id: i64) -> Result<Option<PriorityView>, RepoError> {
        let sql = "SELECT e.id, e.name, e.position, c.hexcode AS color_hexcode, e.is_default, e.active FROM enumerations e LEFT JOIN colors c ON c.id = e.color_id WHERE e.type = 'IssuePriority' AND e.id = $1 LIMIT 1";
        let row = sqlx::query(sql)
            .bind(id)
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        row.as_ref().map(priority_from_row).transpose()
    }

    async fn visible_project_detail_record(
        &self,
        viewer: &UserRecord,
        key: &str,
    ) -> Result<Option<ProjectRecord>, RepoError> {
        let sql = "SELECT p.id, p.identifier, p.name, p.active, p.public, p.description, p.status_explanation, p.status_code, p.parent_id, to_char(p.created_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS created_at_iso, to_char(p.updated_at AT TIME ZONE 'UTC', 'YYYY-MM-DD\"T\"HH24:MI:SS.MS\"Z\"') AS updated_at_iso, EXISTS (SELECT 1 FROM favorites f WHERE f.user_id = $1 AND f.favorited_type = 'Project' AND f.favorited_id = p.id) AS favorited FROM projects p WHERE (p.id::text = $2 OR lower(p.identifier) = lower($2)) AND ($3::boolean OR ($4::boolean AND p.active = true AND p.public = true AND EXISTS (SELECT 1 FROM roles r JOIN role_permissions rp ON rp.role_id = r.id AND rp.permission = 'view_project' WHERE r.builtin = 2)) OR (NOT $4::boolean AND p.active = true AND (p.public = true OR EXISTS (SELECT 1 FROM members m WHERE m.user_id = $1 AND m.project_id = p.id)))) LIMIT 1";
        let row = sqlx::query(sql)
            .bind(viewer.id)
            .bind(key)
            .bind(viewer.active_admin())
            .bind(viewer.is_anonymous())
            .fetch_optional(&self.pool)
            .await
            .map_err(repo_error)?;
        match row {
            None => Ok(None),
            Some(row) => Ok(Some(ProjectRecord {
                id: row.try_get("id").map_err(repo_error)?,
                identifier: row.try_get("identifier").map_err(repo_error)?,
                name: row.try_get("name").map_err(repo_error)?,
                active: row.try_get("active").map_err(repo_error)?,
                public: row.try_get("public").map_err(repo_error)?,
                description: row.try_get("description").map_err(repo_error)?,
                status_explanation: row.try_get("status_explanation").map_err(repo_error)?,
                status_code: row.try_get("status_code").map_err(repo_error)?,
                parent_id: row.try_get("parent_id").map_err(repo_error)?,
                created_at: row.try_get("created_at_iso").map_err(repo_error)?,
                updated_at: row.try_get("updated_at_iso").map_err(repo_error)?,
                favorited: row.try_get("favorited").map_err(repo_error)?,
            })),
        }
    }

    async fn project_permissions(
        &self,
        viewer: &UserRecord,
        project_id: i64,
    ) -> Result<Vec<String>, RepoError> {
        if !viewer.authorizable() {
            return Ok(Vec::new());
        }
        let meta = sqlx::query(
            "SELECT active, public, EXISTS (SELECT 1 FROM enabled_modules em WHERE em.project_id = p.id AND em.name = 'work_package_tracking') AS has_wp_module FROM projects p WHERE p.id = $1 LIMIT 1",
        )
        .bind(project_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(repo_error)?;
        let Some(meta) = meta else {
            return Ok(Vec::new());
        };
        let active: bool = meta.try_get("active").map_err(repo_error)?;
        let public: bool = meta.try_get("public").map_err(repo_error)?;
        let has_wp_module: bool = meta.try_get("has_wp_module").map_err(repo_error)?;
        if !active {
            return Ok(Vec::new());
        }
        let all_permissions = [
            "view_project",
            "view_work_packages",
            "add_work_packages",
            "view_file_links",
            "manage_versions",
            "view_members",
            "manage_types",
            "edit_project",
        ];
        if viewer.active_admin() {
            return Ok(all_permissions
                .iter()
                .filter(|permission| {
                    !matches!(**permission, "view_work_packages" | "add_work_packages")
                        || has_wp_module
                })
                .map(|permission| permission.to_string())
                .collect());
        }
        let builtin = if viewer.is_anonymous() { 2 } else { 1 };
        let sql = "SELECT DISTINCT rp.permission FROM role_permissions rp WHERE rp.permission IN ('view_project', 'view_work_packages', 'add_work_packages', 'view_file_links', 'manage_versions', 'view_members', 'manage_types', 'edit_project') AND (rp.permission NOT IN ('view_work_packages', 'add_work_packages') OR $5::boolean) AND (EXISTS (SELECT 1 FROM members m JOIN member_roles mr ON mr.member_id = m.id WHERE m.user_id = $1 AND m.project_id = $2 AND m.entity_type IS NULL AND m.entity_id IS NULL AND mr.role_id = rp.role_id) OR ($3::boolean AND EXISTS (SELECT 1 FROM roles r WHERE r.builtin = $4 AND r.id = rp.role_id) AND ($4 = 2 OR NOT EXISTS (SELECT 1 FROM members m2 WHERE m2.user_id = $1 AND m2.project_id = $2 AND m2.entity_type IS NULL AND m2.entity_id IS NULL))))";
        let rows = sqlx::query(sql)
            .bind(viewer.id)
            .bind(project_id)
            .bind(public)
            .bind(builtin)
            .bind(has_wp_module)
            .fetch_all(&self.pool)
            .await
            .map_err(repo_error)?;
        rows.into_iter()
            .map(|row| row.try_get::<String, _>("permission").map_err(repo_error))
            .collect()
    }
}
