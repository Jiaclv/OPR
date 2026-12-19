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
async fn t04_users_collection_pagination_filters_and_errors() {
    let router = router().await;
    for name in [
        "users_list_admin_default",
        "users_list_admin_page2_size5",
        "users_list_admin_offset0_size3",
        "users_list_admin_offset_abc",
        "users_list_admin_size0",
        "users_list_admin_size_neg1",
        "users_list_admin_size_abc",
        "users_list_admin_filters_empty",
        "users_list_admin_filter_status_eq",
        "users_list_admin_filter_status_not",
        "users_list_admin_filter_login_contains",
        "users_list_admin_filter_login_eq",
        "users_list_admin_filter_login_bad_op",
        "users_list_admin_filters_malformed",
        "users_list_admin_filters_unknown",
        "users_list_admin_sort_id_asc",
        "users_list_admin_sort_malformed",
        "users_list_admin_sort_unknown",
        "users_list_member_forbidden",
        "users_list_outsider_forbidden",
        "users_list_share_forbidden",
        "users_list_anonymous",
        "users_list_invalid_token",
        "users_list_session_member",
        "users_list_session_expired",
    ] {
        assert_case(&router, "lists_run1", name).await;
    }
}

#[tokio::test]
async fn t04_projects_collection_pagination_filters_and_errors() {
    let router = router().await;
    for name in [
        "projects_list_admin_default",
        "projects_list_member_default",
        "projects_list_share_default",
        "projects_list_outsider_default",
        "projects_list_admin_page2_size1",
        "projects_list_member_page2_size1",
        "projects_list_admin_filter_active",
        "projects_list_admin_filter_inactive",
        "projects_list_admin_filter_active_invalid",
        "projects_list_admin_filter_name_contains",
        "projects_list_admin_filter_name_equal",
        "projects_list_admin_filters_malformed",
        "projects_list_admin_filters_unknown",
        "projects_list_admin_sort_id_asc",
        "projects_list_admin_sort_malformed",
        "projects_list_admin_sort_unknown",
        "projects_list_anonymous",
        "projects_list_invalid_token",
        "projects_list_session_member",
        "projects_list_session_expired",
    ] {
        assert_case(&router, "lists_run1", name).await;
    }

    let run1 = load_all_cases("lists_run1");
    let run2 = load_all_cases("lists_run2");
    assert_eq!(run1.len(), 45);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
