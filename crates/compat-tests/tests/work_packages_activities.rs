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
async fn t04_work_package_activities_details_and_links() {
    let router = router().await;
    for name in [
        "act_admin_1",
        "act_admin_2",
        "act_admin_9",
        "act_admin_11",
        "act_admin_12",
        "act_admin_14",
        "act_admin_38",
        "act_member_38",
        "act_share_38",
        "act_session_member_38",
    ] {
        assert_case(&router, "work_packages_activities_run1", name).await;
    }
}

#[tokio::test]
async fn t04_work_package_activities_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "act_member_9",
        "act_outsider_38",
        "act_anonymous_38",
        "act_invalid_9",
        "act_session_expired_38",
        "act_admin_999",
        "act_admin_abc",
    ] {
        assert_case(&router, "work_packages_activities_run1", name).await;
    }

    let run1 = load_all_cases("work_packages_activities_run1");
    let run2 = load_all_cases("work_packages_activities_run2");
    assert_eq!(run1.len(), 17);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
