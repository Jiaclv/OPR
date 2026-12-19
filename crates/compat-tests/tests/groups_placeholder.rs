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
async fn t04_groups_collection_auth_pagination_and_errors() {
    let router = router().await;
    for name in [
        "groups_admin_default",
        "groups_member_forbidden",
        "groups_share_forbidden",
        "groups_outsider_forbidden",
        "groups_anonymous",
        "groups_invalid",
        "groups_session_member_forbidden",
        "groups_session_expired",
        "groups_page2_size5",
        "groups_filters_empty",
        "groups_filter_unknown",
        "groups_filters_malformed",
        "groups_sort_unknown",
        "groups_sort_malformed",
    ] {
        assert_case(&router, "groups_placeholder_run1", name).await;
    }
}

#[tokio::test]
async fn t04_group_detail_auth_and_missing() {
    let router = router().await;
    for name in [
        "groups_admin_detail_1",
        "groups_admin_detail_abc",
        "groups_member_detail_1",
        "groups_outsider_detail_1",
        "groups_anonymous_detail_1",
        "groups_invalid_detail_1",
        "groups_session_member_detail_1",
        "groups_session_expired_detail_1",
    ] {
        assert_case(&router, "groups_placeholder_run1", name).await;
    }
}

#[tokio::test]
async fn t04_placeholder_users_collection_and_detail() {
    let router = router().await;
    for name in [
        "ph_admin_default",
        "ph_member_default",
        "ph_share_default",
        "ph_outsider_default",
        "ph_anonymous",
        "ph_invalid",
        "ph_session_member",
        "ph_session_expired",
        "ph_page2_size5",
        "ph_filters_empty",
        "ph_filter_unknown",
        "ph_filters_malformed",
        "ph_sort_unknown",
        "ph_sort_malformed",
        "ph_admin_detail_1",
        "ph_admin_detail_abc",
        "ph_member_detail_1",
        "ph_share_detail_1",
        "ph_outsider_detail_1",
        "ph_anonymous_detail_1",
        "ph_invalid_detail_1",
        "ph_session_member_detail_1",
        "ph_session_expired_detail_1",
    ] {
        assert_case(&router, "groups_placeholder_run1", name).await;
    }

    let run1 = load_all_cases("groups_placeholder_run1");
    let run2 = load_all_cases("groups_placeholder_run2");
    assert_eq!(run1.len(), 45);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
