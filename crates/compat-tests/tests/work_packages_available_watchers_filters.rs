#![allow(unused_imports)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::body::{to_bytes, Body};
use axum::http::Request;
use axum::Router;
use compat_tests::assert_case_strict as assert_case;
use compat_tests::*;
use oprs_application::{AuthService, StatusService};
use oprs_domain::Entitlements;
use oprs_store::PgStatusRepository;
use oprs_web::{build_router, AppState, WebConfig};
use serde::Deserialize;
use sqlx::postgres::PgPoolOptions;
use tower::ServiceExt;

#[tokio::test]
async fn t04_work_packages_available_watchers_filters_cases() {
    let router = router().await;
    let names = manifest_case_names("work_packages_available_watchers_filters_run1");
    assert_eq!(names.len(), 109);
    for name in &names {
        assert_case(
            &router,
            "work_packages_available_watchers_filters_run1",
            name,
        )
        .await;
    }
}

#[tokio::test]
async fn t04_work_packages_available_watchers_filters_recording_consistency() {
    let run1 = load_all_cases("work_packages_available_watchers_filters_run1");
    let run2 = load_all_cases("work_packages_available_watchers_filters_run2");
    assert_eq!(run1.len(), 109);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.headers, b.headers);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
