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
async fn t04_types_list_and_detail_permissions_and_errors() {
    let router = router().await;
    for name in [
        "types_list_member_bearer",
        "types_list_admin_bearer",
        "types_list_share_bearer",
        "types_list_outsider_bearer",
        "types_list_anonymous",
        "types_list_invalid_bearer",
        "types_detail_member_1",
        "types_detail_member_2",
        "types_detail_member_missing",
        "types_detail_member_invalid",
        "types_detail_share_1",
        "types_detail_outsider_1",
        "types_list_session_member",
        "types_list_session_expired",
    ] {
        assert_case(&router, "types_priorities_run1", name).await;
    }
}

#[tokio::test]
async fn t04_priorities_list_and_detail_permissions_and_errors() {
    let router = router().await;
    for name in [
        "priorities_list_member_bearer",
        "priorities_list_admin_bearer",
        "priorities_list_share_bearer",
        "priorities_list_outsider_bearer",
        "priorities_list_anonymous",
        "priorities_detail_member_7",
        "priorities_detail_member_missing",
        "priorities_detail_member_invalid",
        "priorities_detail_share_7",
        "priorities_detail_outsider_7",
        "priorities_list_session_member",
        "priorities_list_session_expired",
    ] {
        assert_case(&router, "types_priorities_run1", name).await;
    }

    let run1 = load_all_cases("types_priorities_run1");
    let run2 = load_all_cases("types_priorities_run2");
    assert_eq!(run1.len(), 26);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
