#![allow(unused_imports)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::Request;
use axum::Router;
use compat_tests::*;
use oprs_application::{AuthService, StatusService};
use oprs_domain::Entitlements;
use oprs_store::PgStatusRepository;
use oprs_web::{build_router, AppState, WebConfig};
use serde::Deserialize;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

#[tokio::test]
async fn t04_category_detail_permissions_and_errors() {
    let router = router().await;
    for name in [
        "category_admin_1",
        "category_admin_2",
        "category_member_1",
        "category_member_2",
        "category_share_1",
        "category_outsider_1",
        "category_admin_999",
        "category_admin_abc",
        "category_anonymous_1",
        "category_invalid_1",
        "category_session_member_1",
        "category_session_expired_1",
    ] {
        assert_case(&router, "cat_versions_run1", name).await;
    }
}

#[tokio::test]
async fn t04_versions_collection_filters_sort_and_errors() {
    let router = router().await;
    for name in [
        "versions_admin_default",
        "versions_admin_filters_empty",
        "versions_admin_offset_ignored",
        "versions_admin_filter_status_open",
        "versions_admin_filter_status_not_open",
        "versions_admin_filter_name_contains",
        "versions_admin_filter_name_eq",
        "versions_admin_filter_sharing_none",
        "versions_admin_sort_id_asc",
        "versions_admin_filter_unknown",
        "versions_admin_filters_malformed",
        "versions_admin_sort_malformed",
        "versions_admin_sort_unknown",
        "versions_member_default",
        "versions_share_default",
        "versions_outsider_default",
        "versions_anonymous",
        "versions_invalid_token",
        "versions_session_member",
        "versions_session_expired",
    ] {
        assert_case(&router, "cat_versions_run1", name).await;
    }
}

#[tokio::test]
async fn t04_version_detail_embedded_project_and_errors() {
    let router = router().await;
    for name in [
        "version_admin_1",
        "version_admin_3",
        "version_admin_999",
        "version_admin_abc",
        "version_member_1",
        "version_share_1",
        "version_outsider_1",
        "version_anonymous_1",
        "version_invalid_token_1",
        "version_session_member_1",
        "version_session_expired_1",
    ] {
        assert_case(&router, "cat_versions_run1", name).await;
    }

    let run1 = load_all_cases("cat_versions_run1");
    let run2 = load_all_cases("cat_versions_run2");
    assert_eq!(run1.len(), 43);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
