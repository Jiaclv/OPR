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
async fn t04_working_hours_collection_permissions_and_auth() {
    let router = router().await;
    for name in [
        "wh_admin_self_u4",
        "wh_admin_u5",
        "wh_admin_me",
        "wh_admin_login_u5",
        "wh_member_self_u5",
        "wh_member_me",
        "wh_member_login_self",
        "wh_outsider_self_u7",
        "wh_share_self_u6",
        "wh_member_other_visible_u9",
        "wh_member_other_admin_u4",
        "wh_member_missing_999",
        "wh_admin_missing_999",
        "wh_admin_invalid_abc",
        "wh_anonymous",
        "wh_invalid_token",
        "wh_session_member_self",
        "wh_session_member_me",
        "wh_session_expired",
    ] {
        assert_case(&router, "working_times_run1", name).await;
    }
}

#[tokio::test]
async fn t04_non_working_times_collection_year_and_consistency() {
    let router = router().await;
    for name in [
        "nwt_admin_self_u4",
        "nwt_admin_u5",
        "nwt_admin_me",
        "nwt_admin_login_u5",
        "nwt_member_self_u5",
        "nwt_member_me",
        "nwt_member_login_self",
        "nwt_outsider_self_u7",
        "nwt_share_self_u6",
        "nwt_member_other_visible_u9",
        "nwt_member_other_admin_u4",
        "nwt_member_missing_999",
        "nwt_admin_missing_999",
        "nwt_admin_invalid_abc",
        "nwt_anonymous",
        "nwt_invalid_token",
        "nwt_session_member_self",
        "nwt_session_member_me",
        "nwt_session_expired",
        "nwt_year_2025_admin_u5",
        "nwt_year_2024_member_self",
        "nwt_year_me_2025",
        "nwt_year_invalid",
        "nwt_year_empty",
    ] {
        assert_case(&router, "working_times_run1", name).await;
    }

    let run1 = load_all_cases("working_times_run1");
    let run2 = load_all_cases("working_times_run2");
    assert_eq!(run1.len(), 43);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
