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
async fn t04_work_package_relations_redirect_and_watchers_success() {
    let router = router().await;
    for name in [
        "wprel_admin_14",
        "wprel_admin_11",
        "wprel_admin_38",
        "wprel_member_38",
        "wprel_share_38",
        "wprel_session_member_38",
        "wpwatch_admin_14",
        "wpwatch_admin_38",
        "wpwatch_admin_39",
    ] {
        assert_case(&router, "work_packages_subresources_run1", name).await;
    }
}

#[tokio::test]
async fn t04_work_package_subresource_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "wprel_member_14",
        "wprel_share_14",
        "wprel_outsider_38",
        "wprel_admin_999",
        "wprel_admin_abc",
        "wprel_anonymous_14",
        "wprel_invalid_14",
        "wprel_session_expired_14",
        "wpwatch_member_38",
        "wpwatch_share_38",
        "wpwatch_outsider_38",
        "wpwatch_member_14",
        "wpwatch_admin_999",
        "wpwatch_admin_abc",
        "wpwatch_anonymous_14",
        "wpwatch_invalid_14",
        "wpwatch_session_member_38",
        "wpwatch_session_member_14",
        "wpwatch_session_expired_14",
    ] {
        assert_case(&router, "work_packages_subresources_run1", name).await;
    }

    let run1 = load_all_cases("work_packages_subresources_run1");
    let run2 = load_all_cases("work_packages_subresources_run2");
    assert_eq!(run1.len(), 28);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
