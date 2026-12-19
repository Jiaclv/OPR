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
async fn t04_user_preferences_defaults_notifications_and_redirect() {
    let router = router().await;
    for name in [
        "pref_admin_u4",
        "pref_admin_u5",
        "pref_admin_me",
        "pref_member_self_u5",
        "pref_member_me",
        "pref_outsider_self_u7",
        "pref_session_member_me",
        "mypref_admin",
        "mypref_member",
    ] {
        assert_case(&router, "user_preferences_run1", name).await;
    }
}

#[tokio::test]
async fn t04_user_preferences_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "pref_member_other_u9",
        "pref_member_other_u4",
        "pref_admin_999",
        "pref_admin_abc",
        "pref_anonymous_u4",
        "pref_invalid_me",
        "pref_session_member_u4",
        "pref_session_expired_me",
        "mypref_anonymous",
    ] {
        assert_case(&router, "user_preferences_run1", name).await;
    }

    let run1 = load_all_cases("user_preferences_run1");
    let run2 = load_all_cases("user_preferences_run2");
    assert_eq!(run1.len(), 18);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
