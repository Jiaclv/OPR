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
async fn t04_work_package_attachments_visible_collection() {
    let router = router().await;
    for name in [
        "att_admin_14",
        "att_admin_11",
        "att_admin_38",
        "att_member_38",
        "att_share_38",
        "att_session_member_38",
    ] {
        assert_case(&router, "work_packages_attachments_run1", name).await;
    }
}

#[tokio::test]
async fn t04_work_package_attachments_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "att_member_14",
        "att_share_14",
        "att_outsider_38",
        "att_admin_999",
        "att_admin_abc",
        "att_anonymous_14",
        "att_invalid_14",
        "att_session_expired_14",
    ] {
        assert_case(&router, "work_packages_attachments_run1", name).await;
    }

    let run1 = load_all_cases("work_packages_attachments_run1");
    let run2 = load_all_cases("work_packages_attachments_run2");
    assert_eq!(run1.len(), 14);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
