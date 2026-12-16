//! PostgreSQL repository implementation compatible with the v18.0.2 schema.

use async_trait::async_trait;
use oprs_application::{RepoError, StatusRepository};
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
    match row {
        None => Ok(None),
        Some(row) => {
            let user_type: Option<String> = row.try_get("user_type").map_err(repo_error)?;
            Ok(Some(UserRecord {
                id: row.try_get("id").map_err(repo_error)?,
                login: row.try_get("login").map_err(repo_error)?,
                user_type,
                admin: row.try_get("admin").map_err(repo_error)?,
                status: row.try_get("status").map_err(repo_error)?,
                language: row.try_get("language").map_err(repo_error)?,
            }))
        }
    }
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
}
