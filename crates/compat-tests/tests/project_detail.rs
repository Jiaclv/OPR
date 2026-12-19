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
async fn t04_project_detail_visibility_permissions_links_and_formatted_text() {
    let router = router().await;
    for name in [
        "member_p3",
        "admin_p3",
        "share_p3",
        "outsider_p3",
        "member_p3_ident",
        "member_p2",
        "admin_p1",
        "admin_p1_ident",
        "admin_p4",
        "member_p1",
        "member_p999",
        "member_pabc",
        "anonymous_p3",
        "invalid_p3",
        "session_member_p3",
        "session_expired_p3",
    ] {
        assert_case(&router, "project_detail_run1", name).await;
    }

    let run1 = load_all_cases("project_detail_run1");
    let run2 = load_all_cases("project_detail_run2");
    assert_eq!(run1.len(), 16);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
