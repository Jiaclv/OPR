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
async fn t04_activity_subresource_collections() {
    let router = router().await;
    for name in [
        "actatt_admin_5",
        "actatt_admin_61",
        "actatt_member_61",
        "actatt_share_61",
        "actatt_session_member_61",
        "actemoji_admin_5",
        "actemoji_admin_61",
        "actemoji_member_61",
        "actemoji_share_61",
        "actemoji_session_member_61",
    ] {
        assert_case(&router, "activity_subresources_run1", name).await;
    }
}

#[tokio::test]
async fn t04_activity_subresource_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "actatt_admin_21",
        "actatt_member_13",
        "actatt_outsider_61",
        "actatt_admin_999",
        "actatt_admin_abc",
        "actatt_anonymous_61",
        "actatt_invalid_61",
        "actatt_session_expired_61",
        "actemoji_admin_21",
        "actemoji_member_13",
        "actemoji_outsider_61",
        "actemoji_admin_999",
        "actemoji_admin_abc",
        "actemoji_anonymous_61",
        "actemoji_invalid_61",
        "actemoji_session_expired_61",
    ] {
        assert_case(&router, "activity_subresources_run1", name).await;
    }

    let run1 = load_all_cases("activity_subresources_run1");
    let run2 = load_all_cases("activity_subresources_run2");
    assert_eq!(run1.len(), 26);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
