use compat_tests::{assert_all_cases, assert_recordings_consistent, router};

#[tokio::test]
async fn t04_actions_collection_select_cases() {
    let router = router().await;
    let checked = assert_all_cases(&router, "actions_collection_select_run1").await;
    assert_eq!(checked, 42);
}

#[tokio::test]
async fn t04_actions_collection_select_recording_consistency() {
    let count = assert_recordings_consistent(
        "actions_collection_select_run1",
        "actions_collection_select_run2",
    );
    assert_eq!(count, 42);
}
