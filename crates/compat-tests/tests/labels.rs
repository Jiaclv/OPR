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
async fn t04_labels_collection_pagination_errors_and_roles() {
    let router = router().await;
    for name in [
        "labels_admin_default",
        "labels_member_default",
        "labels_share_default",
        "labels_outsider_forbidden",
        "labels_anonymous",
        "labels_invalid",
        "labels_filters_empty",
        "labels_page2_size2",
        "labels_filter_unknown",
        "labels_filters_malformed",
        "labels_sort_id_asc",
        "labels_sort_unknown",
        "labels_sort_malformed",
        "labels_session_member",
        "labels_session_expired",
    ] {
        assert_case(&router, "labels_run1", name).await;
    }
}

#[tokio::test]
async fn t04_label_detail_roles_and_errors() {
    let router = router().await;
    for name in [
        "labels_admin_1",
        "labels_member_1",
        "labels_share_1",
        "labels_outsider_1",
        "labels_anonymous_1",
        "labels_invalid_1",
        "labels_admin_999",
        "labels_admin_abc",
        "labels_session_member_1",
        "labels_session_expired_1",
    ] {
        assert_case(&router, "labels_run1", name).await;
    }

    let run1 = load_all_cases("labels_run1");
    let run2 = load_all_cases("labels_run2");
    assert_eq!(run1.len(), 25);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
