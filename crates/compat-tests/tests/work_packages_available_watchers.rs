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
async fn t04_available_watchers_pages_and_ordering() {
    let router = router().await;
    for name in [
        "aw_admin_14",
        "aw_admin_11",
        "aw_admin_38",
        "aw_admin_39",
        "aw_admin_38_page2_size2",
        "aw_admin_38_size3",
        "aw_admin_38_offset_big",
    ] {
        assert_case(&router, "work_packages_available_watchers_run1", name).await;
    }
}

#[tokio::test]
async fn t04_available_watchers_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "aw_member_38",
        "aw_share_38",
        "aw_member_14",
        "aw_outsider_38",
        "aw_admin_999",
        "aw_admin_abc",
        "aw_anonymous_14",
        "aw_invalid_14",
        "aw_session_member_38",
        "aw_session_expired_14",
    ] {
        assert_case(&router, "work_packages_available_watchers_run1", name).await;
    }

    let run1 = load_all_cases("work_packages_available_watchers_run1");
    let run2 = load_all_cases("work_packages_available_watchers_run2");
    assert_eq!(run1.len(), 17);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
