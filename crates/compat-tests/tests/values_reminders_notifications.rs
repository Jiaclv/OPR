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
async fn t04_value_schemas_and_reminders() {
    let router = router().await;
    for name in [
        "val_start_admin",
        "val_due_admin",
        "val_date_admin",
        "val_note_admin",
        "val_start_member",
        "val_due_outsider",
        "val_foo_admin",
        "val_upper_admin",
        "val_underscore_admin",
        "val_anonymous",
        "val_invalid_token",
        "val_session_member",
        "val_session_expired",
        "rem_admin",
        "rem_member",
        "rem_share",
        "rem_outsider",
        "rem_page_params",
        "rem_filters",
        "rem_anonymous",
        "rem_invalid_token",
        "rem_session_member",
        "rem_session_expired",
    ] {
        assert_case(&router, "values_reminders_notifications_run1", name).await;
    }
}

#[tokio::test]
async fn t04_notifications_and_recording_consistency() {
    let router = router().await;
    for name in [
        "notif_admin",
        "notif_member",
        "notif_share",
        "notif_outsider",
        "notif_page",
        "notif_ps_neg",
        "notif_ps_0",
        "notif_ps_abc",
        "notif_offset_0",
        "notif_offset_abc",
        "notif_filters_empty",
        "notif_filters_badjson",
        "notif_filters_emptyval",
        "notif_filters_unknown",
        "notif_sort_id",
        "notif_sort_read",
        "notif_sort_empty",
        "notif_sort_bad",
        "notif_sort_foo",
        "notif_sort_baddir",
        "notif_anonymous",
        "notif_invalid_token",
        "notif_session_member",
        "notif_session_expired",
        "notif_detail_admin",
        "notif_detail_member",
        "notif_detail_abc",
        "notif_detail_anonymous",
        "notif_detail_invalid_token",
        "notif_detail_session_member",
        "notif_detail_session_expired",
    ] {
        assert_case(&router, "values_reminders_notifications_run1", name).await;
    }

    let run1 = load_all_cases("values_reminders_notifications_run1");
    let run2 = load_all_cases("values_reminders_notifications_run2");
    assert_eq!(run1.len(), 54);
    assert_eq!(run1.len(), run2.len());
    for (a, b) in run1.iter().zip(run2.iter()) {
        assert_eq!(a.case, b.case);
        assert_eq!(a.status, b.status);
        assert_eq!(a.raw_body, b.raw_body);
    }
}
