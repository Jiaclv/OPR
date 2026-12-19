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
async fn t04_oauth_application_show_admin_only() {
    let router = router().await;
    for name in [
        "oauth_admin_1",
        "oauth_member_1",
        "oauth_share_1",
        "oauth_outsider_1",
        "oauth_anonymous_1",
        "oauth_invalid_1",
        "oauth_session_member_1",
        "oauth_session_expired_1",
        "oauth_admin_999",
        "oauth_admin_abc",
    ] {
        assert_case(&router, "oauth_help_run1", name).await;
    }
}

#[tokio::test]
async fn t04_help_texts_collection_auth_and_empty_shape() {
    let router = router().await;
    for name in [
        "help_admin_default",
        "help_member_default",
        "help_share_default",
        "help_outsider_default",
        "help_anonymous",
        "help_invalid",
        "help_session_member",
        "help_session_expired",
    ] {
        assert_case(&router, "oauth_help_run1", name).await;
    }
}

#[tokio::test]
async fn t04_help_text_detail_missing_and_errors() {
    let router = router().await;
    for name in [
        "help_admin_1",
        "help_member_1",
        "help_admin_999",
        "help_admin_abc",
        "help_anonymous_1",
        "help_invalid_1",
        "help_session_member_1",
        "help_session_expired_1",
    ] {
        assert_case(&router, "oauth_help_run1", name).await;
    }

    let run1 = load_all_cases("oauth_help_run1");
    let run2 = load_all_cases("oauth_help_run2");
    assert_eq!(run1.len(), 26);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
