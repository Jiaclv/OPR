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
async fn t04_memberships_collection_pagination_filters_sort_and_errors() {
    let router = router().await;
    for name in [
        "memberships_admin_default",
        "memberships_admin_page2_size5",
        "memberships_admin_filters_empty",
        "memberships_admin_filter_project3",
        "memberships_admin_filter_project_not3",
        "memberships_admin_filter_principal4",
        "memberships_admin_filter_unknown",
        "memberships_admin_filters_malformed",
        "memberships_admin_sort_id_asc",
        "memberships_admin_sort_unknown",
        "memberships_admin_sort_malformed",
        "memberships_member_default",
        "memberships_share_default",
        "memberships_outsider_default",
        "memberships_anonymous",
        "memberships_invalid_token",
        "memberships_session_member",
        "memberships_session_expired",
    ] {
        assert_case(&router, "memberships_run1", name).await;
    }
}

#[tokio::test]
async fn t04_membership_detail_embedded_resources_and_errors() {
    let router = router().await;
    for name in [
        "membership_admin_1",
        "membership_admin_2",
        "membership_admin_5_entity",
        "membership_admin_999",
        "membership_admin_abc",
        "membership_member_1",
        "membership_share_1",
        "membership_outsider_1",
        "membership_anonymous_1",
        "membership_invalid_token_1",
        "membership_session_member_1",
        "membership_session_expired_1",
    ] {
        assert_case(&router, "memberships_run1", name).await;
    }

    let run1 = load_all_cases("memberships_run1");
    let run2 = load_all_cases("memberships_run2");
    assert_eq!(run1.len(), 30);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
