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
async fn t04_relation_detail_admin_embedded_work_packages() {
    let router = router().await;
    for name in ["rel_admin_1", "rel_admin_2", "rel_admin_8"] {
        assert_case(&router, "relations_detail_run1", name).await;
    }
}

#[tokio::test]
async fn t04_relation_detail_visibility_errors_and_recording_consistency() {
    let router = router().await;
    for name in [
        "rel_member_1",
        "rel_share_1",
        "rel_outsider_1",
        "rel_admin_999",
        "rel_admin_abc",
        "rel_anonymous_1",
        "rel_invalid_1",
        "rel_session_member_1",
        "rel_session_expired_1",
        "rel_session_member_999",
    ] {
        assert_case(&router, "relations_detail_run1", name).await;
    }

    let run1 = load_all_cases("relations_detail_run1");
    let run2 = load_all_cases("relations_detail_run2");
    assert_eq!(run1.len(), 13);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
