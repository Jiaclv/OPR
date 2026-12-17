#!/bin/sh
set -e
log=/work/evidence/T04/cargo-verification.txt
{
  echo "## cargo fmt --check"
  cargo fmt --all -- --check
  echo "## cargo clippy"
  cargo clippy --workspace --all-targets --locked -- -D warnings
  echo "## statuses test discovery"
  cargo test --locked -p compat-tests --test statuses -- --list
  echo "## auth test discovery"
  cargo test --locked -p compat-tests --test auth -- --list
  echo "## login test discovery"
  cargo test --locked -p compat-tests --test login -- --list
  echo "## root_me test discovery"
  cargo test --locked -p compat-tests --test root_me -- --list
  echo "## types_priorities test discovery"
  cargo test --locked -p compat-tests --test types_priorities -- --list
  echo "## user_detail test discovery"
  cargo test --locked -p compat-tests --test user_detail -- --list
  echo "## project_detail test discovery"
  cargo test --locked -p compat-tests --test project_detail -- --list
  echo "## misc_reads test discovery"
  cargo test --locked -p compat-tests --test misc_reads -- --list
  echo "## lists test discovery"
  cargo test --locked -p compat-tests --test lists -- --list
  echo "## roles test discovery"
  cargo test --locked -p compat-tests --test roles -- --list
  echo "## cat_versions test discovery"
  cargo test --locked -p compat-tests --test cat_versions -- --list
  echo "## wiki_news test discovery"
  cargo test --locked -p compat-tests --test wiki_news -- --list
  echo "## memberships test discovery"
  cargo test --locked -p compat-tests --test memberships -- --list
  echo "## phases test discovery"
  cargo test --locked -p compat-tests --test phases -- --list
  echo "## oauth_help test discovery"
  cargo test --locked -p compat-tests --test oauth_help -- --list
  echo "## relations test discovery"
  cargo test --locked -p compat-tests --test relations -- --list
  echo "## relations_detail test discovery"
  cargo test --locked -p compat-tests --test relations_detail -- --list
  echo "## labels test discovery"
  cargo test --locked -p compat-tests --test labels -- --list
  echo "## principals_string_objects test discovery"
  cargo test --locked -p compat-tests --test principals_string_objects -- --list
  echo "## work_packages test discovery"
  cargo test --locked -p compat-tests --test work_packages -- --list
  echo "## groups_placeholder test discovery"
  cargo test --locked -p compat-tests --test groups_placeholder -- --list
  echo "## work_packages_access test discovery"
  cargo test --locked -p compat-tests --test work_packages_access -- --list
  echo "## work_packages_subresources test discovery"
  cargo test --locked -p compat-tests --test work_packages_subresources -- --list
  echo "## work_packages_attachments test discovery"
  cargo test --locked -p compat-tests --test work_packages_attachments -- --list
  echo "## work_packages_available_watchers test discovery"
  cargo test --locked -p compat-tests --test work_packages_available_watchers -- --list
  echo "## work_packages_activities test discovery"
  cargo test --locked -p compat-tests --test work_packages_activities -- --list
  echo "## activity_detail test discovery"
  cargo test --locked -p compat-tests --test activity_detail -- --list
  echo "## available_assignees test discovery"
  cargo test --locked -p compat-tests --test available_assignees -- --list
  echo "## user_preferences test discovery"
  cargo test --locked -p compat-tests --test user_preferences -- --list
  echo "## project_available_assignees test discovery"
  cargo test --locked -p compat-tests --test project_available_assignees -- --list
  echo "## activity_subresources test discovery"
  cargo test --locked -p compat-tests --test activity_subresources -- --list
  echo "## time_entries test discovery"
  cargo test --locked -p compat-tests --test time_entries -- --list
  echo "## query_available_projects test discovery"
  cargo test --locked -p compat-tests --test query_available_projects -- --list
  echo "## time_entries_activity test discovery"
cargo test --locked -p compat-tests --test time_entries_activity -- --list
echo "## time_entries_available_projects test discovery"
cargo test --locked -p compat-tests --test time_entries_available_projects -- --list
echo "## memberships_available_projects test discovery"
cargo test --locked -p compat-tests --test memberships_available_projects -- --list
echo "## versions_available_projects test discovery"
cargo test --locked -p compat-tests --test versions_available_projects -- --list
echo "## work_packages_available_projects test discovery"
cargo test --locked -p compat-tests --test work_packages_available_projects -- --list
echo "## work_package_available_projects test discovery"
cargo test --locked -p compat-tests --test work_package_available_projects -- --list
echo "## work_packages_revisions test discovery"
cargo test --locked -p compat-tests --test work_packages_revisions -- --list
echo "## time_entries_detail test discovery"
cargo test --locked -p compat-tests --test time_entries_detail -- --list
echo "## projects_available_parent_projects test discovery"
cargo test --locked -p compat-tests --test projects_available_parent_projects -- --list
echo "## project_configuration test discovery"
cargo test --locked -p compat-tests --test project_configuration -- --list
echo "## project_types test discovery"
cargo test --locked -p compat-tests --test project_types -- --list
echo "## project_categories test discovery"
cargo test --locked -p compat-tests --test project_categories -- --list
echo "## project_versions test discovery"
cargo test --locked -p compat-tests --test project_versions -- --list
echo "## days_week test discovery"
cargo test --locked -p compat-tests --test days_week -- --list
echo "## days_non_working test discovery"
cargo test --locked -p compat-tests --test days_non_working -- --list
echo "## views_list test discovery"
cargo test --locked -p compat-tests --test views_list -- --list
echo "## wiki_page_attachments test discovery"
cargo test --locked -p compat-tests --test wiki_page_attachments -- --list
echo "## work_package_reminders test discovery"
cargo test --locked -p compat-tests --test work_package_reminders -- --list
echo "## shares_list test discovery"
cargo test --locked -p compat-tests --test shares_list -- --list
echo "## query_columns test discovery"
cargo test --locked -p compat-tests --test query_columns -- --list
echo "## query_group_bys test discovery"
cargo test --locked -p compat-tests --test query_group_bys -- --list
echo "## query_operators test discovery"
cargo test --locked -p compat-tests --test query_operators -- --list
echo "## query_sort_bys test discovery"
cargo test --locked -p compat-tests --test query_sort_bys -- --list
echo "## query_filters test discovery"
cargo test --locked -p compat-tests --test query_filters -- --list
echo "## query_filter_schemas test discovery"
cargo test --locked -p compat-tests --test query_filter_schemas -- --list
echo "## help_text_attachments test discovery"
cargo test --locked -p compat-tests --test help_text_attachments -- --list
echo "## time_entry_schema test discovery"
cargo test --locked -p compat-tests --test time_entry_schema -- --list
echo "## workspace_detail test discovery"
cargo test --locked -p compat-tests --test workspace_detail -- --list
echo "## working_times test discovery"
cargo test --locked -p compat-tests --test working_times -- --list
echo "## values_reminders_notifications test discovery"
cargo test --locked -p compat-tests --test values_reminders_notifications -- --list
echo "## days_range test discovery"
cargo test --locked -p compat-tests --test days_range -- --list
echo "## detail_paths test discovery"
cargo test --locked -p compat-tests --test detail_paths -- --list
echo "## static_empty_details test discovery"
cargo test --locked -p compat-tests --test static_empty_details -- --list
echo "## query_detail test discovery"
cargo test --locked -p compat-tests --test query_detail -- --list
echo "## ai_hierarchy_details test discovery"
cargo test --locked -p compat-tests --test ai_hierarchy_details -- --list
echo "## share_detail test discovery"
cargo test --locked -p compat-tests --test share_detail -- --list
echo "## view_detail test discovery"
cargo test --locked -p compat-tests --test view_detail -- --list
echo "## actions test discovery"
cargo test --locked -p compat-tests --test actions -- --list
echo "## meetings test discovery"
cargo test --locked -p compat-tests --test meetings -- --list
echo "## cargo test workspace"
  cargo test --workspace --locked
} > "$log" 2>&1
echo "verify_t04_ok"
