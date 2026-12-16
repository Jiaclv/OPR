//! Application use cases and repository ports.

use std::fmt;

use async_trait::async_trait;
use oprs_domain::{ApiError, Entitlements, StatusRecord, StatusView, UserRecord};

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
