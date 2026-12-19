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
async fn t04_roles_collection_filters_and_errors() {
    let router = router().await;
    for name in [
        "roles_admin_default",
        "roles_admin_offset_ignored",
        "roles_admin_filters_empty",
        "roles_admin_filter_name_contains",
        "roles_admin_filter_name_notcontains",
        "roles_admin_filter_name_eq",
        "roles_admin_filter_type_project",
        "roles_admin_filter_type_global",
        "roles_admin_filter_unit_project",
        "roles_admin_filter_unit_system",
        "roles_admin_filter_grantable_true",
        "roles_admin_filter_grantable_false",
        "roles_admin_filter_unknown",
        "roles_admin_filters_malformed",
        "roles_admin_sort_unknown",
        "roles_admin_sort_malformed",
        "roles_member_forbidden",
        "roles_outsider_forbidden",
        "roles_share_forbidden",
        "roles_anonymous",
        "roles_invalid_token",
        "roles_session_member_forbidden",
        "roles_session_expired",
    ] {
        assert_case(&router, "roles_run1", name).await;
    }
}

#[tokio::test]
async fn t04_roles_detail_and_session_errors() {
    let router = router().await;
    for name in [
        "roles_admin_detail_1",
        "roles_admin_detail_12",
        "roles_admin_detail_999",
        "roles_admin_detail_abc",
        "roles_member_detail_forbidden",
        "roles_member_detail_missing_forbidden",
        "roles_anonymous_detail",
        "roles_invalid_token_detail",
        "roles_session_expired_detail",
    ] {
        assert_case(&router, "roles_run1", name).await;
    }

    let run1 = load_all_cases("roles_run1");
    let run2 = load_all_cases("roles_run2");
    assert_eq!(run1.len(), 32);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
