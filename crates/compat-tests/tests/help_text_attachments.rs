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
async fn t04_help_text_attachments_admin_cases() {
    let router = router().await;
    for name in ["hta_admin_missing", "hta_admin_zero", "hta_admin_invalid"] {
        assert_case(&router, "help_text_attachments_run1", name).await;
    }
}

#[tokio::test]
async fn t04_help_text_attachments_roles_and_recording_consistency() {
    let router = router().await;
    for name in [
        "hta_member_missing",
        "hta_share_missing",
        "hta_outsider_missing",
        "hta_anonymous",
        "hta_invalid_token",
        "hta_session_member",
        "hta_session_expired",
    ] {
        assert_case(&router, "help_text_attachments_run1", name).await;
    }

    let run1 = load_all_cases("help_text_attachments_run1");
    let run2 = load_all_cases("help_text_attachments_run2");
    assert_eq!(run1.len(), 10);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
