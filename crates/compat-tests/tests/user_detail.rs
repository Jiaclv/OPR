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
async fn t04_user_detail_visibility_scope_and_conditional_fields() {
    let router = router().await;
    for name in [
        "admin_5",
        "admin_6",
        "admin_13_locked",
        "admin_15_deleted",
        "admin_999",
        "admin_abc",
        "admin_4_self",
        "member_5_self",
        "member_6",
        "member_13",
        "member_15",
        "member_999",
        "member_abc",
        "member_4_admin",
        "member_8_p2member",
        "share_5",
        "share_6_self",
        "share_13",
        "outsider_5",
        "outsider_7_self",
        "outsider_13",
        "anonymous_5",
        "invalid_5",
        "session_member_5",
        "session_expired_5",
    ] {
        assert_case(&router, "user_detail_run1", name).await;
    }

    let run1 = load_all_cases("user_detail_run1");
    let run2 = load_all_cases("user_detail_run2");
    assert_eq!(run1.len(), 25);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
