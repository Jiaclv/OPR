//! Application use cases and repository ports.

mod actions_data;
mod query_metadata_data;

use std::fmt;

use async_trait::async_trait;
use base64::Engine;
use hmac::{Hmac, Mac};
use md5::Md5;
use oprs_domain::{ApiError, Entitlements, StatusRecord, StatusView, UserRecord};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoError {
    message: String,
}

impl RepoError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for RepoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "repository error: {}", self.message)
    }
}

impl std::error::Error for RepoError {}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InstanceSettings {
    pub app_title: String,
    pub user_format: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserProfile {
    pub id: i64,
    pub login: Option<String>,
    pub admin: bool,
    pub status: i32,
    pub language: Option<String>,
    pub firstname: String,
    pub lastname: String,
    pub mail: String,
    pub identity_url: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootView {
    pub instance_name: String,
    pub core_version: Option<String>,
    pub memberships: bool,
    pub user: Option<(i64, String)>,
    pub user_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeView {
    pub id: i64,
    pub name: String,
    pub description: Option<String>,
    pub color: Option<String>,
    pub position: Option<i32>,
    pub is_default: bool,
    pub is_milestone: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriorityView {
    pub id: i64,
    pub name: String,
    pub position: Option<i32>,
    pub color: Option<String>,
    pub is_default: bool,
    pub is_active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormattedText {
    pub raw: String,
    pub html: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectStatusView {
    pub code: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRecord {
    pub id: i64,
    pub identifier: Option<String>,
    pub name: Option<String>,
    pub active: bool,
    pub public: bool,
    pub description: Option<String>,
    pub status_explanation: Option<String>,
    pub status_code: Option<i32>,
    pub parent_id: Option<i64>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub favorited: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeEntryActivityRecord {
    pub id: i64,
    pub name: String,
    pub position: Option<i32>,
    pub is_default: bool,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectDetailView {
    pub favorited: bool,
    pub id: i64,
    pub identifier: Option<String>,
    pub name: Option<String>,
    pub active: bool,
    pub public: bool,
    pub description: Option<FormattedText>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub status_explanation: Option<FormattedText>,
    pub status: Option<ProjectStatusView>,
    pub can_view_project: bool,
    pub can_add_work_packages: bool,
    pub can_view_work_packages: bool,
    pub can_view_file_links: bool,
    pub can_manage_versions: bool,
    pub can_view_members: bool,
    pub can_manage_types: bool,
    pub can_edit_project: bool,
    pub is_admin: bool,
    pub is_logged_in: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigurationSettingsRecord {
    pub maximum_attachment_file_size: i64,
    pub maximum_api_v3_page_size: i64,
    pub per_page_options: Vec<i64>,
    pub date_format: Option<String>,
    pub duration_format: Option<String>,
    pub time_format: Option<String>,
    pub user_default_timezone: Option<String>,
    pub start_of_week: Option<i64>,
    pub hours_per_day: i64,
    pub days_per_month: i64,
    pub allowed_link_protocols: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationSettingRecord {
    pub watched: bool,
    pub assignee: bool,
    pub responsible: bool,
    pub mentioned: bool,
    pub shared: bool,
    pub work_package_created: bool,
    pub work_package_commented: bool,
    pub work_package_processed: bool,
    pub work_package_prioritized: bool,
    pub work_package_scheduled: bool,
    pub start_date: Option<i32>,
    pub due_date: Option<i32>,
    pub overdue: Option<i32>,
    pub news_added: bool,
    pub news_commented: bool,
    pub document_added: bool,
    pub forum_messages: bool,
    pub wiki_page_added: bool,
    pub wiki_page_updated: bool,
    pub membership_added: bool,
    pub membership_updated: bool,
    pub project_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserPreferencesRecord {
    pub settings: serde_json::Value,
    pub notifications: Vec<NotificationSettingRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DailyRemindersView {
    pub enabled: bool,
    pub times: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImmediateRemindersView {
    pub mentioned: bool,
    pub personal_reminder: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseRemindersView {
    pub enabled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationSettingView {
    pub watched: bool,
    pub assignee: bool,
    pub responsible: bool,
    pub mentioned: bool,
    pub shared: bool,
    pub work_package_created: bool,
    pub work_package_commented: bool,
    pub work_package_processed: bool,
    pub work_package_prioritized: bool,
    pub work_package_scheduled: bool,
    pub start_date: Option<String>,
    pub due_date: Option<String>,
    pub overdue: Option<String>,
    pub news_added: bool,
    pub news_commented: bool,
    pub document_added: bool,
    pub forum_messages: bool,
    pub wiki_page_added: bool,
    pub wiki_page_updated: bool,
    pub membership_added: bool,
    pub membership_updated: bool,
    pub project_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserPreferencesView {
    pub user_id: i64,
    pub user_name: String,
    pub time_zone: String,
    pub date_format: Option<String>,
    pub time_format: Option<String>,
    pub disable_keyboard_shortcuts: bool,
    pub require_double_click_for_inline_edit: bool,
    pub warn_on_leaving_unsaved: bool,
    pub comment_sort_descending: bool,
    pub auto_hide_popups: bool,
    pub daily_reminders: DailyRemindersView,
    pub immediate_reminders: ImmediateRemindersView,
    pub pause_reminders: PauseRemindersView,
    pub workdays: Vec<i64>,
    pub notifications: Vec<NotificationSettingView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigurationView {
    pub maximum_attachment_file_size: i64,
    pub maximum_api_v3_page_size: i64,
    pub per_page_options: Vec<i64>,
    pub date_format: Option<String>,
    pub duration_format: Option<String>,
    pub time_format: Option<String>,
    pub user_default_timezone: Option<String>,
    pub start_of_week: Option<i64>,
    pub hours_per_day: i64,
    pub days_per_month: i64,
    pub host_name: String,
    pub active_feature_flags: Vec<String>,
    pub available_features: Vec<String>,
    pub trialling_features: Vec<String>,
    pub allowed_link_protocols: Vec<String>,
    pub wikis_available: bool,
    pub user_preferences: UserPreferencesView,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryFilterSchemaView {
    Status,
    Assignee,
    Priority,
    Generic(String),
}

#[derive(Debug, Clone)]
pub struct FilterInstanceSchemasView {
    pub project_id: Option<i64>,
    pub filter_ids: Vec<String>,
    pub public_writable: bool,
}

const FILTER_SCHEMA_BASE_IDS: &[&str] = &[
    "ancestor",
    "assignee",
    "assigneeOrGroup",
    "attachmentContent",
    "attachmentFileName",
    "author",
    "createdAt",
    "percentageDone",
    "dueDate",
    "estimatedTime",
    "id",
    "priority",
    "project",
    "responsible",
    "assignedToRole",
    "sharedWithUser",
    "startDate",
    "status",
    "subject",
    "type",
    "updatedAt",
    "targetVersion",
    "observedInVersion",
    "watcher",
    "datesInterval",
    "parent",
    "precedes",
    "projectPhaseDefinition",
    "follows",
    "relates",
    "duplicates",
    "duplicated",
    "blocks",
    "blocked",
    "partof",
    "includes",
    "requires",
    "required",
    "description",
    "search",
    "comment",
    "subjectOr",
    "manualSort",
    "isMilestone",
    "typeahead",
    "duration",
    "label",
    "backlogBucket",
    "backlogInbox",
    "sprint",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryMetadataItemView {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryColumnView {
    Property(QueryMetadataItemView),
    RelationChild(QueryMetadataItemView),
    RelationOfType {
        item: QueryMetadataItemView,
        relation_type: String,
    },
    RelationToType {
        item: QueryMetadataItemView,
        type_id: i64,
        type_name: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuerySortByView {
    pub id: String,
    pub name: String,
    pub displayable: bool,
    pub column_id: String,
    pub column_name: String,
    pub direction: String,
    pub direction_name: String,
}

#[derive(Debug, Clone)]
pub struct ViewDetailView {
    pub id: i64,
    pub view_type: String,
    pub name: String,
    pub public: bool,
    pub starred: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub project_id: Option<i64>,
    pub project_name: Option<String>,
    pub query: QueryDetailView,
    pub project: Option<ProjectDetailView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MeetingRecord {
    pub id: i64,
    pub project_id: i64,
    pub project_name: String,
    pub title: String,
    pub location: Option<String>,
    pub lock_version: i32,
    pub start_time: String,
    pub end_time: String,
    pub duration: f64,
    pub state: i32,
    pub agenda_sorting_mode: String,
    pub sharing: Option<String>,
    pub template: bool,
    pub notify: bool,
    pub author_id: i64,
    pub recurring_meeting_id: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct MeetingView {
    pub record: MeetingRecord,
    pub state: String,
    pub duration_iso: String,
    pub author: UserView,
    pub participants: Vec<UserView>,
    pub project: ProjectDetailView,
    pub attachments_total: i64,
    pub can_edit: bool,
    pub can_delete: bool,
    pub can_add_attachment: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingTextFilter {
    pub tokens: Vec<String>,
    pub negated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MeetingParticipantFilter {
    In(Vec<i64>),
    NotFirst(i64),
    Any,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MeetingTimeFilter {
    Upcoming,
    Past,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MeetingListFilterSet {
    pub project: Option<MemberListFilter>,
    pub title: Option<MeetingTextFilter>,
    pub state_ids: Option<Vec<i64>>,
    pub state_negated: bool,
    pub recurring: Option<bool>,
    pub author_ids: Option<Vec<i64>>,
    pub attended: Option<MeetingParticipantFilter>,
    pub invited: Option<MeetingParticipantFilter>,
    pub dates_interval: Option<(String, String)>,
    pub time: Option<MeetingTimeFilter>,
}

#[derive(Debug, Clone)]
pub struct MeetingListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub filters_json: String,
    pub sort_json: Option<String>,
    pub elements: Vec<MeetingView>,
    pub can_create_meetings: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MeetingSectionRecord {
    pub id: i64,
    pub meeting_id: i64,
    pub meeting_title: String,
    pub meeting_recurring: bool,
    pub title: Option<String>,
    pub position: Option<i32>,
    pub backlog: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MeetingAgendaItemRecord {
    pub id: i64,
    pub meeting_id: i64,
    pub meeting_section_id: Option<i64>,
    pub author_id: Option<i64>,
    pub presenter_id: Option<i64>,
    pub work_package_id: Option<i64>,
    pub title: Option<String>,
    pub notes: Option<String>,
    pub position: Option<i32>,
    pub duration_in_minutes: Option<i32>,
    pub item_type: Option<i16>,
    pub lock_version: i32,
    pub created_at: String,
    pub updated_at: String,
    pub vote_score: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MeetingOutcomeRecord {
    pub id: i64,
    pub kind: i32,
    pub notes: Option<String>,
    pub meeting_agenda_item_id: Option<i64>,
    pub agenda_item_title: Option<String>,
    pub work_package_id: Option<i64>,
    pub author_id: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct MeetingSectionView {
    pub record: MeetingSectionRecord,
    pub title: Option<String>,
    pub meeting: Option<MeetingView>,
}

#[derive(Debug, Clone)]
pub struct MeetingAgendaItemView {
    pub record: MeetingAgendaItemRecord,
    pub notes: Option<FormattedText>,
    pub item_type: Option<String>,
    pub meeting: MeetingView,
    pub author: Option<UserView>,
    pub presenter: Option<UserView>,
    pub section: Option<MeetingSectionView>,
    pub work_package: Option<WorkPackageView>,
    pub outcomes: Vec<MeetingOutcomeView>,
}

#[derive(Debug, Clone)]
pub struct MeetingOutcomeView {
    pub record: MeetingOutcomeRecord,
    pub kind: String,
    pub notes: Option<FormattedText>,
    pub author: Option<UserView>,
    pub agenda_item_title: Option<String>,
    pub work_package: Option<WorkPackageView>,
}

#[derive(Debug, Clone)]
pub struct MeetingAttachmentsView {
    pub meeting_id: i64,
    pub total: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserSchemaView {
    pub is_admin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectSchemaView {
    pub parent_required: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RecurringMeetingRecord {
    pub id: i64,
    pub title: String,
    pub frequency: i32,
    pub monthly_day: Option<i32>,
    pub monthly_ordinal: Option<i32>,
    pub monthly_weekday: Option<String>,
    pub interval: i32,
    pub end_after: i32,
    pub end_date: Option<String>,
    pub iterations: Option<i32>,
    pub time_zone: String,
    pub start_time: String,
    pub location: Option<String>,
    pub duration: Option<f64>,
    pub notify: Option<bool>,
    pub project_id: Option<i64>,
    pub author_id: Option<i64>,
    pub template_id: Option<i64>,
    pub template_title: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone)]
pub struct RecurringMeetingView {
    pub record: RecurringMeetingRecord,
    pub frequency: String,
    pub end_after: String,
    pub author: Option<UserView>,
    pub project: ProjectDetailView,
    pub can_edit: bool,
    pub can_delete: bool,
}

#[derive(Debug, Clone)]
pub struct RecurringMeetingsListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub filters_json: String,
    pub sort_json: Option<String>,
    pub elements: Vec<RecurringMeetingView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingOccurrenceRecord {
    pub start_time: String,
    pub state: Option<i32>,
    pub meeting_id: Option<i64>,
    pub recurring_meeting_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingOccurrenceView {
    pub start_time: String,
    pub state: String,
    pub meeting_id: Option<i64>,
    pub recurring_meeting_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RecurringMeetingFilterSet {
    pub project: Option<MemberListFilter>,
    pub author_ids: Option<Vec<i64>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimplePageView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaProfile {
    CostsBudgets,
    Backlogs,
    Base,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaTypeKind {
    Normal,
    Milestone,
    Epic,
    UserStory,
    Bug,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkPackageSchemaView {
    pub project_id: i64,
    pub type_id: i64,
    pub profile: SchemaProfile,
    pub kind: SchemaTypeKind,
    pub editor: bool,
    pub can_view_sprints: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionView {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionsListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub filters_json: String,
    pub elements: Vec<ActionView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionDetailView {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShareDetailView {
    pub id: i64,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub project_title: String,
    pub entity_title: Option<String>,
    pub project: ProjectDetailView,
    pub entity: WorkPackageView,
    pub principal: UserView,
    pub roles: Vec<RoleView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkPackageAiActionsView {
    pub work_package_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectAiActionsView {
    pub project_id: i64,
    pub type_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryFilterValueView {
    pub path: String,
    pub title: Option<String>,
    pub templated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryFilterInstanceView {
    pub type_name: String,
    pub name: String,
    pub schema_id: String,
    pub filter_id: String,
    pub operator: String,
    pub operator_title: String,
    pub values: Vec<QueryFilterValueView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QueryDetailView {
    pub id: i64,
    pub name: String,
    pub starred: bool,
    pub created_at: String,
    pub updated_at: String,
    pub filters: Vec<QueryFilterInstanceView>,
    pub include_subprojects: bool,
    pub sums: bool,
    pub public: bool,
    pub hidden: bool,
    pub timeline_visible: bool,
    pub show_hierarchies: bool,
    pub timeline_zoom_level: String,
    pub timeline_labels_json: String,
    pub timestamps: Vec<String>,
    pub display_representation: Option<String>,
    pub highlighting_mode: String,
    pub highlighting_mode_param: Option<String>,
    pub user: UserView,
    pub sort_by: Vec<QuerySortByView>,
    pub group_by: Option<QueryMetadataItemView>,
    pub group_by_param: Option<String>,
    pub columns: Vec<QueryMetadataItemView>,
    pub highlighted_columns: Vec<QueryMetadataItemView>,
    pub filters_param: String,
    pub sort_param: Option<String>,
    pub project_id: Option<i64>,
    pub project_title: Option<String>,
    pub project_identifier: Option<String>,
    pub include_columns_in_results: bool,
    pub include_highlighted_in_results: bool,
    pub project: Option<ProjectDetailView>,
    pub result_total: usize,
    pub result_elements: Vec<WorkPackageView>,
    pub result_schemas: Vec<WorkPackageSchemaView>,
    pub result_groups: Vec<QueryGroupView>,
    pub results_page_size: i64,
    pub results_offset: i64,
    pub results_query_id: Option<i64>,
    pub results_total_sums: Option<WorkPackageSumsView>,
    pub omit_results_highlighted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QueryGroupView {
    pub value: Option<String>,
    pub count: usize,
    pub links: Vec<WorkPackageGroupValueLinkView>,
    pub sums: Option<WorkPackageSumsView>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RelationFilterKind {
    Relates,
    Precedes,
    Follows,
    Duplicates,
    Duplicated,
    Blocks,
    Blocked,
    Partof,
    Includes,
    Requires,
    Required,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextFilterCondition {
    Contains(String),
    NotContains(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubjectOrCondition {
    pub text: String,
    pub ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationFilterCondition {
    pub kind: RelationFilterKind,
    pub ids: Vec<i64>,
    pub negated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NumericFilterCondition {
    In(Vec<i64>),
    NotIn(Vec<i64>),
    GreaterOrEqual(i64),
    LessOrEqual(i64),
    Any,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubprojectFilterMode {
    Any,
    None,
    Equals,
    NotEquals,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubprojectFilterCondition {
    pub project_id: i64,
    pub mode: SubprojectFilterMode,
    pub values: Vec<i64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueryExecutionFilters {
    pub status_open: bool,
    pub status_to_do: bool,
    pub status_in_progress: bool,
    pub status_closed: bool,
    pub status_any: bool,
    pub status_ids: Vec<i64>,
    pub status_not_ids: Vec<i64>,
    pub status_in_null: bool,
    pub type_ids: Vec<i64>,
    pub type_not_ids: Vec<i64>,
    pub type_in_null: bool,
    pub assignee_ids: Vec<i64>,
    pub assignee_not_ids: Vec<i64>,
    pub assignee_any: bool,
    pub assignee_none: bool,
    pub assignee_in_null: bool,
    pub responsible_ids: Vec<i64>,
    pub responsible_not_ids: Vec<i64>,
    pub responsible_any: bool,
    pub responsible_none: bool,
    pub responsible_in_null: bool,
    pub category_ids: Vec<i64>,
    pub category_not_ids: Vec<i64>,
    pub category_any: bool,
    pub category_none: bool,
    pub category_in_null: bool,
    pub percentage_done_filter: Option<NumericFilterCondition>,
    pub estimated_hours_filter: Option<NumericFilterCondition>,
    pub duration_filter: Option<NumericFilterCondition>,
    pub is_milestone: Option<bool>,
    pub parent_ids: Vec<i64>,
    pub parent_not_ids: Vec<i64>,
    pub target_version_ids: Vec<i64>,
    pub target_version_not_ids: Vec<i64>,
    pub target_version_any: bool,
    pub target_version_none: bool,
    pub target_version_status: Option<String>,
    pub observed_in_version_ids: Vec<i64>,
    pub observed_in_version_not_ids: Vec<i64>,
    pub observed_in_version_any: bool,
    pub observed_in_version_none: bool,
    pub observed_in_version_status: Option<String>,
    pub id_in: Vec<i64>,
    pub id_not_in: Vec<i64>,
    pub project_in: Vec<i64>,
    pub project_not_in: Vec<i64>,
    pub priority_in: Vec<i64>,
    pub priority_not_in: Vec<i64>,
    pub priority_in_null: bool,
    pub author_in: Vec<i64>,
    pub author_not_in: Vec<i64>,
    pub author_in_null: bool,
    pub watcher_ids: Vec<i64>,
    pub watcher_not_ids: Vec<i64>,
    pub relation_filters: Vec<RelationFilterCondition>,
    pub subject_or: Option<SubjectOrCondition>,
    pub comment_filter: Option<TextFilterCondition>,
    pub search_filter: Option<String>,
    pub attachment_file_name_filter: Option<TextFilterCondition>,
    pub attachment_content_filter: Option<TextFilterCondition>,
    pub ancestor_ids: Vec<i64>,
    pub ancestor_not_ids: Vec<i64>,
    pub group_assignee_in: Option<Vec<i64>>,
    pub group_assignee_not_in: Option<Vec<i64>>,
    pub role_assignee_in: Option<Vec<i64>>,
    pub role_assignee_not_in: Option<Vec<i64>>,
    pub label_ids: Vec<i64>,
    pub label_not_ids: Vec<i64>,
    pub label_any: bool,
    pub label_none: bool,
    pub dates_interval_from: Option<String>,
    pub dates_interval_to: Option<String>,
    pub assignee_or_group_in: Option<Vec<i64>>,
    pub assignee_or_group_not_in: Option<Vec<i64>>,
    pub shared_with_me: Option<bool>,
    pub shared_with_user_any: Option<Vec<i64>>,
    pub shared_with_user_all: Vec<i64>,
    pub shared_with_user_any_share: bool,
    pub shared_with_user_scope_project_ids: Option<Vec<i64>>,
    pub subject_terms: Vec<String>,
    pub subject_not_terms: Vec<String>,
    pub description_terms: Vec<String>,
    pub description_not_terms: Vec<String>,
    pub start_date_from: Option<String>,
    pub start_date_to: Option<String>,
    pub start_date_empty: bool,
    pub due_date_from: Option<String>,
    pub due_date_to: Option<String>,
    pub due_date_empty: bool,
    pub created_at_from: Option<String>,
    pub created_at_to: Option<String>,
    pub created_at_end_of_day_upper: bool,
    pub updated_at_from: Option<String>,
    pub updated_at_to: Option<String>,
    pub updated_at_end_of_day_upper: bool,
    pub subproject_filter: Option<SubprojectFilterCondition>,
    pub only_subproject_ids: Option<Vec<i64>>,
    pub project_phase_definition_ids: Vec<i64>,
    pub project_phase_definition_not_ids: Vec<i64>,
    pub project_phase_definition_any: bool,
    pub project_phase_definition_none: bool,
    pub group_by: Option<String>,
    pub manual_sort_ow: bool,
    pub impossible: bool,
    pub relatable_wp_id: Option<i64>,
    pub typeahead_terms: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkPackageAggregate {
    pub estimated_hours: Option<f64>,
    pub remaining_hours: Option<f64>,
    pub story_points: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkPackageSumsView {
    pub estimated_hours: Option<f64>,
    pub story_points: Option<i64>,
    pub percentage_done: Option<i64>,
    pub remaining_hours: Option<f64>,
    pub include_costs: bool,
    pub overall_costs: String,
    pub labor_costs: String,
    pub material_costs: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkPackageGroupValueLinkView {
    pub path: Option<String>,
    pub title: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkPackageGroupView {
    pub value: Option<String>,
    pub count: usize,
    pub sums: Option<WorkPackageSumsView>,
    pub links: Vec<WorkPackageGroupValueLinkView>,
    pub group_by_link: String,
    pub group_by_title: String,
}

struct PreparedWorkPackageGroup {
    value: Option<String>,
    count: usize,
    aggregate: WorkPackageGroupAggregate,
    links: Vec<WorkPackageGroupValueLinkView>,
    sort_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkPackageGroupAggregate {
    pub key_id: Option<i64>,
    pub value: Option<String>,
    pub count: i64,
    pub estimated_hours: Option<f64>,
    pub remaining_hours: Option<f64>,
    pub story_points: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkPackageCollectionView {
    pub total: usize,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<WorkPackageView>,
    pub schemas: Vec<WorkPackageSchemaView>,
    pub groups: Vec<WorkPackageGroupView>,
    pub group_by_param: Option<String>,
    pub columns_param: Option<Vec<String>>,
    pub highlighted_attributes_param: Option<Vec<String>>,
    pub highlighting_mode_param: Option<String>,
    pub timestamps_param: Option<String>,
    pub total_sums: Option<WorkPackageSumsView>,
    pub filters_param: String,
    pub sort_param: Option<String>,
    pub include_subprojects: bool,
    pub show_hierarchies: bool,
    pub show_sums: bool,
    pub project_id: Option<i64>,
    pub project_identifier: Option<String>,
    pub can_edit_work_packages: bool,
    pub can_add_work_packages: bool,
    pub can_export_work_packages: bool,
}

#[derive(Debug, Clone)]
pub struct QueryDefaultView {
    pub project: Option<ProjectDetailView>,
    pub user: UserView,
    pub filters: Vec<QueryFilterInstanceView>,
    pub include_subprojects: bool,
    pub sums: bool,
    pub show_hierarchies: bool,
    pub project_id: Option<i64>,
    pub project_title: Option<String>,
    pub project_identifier: Option<String>,
    pub sort_by: Vec<QuerySortByView>,
    pub group_by: Option<QueryMetadataItemView>,
    pub columns: Vec<QueryMetadataItemView>,
    pub highlighted_columns: Vec<QueryMetadataItemView>,
    pub timeline_visible: bool,
    pub timeline_zoom_level: String,
    pub timeline_labels_json: String,
    pub timestamps: Vec<String>,
    pub display_representation: Option<String>,
    pub highlighting_mode: String,
    pub highlighting_mode_param: Option<String>,
    pub collection: WorkPackageCollectionView,
    pub can_create_query: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkPackageCollectionParams {
    pub filters: Option<String>,
    pub sort_by: Option<String>,
    pub group_by: Option<String>,
    pub columns: Option<Vec<String>>,
    pub highlighted_attributes: Option<Vec<String>>,
    pub offset: Option<String>,
    pub page_size: Option<String>,
    pub show_sums: Option<String>,
    pub show_hierarchies: Option<String>,
    pub include_subprojects: Option<String>,
    pub timeline_visible: Option<String>,
    pub timeline_zoom_level: Option<String>,
    pub timeline_labels: Option<String>,
    pub timestamps: Option<String>,
    pub display_representation: Option<String>,
    pub highlighting_mode: Option<String>,
    pub valid_subset: Option<String>,
    pub apply_valid_subset: bool,
    pub typeahead: Option<String>,
    pub relatable_operator: Option<String>,
    pub relatable_wp_id: Option<i64>,
    pub default_page_size: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QueryDetailParams {
    pub filters: Option<String>,
    pub sort_by: Option<String>,
    pub offset: Option<String>,
    pub page_size: Option<String>,
    pub columns: Option<Vec<String>>,
    pub highlighted_attributes: Option<Vec<String>>,
    pub show_sums: Option<String>,
    pub show_hierarchies: Option<String>,
    pub include_subprojects: Option<String>,
    pub timeline_visible: Option<String>,
    pub timeline_zoom_level: Option<String>,
    pub timeline_labels: Option<String>,
    pub timestamps: Option<String>,
    pub display_representation: Option<String>,
    pub highlighting_mode: Option<String>,
    pub group_by: Option<String>,
    pub valid_subset: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CollectionFilterSpec {
    key: String,
    operator: String,
    values: Vec<String>,
}

fn normalize_collection_filter_key(key: &str) -> String {
    match key {
        "status" | "status_id" => "status",
        "type" | "type_id" => "type",
        "assignee" | "assigned_to" | "assigned_to_id" => "assignee",
        "targetVersion" | "target_version" | "target_version_id" | "version" | "version_id"
        | "versionId" => "targetVersion",
        "observedInVersion" | "observed_in_version" => "observedInVersion",
        "id" | "id_id" => "id",
        "project" | "project_id" => "project",
        "priority" | "priority_id" => "priority",
        "author" | "author_id" => "author",
        "responsible" | "responsible_id" => "responsible",
        "category" | "category_id" => "category",
        "percentageDone" | "percentage_done" | "doneRatio" | "done_ratio" => "percentageDone",
        "estimatedTime" | "estimated_time" | "estimatedHours" | "estimated_hours" => {
            "estimatedTime"
        }
        "duration" => "duration",
        "isMilestone" | "is_milestone" => "isMilestone",
        "watcher" | "watcher_id" => "watcher",
        "relates" | "relates_id" => "relates",
        "precedes" | "precedes_id" => "precedes",
        "follows" | "follows_id" => "follows",
        "duplicates" | "duplicates_id" => "duplicates",
        "duplicated" | "duplicated_id" => "duplicated",
        "blocks" | "blocks_id" => "blocks",
        "blocked" | "blocked_id" => "blocked",
        "partof" | "partof_id" => "partof",
        "includes" | "includes_id" => "includes",
        "requires" | "requires_id" => "requires",
        "required" | "required_id" => "required",
        "subjectOr" | "subject_or_id" | "subjectOrId" => "subjectOr",
        "ancestor" | "ancestor_id" => "ancestor",
        "memberOfGroup" | "member_of_group" => "memberOfGroup",
        "assignedToRole" | "assigned_to_role" => "assignedToRole",
        "label" | "label_id" => "label",
        "datesInterval" | "dates_interval" => "datesInterval",
        "sharedWithMe" | "shared_with_me" => "sharedWithMe",
        "sharedWithUser" | "shared_with_user" => "sharedWithUser",
        "assigneeOrGroup" | "assignee_or_group" => "assigneeOrGroup",
        "subproject_id" | "subprojectId" => "subprojectId",
        "only_subproject_id" | "onlySubprojectId" => "onlySubprojectId",
        "project_phase_definition_id" | "projectPhaseDefinition" => "projectPhaseDefinition",
        "attachmentFileName" | "attachment_file_name" => "attachmentFileName",
        "attachmentContent" | "attachment_content" => "attachmentContent",
        "subject" => "subject",
        "description" => "description",
        "startDate" | "start_date" => "startDate",
        "dueDate" | "due_date" => "dueDate",
        "createdAt" | "created_at" => "createdAt",
        "updatedAt" | "updated_at" => "updatedAt",
        "parent" | "parent_id" => "parent",
        "manualSort" | "manual_sort" => "manualSort",
        "relatable" => "relatable",
        "typeahead" => "typeahead",
        other => other,
    }
    .to_string()
}

fn collection_filter_supported(key: &str) -> bool {
    matches!(
        key,
        "status"
            | "type"
            | "assignee"
            | "responsible"
            | "category"
            | "targetVersion"
            | "observedInVersion"
            | "id"
            | "project"
            | "priority"
            | "author"
            | "subject"
            | "description"
            | "startDate"
            | "dueDate"
            | "createdAt"
            | "updatedAt"
            | "percentageDone"
            | "estimatedTime"
            | "duration"
            | "isMilestone"
            | "watcher"
            | "sharedWithMe"
            | "assigneeOrGroup"
            | "sharedWithUser"
            | "label"
            | "datesInterval"
            | "ancestor"
            | "memberOfGroup"
            | "assignedToRole"
            | "subjectOr"
            | "comment"
            | "search"
            | "attachmentFileName"
            | "attachmentContent"
            | "relates"
            | "precedes"
            | "follows"
            | "duplicates"
            | "duplicated"
            | "blocks"
            | "blocked"
            | "partof"
            | "includes"
            | "requires"
            | "required"
            | "parent"
            | "subprojectId"
            | "onlySubprojectId"
            | "projectPhaseDefinition"
            | "manualSort"
            | "relatable"
            | "typeahead"
    )
}

fn strip_empty_filter_values(filters_json: &str) -> String {
    let Ok(serde_json::Value::Array(entries)) =
        serde_json::from_str::<serde_json::Value>(filters_json)
    else {
        return filters_json.to_string();
    };
    let mut normalized = Vec::with_capacity(entries.len());
    for entry in entries {
        let Some(object) = entry.as_object() else {
            normalized.push(entry);
            continue;
        };
        let mut new_object = serde_json::Map::new();
        for (key, spec) in object {
            let Some(spec_object) = spec.as_object() else {
                new_object.insert(key.clone(), spec.clone());
                continue;
            };
            let mut new_spec = spec_object.clone();
            if let Some(serde_json::Value::Array(values)) = spec_object.get("values") {
                let cleaned: Vec<serde_json::Value> = values
                    .iter()
                    .filter(|value| match value {
                        serde_json::Value::String(text) => !text.is_empty(),
                        _ => true,
                    })
                    .cloned()
                    .collect();
                new_spec.insert("values".to_string(), serde_json::Value::Array(cleaned));
            }
            new_object.insert(key.clone(), serde_json::Value::Object(new_spec));
        }
        normalized.push(serde_json::Value::Object(new_object));
    }
    serde_json::to_string(&serde_json::Value::Array(normalized)).unwrap_or_default()
}

fn serialize_collection_filters(filters: &[CollectionFilterSpec]) -> String {
    let mut out = String::from("[");
    for (index, filter) in filters.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        let operator =
            serde_json::to_string(&filter.operator).unwrap_or_else(|_| "\"\"".to_string());
        let values = serde_json::to_string(&filter.values).unwrap_or_else(|_| "[]".to_string());
        out.push_str(&format!(
            "{{\"{}\":{{\"operator\":{},\"values\":{}}}}}",
            filter.key, operator, values
        ));
    }
    out.push(']');
    out
}

fn v3_sort_column(column: &str) -> &str {
    match column {
        "manual_sorting" => "manualSorting",
        "assigned_to" => "assignee",
        "start_date" => "startDate",
        "due_date" => "dueDate",
        "done_ratio" => "percentageDone",
        "estimated_hours" => "estimatedTime",
        "remaining_hours" => "remainingTime",
        "created_at" => "createdAt",
        "updated_at" => "updatedAt",
        "story_points" => "storyPoints",
        "target_versions" => "targetVersions",
        "observed_in_versions" => "observedInVersions",
        other => other,
    }
}

fn format_currency_value(amount: f64, format: &str, unit: &str) -> String {
    let number = format!("{amount:.2}");
    let template = if format.is_empty() { "%n %u" } else { format };
    template.replace("%n", &number).replace("%u", unit)
}

fn weighted_percentage_done(estimated: Option<f64>, remaining: Option<f64>) -> Option<i64> {
    let (estimated, remaining) = (estimated?, remaining?);
    if estimated <= 0.0 {
        return None;
    }
    if remaining <= 0.0 {
        return Some(100);
    }
    if remaining <= estimated * 0.01 {
        return Some(99);
    }
    if remaining >= estimated {
        return Some(0);
    }
    if remaining >= estimated * 0.99 {
        return Some(1);
    }
    Some(((1.0 - remaining / estimated) * 100.0).round() as i64)
}

fn parse_collection_bool(value: Option<&str>, default: bool) -> bool {
    match value {
        Some("true") => true,
        Some("false") => false,
        _ => default,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryRecord {
    pub id: i64,
    pub project_id: Option<i64>,
    pub project_title: Option<String>,
    pub project_identifier: Option<String>,
    pub user_id: i64,
    pub name: String,
    pub filters: String,
    pub public: bool,
    pub starred: bool,
    pub include_subprojects: bool,
    pub display_sums: bool,
    pub timeline_visible: bool,
    pub show_hierarchies: bool,
    pub timeline_zoom_level: Option<i32>,
    pub timeline_labels: Option<String>,
    pub highlighting_mode: Option<String>,
    pub highlighted_attributes: Option<String>,
    pub column_names: String,
    pub sort_criteria: String,
    pub group_by: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    pub timestamps: Option<String>,
    pub has_views: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareListRecord {
    pub id: i64,
    pub project_id: i64,
    pub project_name: String,
    pub entity_id: i64,
    pub entity_title: Option<String>,
    pub principal_id: Option<i64>,
    pub roles: Vec<RoleView>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShareSummary {
    pub id: i64,
    pub project_id: i64,
    pub project_name: String,
    pub entity_id: i64,
    pub entity_title: Option<String>,
    pub principal_id: Option<i64>,
    pub principal_name: Option<String>,
    pub roles: Vec<RoleView>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharesListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub filters_json: String,
    pub sort_json: Option<String>,
    pub elements: Vec<ShareSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkPackageRemindersView {
    pub work_package_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpTextAttachmentsView {
    pub help_text_id: i64,
    pub total: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiPageAttachmentsView {
    pub wiki_page_id: i64,
    pub total: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserWorkingHoursRecord {
    pub id: i64,
    pub user_id: i64,
    pub valid_from: String,
    pub monday: i32,
    pub tuesday: i32,
    pub wednesday: i32,
    pub thursday: i32,
    pub friday: i32,
    pub saturday: i32,
    pub sunday: i32,
    pub availability_factor: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserWorkingHoursView {
    pub user_id: i64,
    pub user_name: String,
    pub elements: Vec<UserWorkingHoursRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserNonWorkingTimeRecord {
    pub id: i64,
    pub user_id: i64,
    pub start_date: String,
    pub end_date: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DayRecord {
    pub date: String,
    pub day_of_week: i32,
    pub weekday_working: bool,
    pub working: bool,
    pub non_working_name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DaysListView {
    pub elements: Vec<DayRecord>,
    pub filters_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValueSchemaView {
    pub property: String,
    pub value_type: String,
    pub value_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationsListView {
    pub page: i64,
    pub page_size: i64,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserNonWorkingTimesView {
    pub user_id: i64,
    pub user_name: String,
    pub elements: Vec<UserNonWorkingTimeRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewListRecord {
    pub id: i64,
    pub view_type: String,
    pub query_id: i64,
    pub name: String,
    pub public: bool,
    pub starred: bool,
    pub project_id: Option<i64>,
    pub project_name: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewsListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub filters_json: String,
    pub sort_json: Option<String>,
    pub elements: Vec<ViewListRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ViewFilterSet {
    pub project: Option<MemberListFilter>,
    pub type_filter: Option<ViewTypeFilter>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewTypeFilter {
    pub op: MemberListOp,
    pub types: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WeekDayView {
    pub day: i64,
    pub name: String,
    pub working: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonWorkingDayView {
    pub id: i64,
    pub name: String,
    pub date: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonWorkingDayRecord {
    pub id: i64,
    pub name: String,
    pub date: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectTypesView {
    pub project_id: i64,
    pub elements: Vec<TypeView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectCategoriesView {
    pub project_id: i64,
    pub project_identifier: Option<String>,
    pub elements: Vec<CategoryView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectVersionsView {
    pub project_id: i64,
    pub elements: Vec<VersionView>,
    pub can_manage_versions: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectVersionQueryParams {
    pub filters: Option<String>,
    pub sort_by: Option<String>,
    pub group_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectConfigurationView {
    pub project_id: i64,
    pub configuration: ConfigurationView,
    pub enabled_internal_comments: bool,
}

pub fn project_status_by_code(code: &str) -> Option<(&'static str, &'static str)> {
    match code {
        "on_track" => Some(("on_track", "On track")),
        "at_risk" => Some(("at_risk", "At risk")),
        "off_track" => Some(("off_track", "Off track")),
        "not_started" => Some(("not_started", "Not started")),
        "finished" => Some(("finished", "Finished")),
        "discontinued" => Some(("discontinued", "Discontinued")),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserView {
    pub id: i64,
    pub name: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub login: Option<String>,
    pub admin: Option<bool>,
    pub first_name: Option<String>,
    pub last_name: Option<String>,
    pub email: Option<String>,
    pub avatar: Option<String>,
    pub status: Option<String>,
    pub identity_url: Option<Option<String>>,
    pub language: Option<String>,
    pub memberships: bool,
    pub show_user: bool,
    pub viewer_is_admin: bool,
    pub lockable: bool,
    pub activatable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ListQueryParams {
    pub offset: Option<String>,
    pub page_size: Option<String>,
    pub filters: Option<String>,
    pub sort_by: Option<String>,
    pub group_by: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UserListFilter {
    StatusIn(Vec<i32>),
    StatusNotIn(Vec<i32>),
    LoginEquals(Vec<String>),
    LoginNotEquals(Vec<String>),
    LoginContains(Vec<String>),
    LoginNotContains(Vec<String>),
    NameEquals(Vec<String>),
    NameNotEquals(Vec<String>),
    NameContains(String),
    NameNotContains(String),
    AnyNameContains(String),
    AnyNameNotContains(String),
    MemberIn(Vec<i64>),
    MemberNotIn(Vec<i64>),
    MemberAny,
    MemberNone,
    GroupIn(Vec<i64>),
    GroupNotIn(Vec<i64>),
    GroupAny,
    GroupNone,
    BlockedEquals(bool),
    ConsentedAtFrom(String),
    ConsentedAtTo(String, bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectListFilter {
    ActiveEquals(bool),
    PublicEquals(bool),
    TemplatedEquals(bool),
    FavoritedEquals(bool),
    ProjectStatusIn(Vec<i64>, bool),
    ProjectStatusNotIn(Vec<i64>),
    ProjectStatusAny,
    ProjectStatusNone,
    NameEquals(Vec<String>),
    NameNotEquals(Vec<String>),
    NameContains(String),
    NameNotContains(String),
    IdIn(Vec<i64>),
    IdNotIn(Vec<i64>),
    NameIdentifierEquals(Vec<String>),
    NameIdentifierNotEquals(Vec<String>),
    NameIdentifierContains(Vec<String>),
    NameIdentifierNotContains(Vec<String>),
    MemberOf(bool),
    PrincipalIn(Vec<i64>),
    PrincipalNotIn(Vec<i64>),
    PrincipalAny,
    PrincipalNone,
    VisibleToUser(i64),
    TypeaheadContains(Vec<String>),
    TypeaheadAllTerms(Vec<String>),
    CreatedAtFrom(String),
    CreatedAtTo(String, bool),
    UpdatedAtFrom(String),
    UpdatedAtTo(String, bool),
    LatestActivityFrom(String),
    LatestActivityTo(String, bool),
    ParentIn(Vec<i64>, bool),
    ParentNotIn(Vec<i64>),
    ParentAny,
    ParentNone,
    AncestorIn(Vec<i64>),
    AncestorNotIn(Vec<i64>),
    ProjectPhase {
        definition_id: Option<i64>,
        condition: ProjectPhaseCondition,
    },
    ProjectPhaseGate {
        definition_id: i64,
        gate: &'static str,
        condition: ProjectPhaseCondition,
    },
    UserAction {
        operator: ProjectUserActionOperator,
        values: Vec<String>,
        actions: Vec<UserActionDefinition>,
    },
    ProjectTypeFilter {
        column: ProjectTypeColumn,
        negated: bool,
        ids: Vec<i64>,
        include_null: bool,
    },
    WorkspaceAncestorFilter {
        workspace_type: &'static str,
        operator: WorkspaceAncestorOperator,
        ids: Vec<i64>,
    },
    AvailableProjectAttributes {
        negated: bool,
        ids: Vec<i64>,
    },
    AvailableCustomFieldsProjects {
        negated: bool,
        ids: Vec<i64>,
    },
    ProjectSpecificValues {
        ids: Vec<i64>,
    },
    TimeEntryAvailable,
    AllowedToProjectPermission(&'static str),
    AvailableParent {
        exclude_id: Option<i64>,
        workspace_types: Vec<String>,
    },
    WorkspaceType(&'static str),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceAncestorOperator {
    Equals,
    NotEquals,
    Any,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectTypeColumn {
    Type,
    Variant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectPhaseCondition {
    OnDate(String),
    Between {
        start: Option<String>,
        end: Option<String>,
    },
    None,
    Today,
    ThisWeek,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectUserActionOperator {
    Equals,
    NotEquals,
    EqualsAll,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserActionDefinition {
    pub id: String,
    pub permission: String,
    pub global: bool,
    pub module: Option<String>,
    pub grant_to_admin: bool,
    pub public: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QueryListFilters {
    pub project_id: Option<QueryIntegerOptionalFilter>,
    pub project_identifier: Option<QueryIdentifierFilter>,
    pub updated_at_from: Option<String>,
    pub updated_at_to: Option<String>,
    pub updated_at_to_end_of_day: bool,
    pub id: Option<QueryIdFilter>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryIntegerOptionalFilter {
    In(Vec<i64>),
    NotIn(Vec<i64>),
    Any,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryIdentifierFilter {
    In(Vec<String>),
    NotIn(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueryIdFilter {
    In(Vec<i64>),
    NotIn(Vec<i64>),
    GreaterOrEqual(i64),
    LessOrEqual(i64),
    Any,
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QueryCollectionView {
    pub elements: Vec<QueryDetailView>,
    pub filters_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ProjectFilterActorIds {
    pub principal_ids: Vec<i64>,
    pub visible_user_ids: Vec<i64>,
    pub visible_project_ids: Vec<i64>,
    pub visible_project_identifiers: Vec<String>,
    pub phase_definitions: Vec<(i64, String)>,
    pub phase_start_gates: Vec<(i64, String)>,
    pub phase_finish_gates: Vec<(i64, String)>,
    pub type_ids: Vec<i64>,
    pub type_variant_ids: Vec<i64>,
    pub viewer_is_admin: bool,
    pub available_project_attribute_ids: Vec<i64>,
    pub work_package_custom_field_ids: Vec<i64>,
    pub project_specific_value_custom_field_ids: Vec<i64>,
    pub role_ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListOrder {
    pub column: &'static str,
    pub descending: bool,
    pub parameter: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleView {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleListView {
    pub total: i64,
    pub elements: Vec<RoleView>,
    pub filters_json: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoleFilterSet {
    pub name: Option<RoleNameFilter>,
    pub type_filter: Option<RoleTypeFilter>,
    pub unit: Option<RoleUnitFilter>,
    pub grantable: Option<RoleGrantableFilter>,
    pub allows_becoming_assignee: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoleNameFilter {
    Contains(String),
    NotContains(String),
    Equals(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoleTypeFilter {
    /// true = global roles, false = project roles.
    Equals(bool),
    NotEquals(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoleUnitFilter {
    Project,
    ProjectUnfiltered,
    System,
    NotProject,
    NotSystem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoleGrantableFilter {
    Equals(bool),
    NotEquals(bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryRecord {
    pub id: i64,
    pub name: String,
    pub project_id: i64,
    pub project_name: String,
    pub assigned_to_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CategoryView {
    pub id: i64,
    pub name: String,
    pub project_id: i64,
    pub project_name: String,
    pub default_assignee: Option<(i64, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionRecord {
    pub id: i64,
    pub project_id: i64,
    pub project_name: String,
    pub name: String,
    pub description: String,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub status: Option<String>,
    pub sharing: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionView {
    pub id: i64,
    pub name: String,
    pub description: String,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub status: Option<String>,
    pub sharing: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub project_id: i64,
    pub project_name: String,
    pub can_manage_versions: bool,
    pub defining_project: Option<ProjectDetailView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionListView {
    pub total: i64,
    pub elements: Vec<VersionView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
    pub can_create: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VersionFilterSet {
    pub status: Option<VersionListFilter>,
    pub sharing: Option<VersionListFilter>,
    pub name: Option<VersionNameFilter>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionListFilter {
    Equals(Vec<String>),
    NotEquals(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VersionNameFilter {
    Equals(Vec<String>),
    NotEquals(Vec<String>),
    Contains(String),
    NotContains(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiPageRecord {
    pub id: i64,
    pub title: String,
    pub project_id: i64,
    pub project_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiPageView {
    pub id: i64,
    pub title: String,
    pub project: Option<ProjectDetailView>,
    pub attachments_total: i64,
    pub can_add_attachment: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewsRecord {
    pub id: i64,
    pub project_id: i64,
    pub project_name: String,
    pub author_id: i64,
    pub title: String,
    pub summary: String,
    pub description: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewsView {
    pub id: i64,
    pub title: String,
    pub summary: String,
    pub description: FormattedText,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub project_id: i64,
    pub project_name: String,
    pub author_id: i64,
    pub author_name: String,
    pub can_manage_news: bool,
    pub embedded_project: Option<ProjectDetailView>,
    pub embedded_author: Option<UserView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewsListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<NewsView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NewsFilterSet {
    pub project: Option<MemberListFilter>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembershipRecord {
    pub id: i64,
    pub project_id: Option<i64>,
    pub project_name: Option<String>,
    pub user_id: Option<i64>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembershipView {
    pub id: i64,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub project_id: Option<i64>,
    pub project_name: Option<String>,
    pub principal_id: Option<i64>,
    pub principal_name: Option<String>,
    pub roles: Vec<RoleView>,
    pub can_manage_members: bool,
    pub embedded_project: Option<ProjectDetailView>,
    pub embedded_principal: Option<UserView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MembershipListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<MembershipView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MemberFilterSet {
    pub project: Option<MemberProjectFilter>,
    pub principal: Option<MemberListFilter>,
    pub name: Option<MemberNameFilter>,
    pub any_name_attribute: Option<MemberNameFilter>,
    pub status: Option<MemberStatusFilter>,
    pub blocked: Option<bool>,
    pub group: Option<MemberListFilter>,
    pub group_hierarchy: Option<MemberListFilter>,
    pub user_format: String,
    pub allow_email: bool,
    pub entity_type: Option<MemberEntityTypeFilter>,
    pub entity_id: Option<MemberEntityIdFilter>,
    pub only_project_member: Option<bool>,
    pub also_project_member: Option<bool>,
    pub role: Option<MemberRoleFilter>,
    pub principal_type: Option<MemberPrincipalTypeFilter>,
    pub created_at_from: Option<String>,
    pub created_at_to: Option<String>,
    pub created_at_end_of_day_upper: bool,
    pub updated_at_from: Option<String>,
    pub updated_at_to: Option<String>,
    pub updated_at_end_of_day_upper: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberEntityTypeFilter {
    In(Vec<String>),
    NotIn(Vec<String>),
    Any,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberEntityIdFilter {
    In(Vec<i64>),
    NotIn(Vec<i64>),
    GreaterOrEqual(i64),
    LessOrEqual(i64),
    Any,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberRoleFilter {
    In(Vec<i64>),
    NotIn(Vec<i64>),
    Any,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberPrincipalTypeFilter {
    In(Vec<String>),
    NotIn(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberListOp {
    In,
    NotIn,
    Any,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberListFilter {
    pub op: MemberListOp,
    pub ids: Vec<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberProjectFilter {
    pub op: MemberListOp,
    pub ids: Vec<i64>,
    pub global: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MemberNameFilter {
    Equals(Vec<String>),
    NotEquals(Vec<String>),
    Contains(String),
    NotContains(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberStatusFilter {
    pub negated: bool,
    pub ids: Vec<i32>,
    pub has_null: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhaseDefinitionView {
    pub id: i64,
    pub name: String,
    pub start_gate: bool,
    pub start_gate_name: Option<String>,
    pub finish_gate: bool,
    pub finish_gate_name: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PhaseDefinitionListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<PhaseDefinitionView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectPhaseView {
    pub id: i64,
    pub name: String,
    pub active: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub definition_id: i64,
    pub definition_name: String,
    pub project_id: i64,
    pub project_name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthApplicationRecord {
    pub id: i64,
    pub name: String,
    pub uid: String,
    pub confidential: bool,
    pub scopes: String,
    pub redirect_uri: String,
    pub owner_type: Option<String>,
    pub owner_id: Option<i64>,
    pub owner_user_type: Option<String>,
    pub integration_type: Option<String>,
    pub integration_id: Option<i64>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuthApplicationView {
    pub id: i64,
    pub name: String,
    pub client_id: String,
    pub confidential: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub scopes: Vec<String>,
    pub redirect_uris: Vec<String>,
    pub owner: Option<(i64, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpTextRecord {
    pub id: i64,
    pub attribute_name: String,
    pub caption: Option<String>,
    pub scope: String,
    pub help_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpTextView {
    pub id: i64,
    pub attribute: String,
    pub caption: Option<String>,
    pub scope: String,
    pub help_text: FormattedText,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationRecord {
    pub id: i64,
    pub from_id: i64,
    pub from_subject: String,
    pub from_project_id: i64,
    pub to_id: i64,
    pub to_subject: String,
    pub relation_type: String,
    pub lag: Option<i32>,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationView {
    pub id: i64,
    pub name: String,
    pub relation_type: String,
    pub reverse_type: String,
    pub lag: Option<i32>,
    pub show_lag: bool,
    pub description: Option<String>,
    pub from_id: i64,
    pub from_subject: String,
    pub to_id: i64,
    pub to_subject: String,
    pub can_manage: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<RelationView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RelationDetailView {
    pub relation: RelationView,
    pub from: WorkPackageView,
    pub to: WorkPackageView,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RelationFilterSet {
    pub involved: Option<RelationIdFilter>,
    pub from: Option<RelationIdFilter>,
    pub to: Option<RelationIdFilter>,
    pub relation_type: Option<RelationTypeFilter>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelationIdFilter {
    Equals(Vec<i64>),
    NotEquals(Vec<i64>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RelationTypeFilter {
    Equals(Vec<String>),
    NotEquals(Vec<String>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkPackageRecord {
    pub id: i64,
    pub subject: String,
    pub description: Option<String>,
    pub project_id: i64,
    pub type_id: i64,
    pub status_id: i64,
    pub priority_id: i64,
    pub author_id: i64,
    pub assigned_to_id: Option<i64>,
    pub responsible_id: Option<i64>,
    pub category_id: Option<i64>,
    pub lock_version: i32,
    pub schedule_manually: bool,
    pub start_date: Option<String>,
    pub due_date: Option<String>,
    pub derived_start_date: Option<String>,
    pub derived_due_date: Option<String>,
    pub duration: Option<i32>,
    pub estimated_hours: Option<f64>,
    pub derived_estimated_hours: Option<f64>,
    pub remaining_hours: Option<f64>,
    pub derived_remaining_hours: Option<f64>,
    pub done_ratio: Option<i32>,
    pub derived_done_ratio: Option<i32>,
    pub ignore_non_working_days: bool,
    pub parent_id: Option<i64>,
    pub position: Option<i32>,
    pub story_points: Option<f64>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkPackageChild {
    pub id: i64,
    pub subject: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkPackageWatchersView {
    pub work_package_id: i64,
    pub elements: Vec<UserView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkPackageAttachmentsView {
    pub work_package_id: i64,
    pub total: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkPackageRevisionsView {
    pub work_package_id: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct JournalWorkPackageData {
    pub type_id: Option<i64>,
    pub project_id: Option<i64>,
    pub subject: Option<String>,
    pub description: Option<String>,
    pub due_date: Option<String>,
    pub status_id: Option<i64>,
    pub assigned_to_id: Option<i64>,
    pub priority_id: Option<i64>,
    pub author_id: Option<i64>,
    pub done_ratio: Option<i32>,
    pub estimated_hours: Option<f64>,
    pub start_date: Option<String>,
    pub parent_id: Option<i64>,
    pub schedule_manually: Option<bool>,
    pub duration: Option<i32>,
    pub ignore_non_working_days: Option<bool>,
    pub remaining_hours: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityJournalTarget {
    pub project_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkPackageJournalRecord {
    pub id: i64,
    pub work_package_id: i64,
    pub user_id: i64,
    pub version: i32,
    pub notes: Option<String>,
    pub restricted: bool,
    pub cause: Option<serde_json::Value>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub data: Option<JournalWorkPackageData>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingCauseRecord {
    pub title: String,
    pub formatted_start_time: Option<String>,
    pub agenda_item_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityDetailView {
    pub format: &'static str,
    pub raw: String,
    pub html: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityView {
    pub id: i64,
    pub activity_type: &'static str,
    pub comment_raw: String,
    pub comment_html: String,
    pub version: i32,
    pub internal: bool,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub details: Vec<ActivityDetailView>,
    pub work_package_id: i64,
    pub work_package_subject: String,
    pub user_id: i64,
    pub can_add_attachment: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkPackageActivitiesView {
    pub work_package_id: i64,
    pub elements: Vec<ActivityView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ActivityShowView {
    pub activity: ActivityView,
    pub work_package: WorkPackageView,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrincipalFilterCondition {
    NameEquals(Vec<String>),
    NameNotEquals(Vec<String>),
    NameContains(String),
    NameNotContains(String),
    AnyNameContains(String),
    AnyNameNotContains(String),
    IdIn(Vec<i64>),
    IdNotIn(Vec<i64>),
    TypeIn(Vec<String>),
    TypeNotIn(Vec<String>),
    StatusIn(Vec<i64>),
    StatusNotIn(Vec<i64>),
    MemberIn(Vec<i64>),
    MemberNotIn(Vec<i64>),
    MemberAny,
    AccessIn(Vec<i64>),
    AccessNotIn(Vec<i64>),
    AccessAny,
    InvitableIn(Vec<i64>),
    InvitableNotIn(Vec<i64>),
    MentionableWorkPackageIn(Vec<i64>, bool),
    InternalMentionableIn(i64, bool),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrincipalFilterSet {
    pub conditions: Vec<PrincipalFilterCondition>,
    pub runtime_error: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkPackageAvailableAssigneesView {
    pub elements: Vec<UserView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeEntryListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub filters_json: String,
    pub sort_json: Option<String>,
    pub can_create: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimeEntriesActivityView {
    pub id: i64,
    pub name: String,
    pub position: Option<i32>,
    pub is_default: bool,
    pub projects: Vec<ProjectDetailView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct QueryAvailableProjectsView {
    pub total: i64,
    pub elements: Vec<ProjectDetailView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProjectAvailableAssigneesView {
    pub elements: Vec<UserView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkPackageAvailableWatchersView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<UserView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WorkPackageView {
    pub record: WorkPackageRecord,
    pub description: FormattedText,
    pub is_milestone: bool,
    pub type_name: String,
    pub type_view: TypeView,
    pub priority_view: PriorityView,
    pub project_view: ProjectDetailView,
    pub status_view: StatusView,
    pub author_view: UserView,
    pub assignee_view: Option<UserView>,
    pub responsible_view: Option<UserView>,
    pub target_versions: Vec<VersionView>,
    pub observed_versions: Vec<VersionView>,
    pub labels: Vec<LabelView>,
    pub relations: Vec<RelationView>,
    pub attachments_total: i64,
    pub enabled_modules: Vec<String>,
    pub any_phase_active: bool,
    pub can_view_project_phases: bool,
    pub can_manage_project_versions: bool,
    pub can_update: bool,
    pub can_delete: bool,
    pub can_move: bool,
    pub can_copy: bool,
    pub can_export: bool,
    pub can_configure_form: bool,
    pub can_add_attachment: bool,
    pub can_view_watchers: bool,
    pub can_add_watchers: bool,
    pub can_delete_watchers: bool,
    pub can_manage_relations: bool,
    pub can_manage_subtasks: bool,
    pub can_add_comment: bool,
    pub can_view_file_links: bool,
    pub can_manage_file_links: bool,
    pub can_view_meetings: bool,
    pub children: Vec<WorkPackageChild>,
    pub parent: Option<WorkPackageChild>,
    pub ancestors: Vec<WorkPackageChild>,
    pub viewer_id: i64,
    pub viewer_is_admin: bool,
    pub hours_per_day: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrincipalListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<UserView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupView {
    pub id: i64,
    pub name: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<GroupView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceholderUserView {
    pub id: i64,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaceholderUserListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<PlaceholderUserView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelNameFilter {
    pub negated: bool,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelView {
    pub id: i64,
    pub name: String,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<LabelView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLabelsView {
    pub project_id: i64,
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<LabelView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityIdentifier {
    pub action: String,
    pub principal_id: i64,
    pub context_id: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapabilityFilterCondition {
    PrincipalIn { ids: Vec<i64>, include_null: bool },
    PrincipalNotIn(Vec<i64>),
    PrincipalGreaterOrEqual(i64),
    PrincipalLessOrEqual(i64),
    PrincipalAny,
    PrincipalNone,
    ContextIn(Vec<Option<i64>>),
    ContextNotIn(Vec<Option<i64>>),
    ActionIn(Vec<String>),
    ActionNotIn(Vec<String>),
    IdIn(Vec<CapabilityIdentifier>),
    IdNotIn(Vec<CapabilityIdentifier>),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CapabilityFilterSet {
    pub conditions: Vec<CapabilityFilterCondition>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityRecord {
    pub action: String,
    pub principal_id: i64,
    pub context_id: Option<i64>,
    pub context_name: Option<String>,
    pub workspace_type: Option<String>,
    pub principal_type: String,
    pub principal_firstname: String,
    pub principal_lastname: String,
    pub principal_login: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityView {
    pub id: String,
    pub action: String,
    pub principal_id: i64,
    pub principal_type: String,
    pub principal_title: String,
    pub context_id: Option<i64>,
    pub context_title: String,
    pub workspace_type: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilitySelect {
    Default,
    Total,
    Star,
    ElementsId,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<CapabilityView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
    pub select: CapabilitySelect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<UserView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectListView {
    pub total: i64,
    pub page: i64,
    pub page_size: i64,
    pub elements: Vec<ProjectDetailView>,
    pub filters_json: String,
    pub sort_json: Option<String>,
}

#[async_trait]
pub trait StatusRepository: Send + Sync {
    async fn anonymous_user(&self) -> Result<Option<UserRecord>, RepoError>;
    async fn find_user_by_login(&self, login: &str) -> Result<Option<UserRecord>, RepoError>;
    async fn user_has_view_work_packages_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError>;
    async fn user_has_view_work_package(&self, user: &UserRecord) -> Result<bool, RepoError>;
    async fn list_statuses(&self) -> Result<Vec<StatusRecord>, RepoError>;
    async fn find_status(&self, id: i64) -> Result<Option<StatusRecord>, RepoError>;
    async fn instance_settings(&self) -> Result<InstanceSettings, RepoError>;
    async fn user_profile(&self, id: i64) -> Result<Option<UserProfile>, RepoError>;
    async fn visible_user_profile(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<UserProfile>, RepoError>;
    async fn user_can_view_members_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError>;
    async fn user_has_types_permission_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError>;
    async fn list_types(&self) -> Result<Vec<TypeView>, RepoError>;
    async fn filter_principal_ids(
        &self,
        viewer: &UserRecord,
        project_id: Option<i64>,
        user_only: bool,
    ) -> Result<Vec<i64>, RepoError>;
    async fn can_view_work_package_watchers(
        &self,
        viewer: &UserRecord,
        project_id: Option<i64>,
    ) -> Result<bool, RepoError>;
    async fn group_member_user_ids(&self, group_ids: &[i64]) -> Result<Vec<i64>, RepoError>;
    async fn assigned_role_ids(&self) -> Result<Vec<i64>, RepoError>;
    async fn role_member_user_ids(
        &self,
        role_ids: &[i64],
        project_id: Option<i64>,
    ) -> Result<Vec<i64>, RepoError>;
    async fn user_group_ids(&self, user_ids: &[i64]) -> Result<Vec<i64>, RepoError>;
    async fn shareable_principal_ids(&self, viewer: &UserRecord) -> Result<Vec<i64>, RepoError>;
    async fn projects_allowed_to_permission(
        &self,
        viewer: &UserRecord,
        permission: &str,
    ) -> Result<Vec<i64>, RepoError>;
    async fn find_type(&self, id: i64) -> Result<Option<TypeView>, RepoError>;
    async fn list_priorities(&self) -> Result<Vec<PriorityView>, RepoError>;
    async fn find_priority(&self, id: i64) -> Result<Option<PriorityView>, RepoError>;
    async fn visible_project_detail_record(
        &self,
        viewer: &UserRecord,
        key: &str,
    ) -> Result<Option<ProjectRecord>, RepoError>;
    async fn project_permissions(
        &self,
        viewer: &UserRecord,
        project_id: i64,
    ) -> Result<Vec<String>, RepoError>;
    async fn work_package_permissions(
        &self,
        viewer: &UserRecord,
        project_id: i64,
        work_package_id: i64,
    ) -> Result<Vec<String>, RepoError>;
    async fn user_has_view_meetings_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError>;
    async fn configuration_settings(&self) -> Result<ConfigurationSettingsRecord, RepoError>;
    async fn user_preferences_record(
        &self,
        user_id: i64,
    ) -> Result<UserPreferencesRecord, RepoError>;
    async fn list_users_page(
        &self,
        filters: &[UserListFilter],
        orders: &[ListOrder],
        user_format: &str,
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<UserProfile>), RepoError>;
    async fn list_projects_page(
        &self,
        viewer: &UserRecord,
        filters: &[ProjectListFilter],
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<ProjectRecord>), RepoError>;
    async fn project_filter_actor_ids(
        &self,
        viewer: &UserRecord,
    ) -> Result<ProjectFilterActorIds, RepoError>;
    async fn list_roles(&self, filters: &RoleFilterSet) -> Result<Vec<RoleView>, RepoError>;
    async fn find_role(&self, id: i64) -> Result<Option<RoleView>, RepoError>;
    async fn find_category(&self, id: i64) -> Result<Option<CategoryRecord>, RepoError>;
    async fn list_versions(
        &self,
        viewer: &UserRecord,
        filters: &VersionFilterSet,
        orders: &[ListOrder],
    ) -> Result<Vec<VersionRecord>, RepoError>;
    async fn find_visible_version(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<VersionRecord>, RepoError>;
    async fn user_can_manage_versions_in_any_project(
        &self,
        user: &UserRecord,
    ) -> Result<bool, RepoError>;
    async fn find_visible_wiki_page(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<WikiPageRecord>, RepoError>;
    async fn count_attachments_for(
        &self,
        container_type: &str,
        container_id: i64,
    ) -> Result<i64, RepoError>;
    async fn list_news_page(
        &self,
        viewer: &UserRecord,
        filters: &NewsFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<NewsRecord>), RepoError>;
    async fn find_visible_news(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<NewsRecord>, RepoError>;
    async fn list_memberships_page(
        &self,
        viewer: &UserRecord,
        filters: &MemberFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<MembershipRecord>), RepoError>;
    async fn membership_filter_principals(
        &self,
        viewer: &UserRecord,
    ) -> Result<(Vec<i64>, bool), RepoError>;
    async fn find_visible_membership(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<MembershipRecord>, RepoError>;
    async fn list_member_roles(&self, member_id: i64) -> Result<Vec<RoleView>, RepoError>;
    async fn user_has_project_permission_in_any_project(
        &self,
        user: &UserRecord,
        permissions: &[&str],
    ) -> Result<bool, RepoError>;
    async fn user_has_project_module_permission_in_any_project(
        &self,
        user: &UserRecord,
        permissions: &[&str],
        module_name: &str,
    ) -> Result<bool, RepoError>;
    async fn list_phase_definitions(&self) -> Result<Vec<PhaseDefinitionView>, RepoError>;
    async fn find_phase_definition(
        &self,
        id: i64,
    ) -> Result<Option<PhaseDefinitionView>, RepoError>;
    async fn find_visible_project_phase(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<ProjectPhaseView>, RepoError>;
    async fn find_oauth_application(
        &self,
        id: i64,
    ) -> Result<Option<OAuthApplicationRecord>, RepoError>;
    async fn list_visible_help_texts(
        &self,
        viewer: &UserRecord,
    ) -> Result<Vec<HelpTextRecord>, RepoError>;
    async fn find_visible_help_text(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<HelpTextRecord>, RepoError>;
    async fn list_relations_page(
        &self,
        viewer: &UserRecord,
        filters: &RelationFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<RelationRecord>), RepoError>;
    async fn find_visible_relation(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<RelationRecord>, RepoError>;
    async fn list_labels_page(
        &self,
        name_filter: Option<&LabelNameFilter>,
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<LabelView>), RepoError>;
    async fn list_project_labels_page(
        &self,
        project_id: i64,
        name_filter: Option<&LabelNameFilter>,
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<LabelView>), RepoError>;
    async fn find_label(&self, id: i64) -> Result<Option<LabelView>, RepoError>;
    async fn list_capabilities_page(
        &self,
        viewer: &UserRecord,
        filters: &CapabilityFilterSet,
        actions: &[UserActionDefinition],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<CapabilityRecord>), RepoError>;
    async fn visible_project_member_user_ids(
        &self,
        viewer: &UserRecord,
    ) -> Result<Vec<i64>, RepoError>;
    async fn visible_principal_ids(&self, viewer: &UserRecord) -> Result<Vec<i64>, RepoError>;
    async fn shared_time_entry_activity_ids(&self) -> Result<Vec<i64>, RepoError>;
    #[allow(clippy::too_many_arguments)]
    async fn list_principals_page(
        &self,
        viewer: &UserRecord,
        filters: &PrincipalFilterSet,
        orders: &[ListOrder],
        user_format: &str,
        include_email: bool,
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<UserProfile>), RepoError>;
    async fn find_visible_work_package(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<WorkPackageRecord>, RepoError>;
    async fn list_visible_work_package_children(
        &self,
        viewer: &UserRecord,
        parent_id: i64,
    ) -> Result<Vec<WorkPackageChild>, RepoError>;
    async fn list_visible_work_package_ancestors(
        &self,
        viewer: &UserRecord,
        work_package_id: i64,
    ) -> Result<Vec<WorkPackageChild>, RepoError>;
    async fn list_work_package_watcher_profiles(
        &self,
        work_package_id: i64,
    ) -> Result<Vec<UserProfile>, RepoError>;
    async fn list_possible_assignee_profiles(
        &self,
        work_package_id: i64,
        project_id: i64,
        filters: &PrincipalFilterSet,
        orders: &[ListOrder],
        user_format: &str,
        include_email: bool,
    ) -> Result<Vec<UserProfile>, RepoError>;
    async fn list_possible_assignee_profiles_for_project(
        &self,
        project_id: i64,
        filters: &PrincipalFilterSet,
        orders: &[ListOrder],
        user_format: &str,
        include_email: bool,
    ) -> Result<Vec<UserProfile>, RepoError>;
    async fn list_visible_work_package_ids_subset(
        &self,
        viewer: &UserRecord,
        ids: &[i64],
    ) -> Result<Vec<i64>, RepoError>;
    async fn list_visible_message_ids_subset(
        &self,
        viewer: &UserRecord,
        ids: &[i64],
    ) -> Result<Vec<i64>, RepoError>;
    async fn user_has_any_visible_work_package(
        &self,
        viewer: &UserRecord,
    ) -> Result<bool, RepoError>;
    async fn list_projects_with_visible_work_packages(
        &self,
        viewer: &UserRecord,
    ) -> Result<Vec<i64>, RepoError>;
    async fn find_shared_time_entry_activity(
        &self,
        id: i64,
    ) -> Result<Option<TimeEntryActivityRecord>, RepoError>;
    async fn user_can_access_time_entries_activity(
        &self,
        viewer: &UserRecord,
    ) -> Result<bool, RepoError>;
    async fn user_can_list_time_entry_available_projects(
        &self,
        viewer: &UserRecord,
    ) -> Result<bool, RepoError>;
    async fn user_has_project_permission_with_module_in_any_project(
        &self,
        user: &UserRecord,
        permissions: &[&str],
        module: &str,
    ) -> Result<bool, RepoError>;
    async fn user_has_global_permission(
        &self,
        viewer: &UserRecord,
        permission: &str,
    ) -> Result<bool, RepoError>;
    async fn project_exists(&self, id: i64) -> Result<bool, RepoError>;
    async fn user_has_work_package_permission_in_project(
        &self,
        viewer: &UserRecord,
        project_id: i64,
        permission: &str,
    ) -> Result<bool, RepoError>;
    async fn user_has_work_package_permission_in_any_project(
        &self,
        user: &UserRecord,
        permission: &str,
    ) -> Result<bool, RepoError>;
    async fn work_package_sums(&self, ids: &[i64]) -> Result<WorkPackageAggregate, RepoError>;
    async fn work_package_group_aggregates(
        &self,
        ids: &[i64],
        group_by: &str,
    ) -> Result<Vec<WorkPackageGroupAggregate>, RepoError>;
    async fn cost_currency_settings(&self) -> Result<(String, String), RepoError>;
    async fn user_has_visible_work_package_in_project(
        &self,
        viewer: &UserRecord,
        project_id: i64,
    ) -> Result<bool, RepoError>;
    async fn user_has_work_package_share(
        &self,
        viewer: &UserRecord,
        project_id: Option<i64>,
    ) -> Result<bool, RepoError>;
    async fn list_visible_subproject_ids(
        &self,
        _viewer: &UserRecord,
        _project_id: i64,
    ) -> Result<Vec<i64>, RepoError> {
        Ok(Vec::new())
    }
    async fn list_visible_grid_ids(&self, viewer: &UserRecord) -> Result<Vec<i64>, RepoError>;
    async fn list_grid_attachment_ids(&self, grid_id: i64) -> Result<Vec<i64>, RepoError>;
    async fn attachment_visible(
        &self,
        viewer: &UserRecord,
        attachment_id: i64,
    ) -> Result<bool, RepoError>;
    #[allow(clippy::too_many_arguments)]
    async fn query_work_package_ids(
        &self,
        viewer: &UserRecord,
        query_id: i64,
        project_id: Option<i64>,
        include_subprojects: bool,
        filters: &QueryExecutionFilters,
        sorts: &[(String, String)],
        limit: Option<i64>,
    ) -> Result<Vec<i64>, RepoError>;
    async fn project_workspace_type(&self, id: i64) -> Result<Option<String>, RepoError>;
    async fn project_enabled_internal_comments(&self, id: i64) -> Result<Option<bool>, RepoError>;
    async fn list_enabled_types(&self, project_id: i64) -> Result<Vec<TypeView>, RepoError>;
    async fn list_categories_for_project(
        &self,
        project_id: i64,
    ) -> Result<Vec<CategoryRecord>, RepoError>;
    async fn list_project_shared_versions(
        &self,
        project_id: i64,
    ) -> Result<Vec<VersionRecord>, RepoError>;
    async fn list_project_shared_versions_filtered(
        &self,
        project_id: i64,
        _filters: &VersionFilterSet,
        _orders: &[ListOrder],
    ) -> Result<Vec<VersionRecord>, RepoError> {
        self.list_project_shared_versions(project_id).await
    }
    async fn working_days(&self) -> Result<Vec<i64>, RepoError>;
    async fn list_days(
        &self,
        from: Option<String>,
        to: Option<String>,
    ) -> Result<Vec<DayRecord>, RepoError>;
    async fn find_day(&self, date: String) -> Result<Option<DayRecord>, RepoError>;
    async fn find_user_working_hours(
        &self,
        user_id: i64,
        id: i64,
    ) -> Result<Option<UserWorkingHoursRecord>, RepoError>;
    async fn find_user_non_working_time(
        &self,
        user_id: i64,
        id: i64,
    ) -> Result<Option<UserNonWorkingTimeRecord>, RepoError>;
    async fn list_non_working_days(&self) -> Result<Vec<NonWorkingDayRecord>, RepoError>;
    async fn find_non_working_day(
        &self,
        date: &str,
    ) -> Result<Option<NonWorkingDayRecord>, RepoError>;
    async fn list_visible_views_page(
        &self,
        viewer: &UserRecord,
        filters: &ViewFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<ViewListRecord>), RepoError>;
    async fn list_visible_shares_page(
        &self,
        viewer: &UserRecord,
        filters: &MemberFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<ShareListRecord>), RepoError>;
    async fn user_can_view_time_entry_schema(&self, viewer: &UserRecord)
        -> Result<bool, RepoError>;
    async fn list_projects_visible_with_activated_time_activity(
        &self,
        viewer: &UserRecord,
        activity_id: i64,
        activity_active: bool,
    ) -> Result<Vec<i64>, RepoError>;
    #[allow(clippy::too_many_arguments)]
    async fn list_available_watcher_profiles(
        &self,
        work_package_id: i64,
        project_id: i64,
        public: bool,
        filters: &[UserListFilter],
        orders: &[ListOrder],
        user_format: &str,
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<UserProfile>), RepoError>;
    async fn list_work_package_journals(
        &self,
        work_package_id: i64,
    ) -> Result<Vec<WorkPackageJournalRecord>, RepoError>;
    async fn list_journal_label_names(&self, journal_id: i64) -> Result<Vec<String>, RepoError>;
    async fn find_meeting_cause_info(
        &self,
        meeting_id: i64,
        work_package_id: i64,
    ) -> Result<Option<MeetingCauseRecord>, RepoError>;
    async fn find_work_package_activity_journal(
        &self,
        journal_id: i64,
    ) -> Result<Option<WorkPackageJournalRecord>, RepoError>;
    async fn find_non_work_package_activity_journal(
        &self,
        _journal_id: i64,
    ) -> Result<Option<ActivityJournalTarget>, RepoError> {
        Ok(None)
    }
    async fn project_enabled_modules(&self, project_id: i64) -> Result<Vec<String>, RepoError>;
    async fn project_has_active_phase(&self, project_id: i64) -> Result<bool, RepoError>;
    async fn list_work_package_versions(
        &self,
        work_package_id: i64,
        kind: &str,
    ) -> Result<Vec<VersionRecord>, RepoError>;
    async fn list_work_package_labels(
        &self,
        work_package_id: i64,
    ) -> Result<Vec<LabelView>, RepoError>;
    async fn list_relations_for_work_package(
        &self,
        viewer: &UserRecord,
        work_package_id: i64,
    ) -> Result<Vec<RelationRecord>, RepoError>;
    async fn list_groups_page(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<GroupView>), RepoError>;
    async fn find_group(&self, id: i64) -> Result<Option<GroupView>, RepoError>;
    async fn list_placeholder_users_page(
        &self,
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<PlaceholderUserView>), RepoError>;
    async fn find_placeholder_user(
        &self,
        id: i64,
    ) -> Result<Option<PlaceholderUserView>, RepoError>;
    async fn find_query_record(&self, id: i64) -> Result<Option<QueryRecord>, RepoError>;
    async fn list_visible_queries(
        &self,
        viewer: &UserRecord,
        filters: &QueryListFilters,
    ) -> Result<Vec<QueryRecord>, RepoError>;
    async fn find_visible_share(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<ShareListRecord>, RepoError>;
    async fn find_visible_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<ViewListRecord>, RepoError>;
    async fn list_visible_meetings_page(
        &self,
        viewer: &UserRecord,
        filters: &MeetingListFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<MeetingRecord>), RepoError>;
    async fn find_visible_meeting(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<MeetingRecord>, RepoError>;
    async fn list_meeting_participant_ids(&self, meeting_id: i64) -> Result<Vec<i64>, RepoError>;
    async fn list_visible_recurring_meetings_page(
        &self,
        viewer: &UserRecord,
        filters: &RecurringMeetingFilterSet,
        orders: &[ListOrder],
        limit: i64,
        offset: i64,
    ) -> Result<(i64, Vec<RecurringMeetingRecord>), RepoError>;
    async fn find_visible_recurring_meeting(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<RecurringMeetingRecord>, RepoError>;
    async fn list_recurring_meeting_occurrences(
        &self,
        recurring_meeting_id: i64,
        cancelled: bool,
    ) -> Result<Vec<MeetingOccurrenceRecord>, RepoError>;
    async fn list_recurring_meeting_past_occurrences(
        &self,
        recurring_meeting_id: i64,
    ) -> Result<Vec<MeetingOccurrenceRecord>, RepoError>;
    async fn list_recurring_meeting_upcoming_occurrences(
        &self,
        recurring_meeting_id: i64,
        limit: i64,
    ) -> Result<Vec<MeetingOccurrenceRecord>, RepoError>;
    async fn find_visible_meeting_section(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<MeetingSectionRecord>, RepoError>;
    async fn list_meeting_sections_for_meeting(
        &self,
        meeting: &MeetingRecord,
    ) -> Result<Vec<MeetingSectionRecord>, RepoError>;
    async fn find_meeting_section_record(
        &self,
        id: i64,
    ) -> Result<Option<MeetingSectionRecord>, RepoError>;
    async fn find_visible_meeting_agenda_item(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<MeetingAgendaItemRecord>, RepoError>;
    async fn find_meeting_agenda_item_in_meeting(
        &self,
        meeting: &MeetingRecord,
        item_id: i64,
    ) -> Result<Option<MeetingAgendaItemRecord>, RepoError>;
    async fn list_meeting_agenda_items_for_meeting(
        &self,
        meeting: &MeetingRecord,
    ) -> Result<Vec<MeetingAgendaItemRecord>, RepoError>;
    async fn list_visible_meeting_agenda_items_by_work_package(
        &self,
        viewer: &UserRecord,
        work_package_id: i64,
    ) -> Result<Vec<MeetingAgendaItemRecord>, RepoError>;
    async fn list_meeting_outcomes_for_item(
        &self,
        item_id: i64,
    ) -> Result<Vec<MeetingOutcomeRecord>, RepoError>;
    async fn find_meeting_outcome_in_item(
        &self,
        item_id: i64,
        outcome_id: i64,
    ) -> Result<Option<MeetingOutcomeRecord>, RepoError>;
    async fn find_visible_meeting_outcome(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<Option<MeetingOutcomeRecord>, RepoError>;
    async fn list_user_working_hours(
        &self,
        user_id: i64,
    ) -> Result<Vec<UserWorkingHoursRecord>, RepoError>;
    async fn list_user_non_working_times(
        &self,
        user_id: i64,
        year: Option<i32>,
    ) -> Result<Vec<UserNonWorkingTimeRecord>, RepoError>;
}

/// Authentication settings loaded from the OpenProject settings table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthSettings {
    pub api_tokens_enabled: bool,
    pub hashed_token_pepper: Option<String>,
    pub session_cookie_name: String,
    pub session_ttl_enabled: bool,
    pub session_ttl_minutes: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRecord {
    pub user_id: Option<i64>,
    pub updated_at_epoch: Option<i64>,
    pub user: Option<UserRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionAuthOutcome {
    Authenticated(UserRecord),
    Missing,
    Expired,
    UnknownUser,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PasswordUser {
    pub user: UserRecord,
    pub password_hash: String,
    pub force_password_change: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoginOutcome {
    Success {
        cookie_value: String,
        user: UserRecord,
    },
    InvalidCredentials,
    PasswordChangeRequired,
    InactiveAccount,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenLookup {
    /// No unexpired API token matched the presented value.
    NotFound,
    /// Token row matched; the associated User row may be absent (deleted or unknown).
    UserRow(Option<UserRecord>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenAuthOutcome {
    Authenticated(UserRecord),
    InvalidToken,
    UnknownUser,
    InactiveUser,
}

#[async_trait]
pub trait AuthRepository: Send + Sync {
    async fn auth_settings(&self) -> Result<AuthSettings, RepoError>;
    async fn find_token_user(
        &self,
        modern_hash: &str,
        legacy_hash: Option<&str>,
    ) -> Result<TokenLookup, RepoError>;
    async fn find_session(&self, session_id: &str) -> Result<Option<SessionRecord>, RepoError>;
    async fn find_password_user(&self, login: &str) -> Result<Option<PasswordUser>, RepoError>;
    async fn create_session(
        &self,
        session_id: &str,
        user_id: i64,
        data: &str,
    ) -> Result<(), RepoError>;
    async fn delete_session(&self, session_id: &str) -> Result<(), RepoError>;
}

type HmacSha256 = Hmac<Sha256>;

fn marshal_fixnum(value: i64) -> Vec<u8> {
    if value == 0 {
        return vec![0];
    }
    if value > 0 && value < 123 {
        return vec![(value + 5) as u8];
    }
    if value < 0 && value > -124 {
        return vec![(value - 5) as i8 as u8];
    }
    let negative = value < 0;
    let mut n = value.unsigned_abs();
    let mut bytes = Vec::new();
    while n > 0 {
        bytes.push((n & 0xff) as u8);
        n >>= 8;
    }
    let mut out = Vec::with_capacity(bytes.len() + 1);
    let len = bytes.len() as u8;
    out.push(if negative {
        256u16.wrapping_sub(len as u16) as u8
    } else {
        len
    });
    out.extend_from_slice(&bytes);
    out
}

/// Convert Unix epoch seconds into UTC (year, month, day, hour, minute, second).
fn utc_components(epoch_secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = epoch_secs.div_euclid(86_400);
    let secs = epoch_secs.rem_euclid(86_400);
    let hour = (secs / 3600) as u32;
    let minute = ((secs % 3600) / 60) as u32;
    let second = (secs % 60) as u32;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = if month <= 2 { y + 1 } else { y };
    (year, month, day, hour, minute, second)
}

/// Extract a named cookie value from an HTTP Cookie header.
pub fn extract_cookie(header: &str, name: &str) -> Option<String> {
    for part in header.split(';') {
        let part = part.trim();
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        if key.trim() == name {
            let value = value.trim();
            let value = value
                .strip_prefix('"')
                .and_then(|inner| inner.strip_suffix('"'))
                .unwrap_or(value);
            if !value.is_empty() {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// API token authentication mirroring Token::API / HashedToken / Expirable
/// and User.find_by_api_key in OpenProject v18.0.2.
pub struct AuthService<R> {
    repo: R,
    legacy_secret_key_base: Option<String>,
}

impl<R: AuthRepository> AuthService<R> {
    pub fn new(repo: R, legacy_secret_key_base: Option<String>) -> Self {
        Self {
            repo,
            legacy_secret_key_base,
        }
    }

    pub fn modern_token_hash(pepper: &str, plaintext: &str) -> String {
        let mut mac = HmacSha256::new_from_slice(pepper.as_bytes())
            .expect("HMAC-SHA256 accepts keys of any length");
        mac.update(plaintext.as_bytes());
        hex::encode(mac.finalize().into_bytes())
    }

    pub fn legacy_token_hash(secret_key_base: &str, plaintext: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(plaintext.as_bytes());
        hasher.update(secret_key_base.as_bytes());
        hex::encode(hasher.finalize())
    }

    /// Authenticate a Rails/OpenProject ActiveRecord session cookie.
    /// Mirrors Warden Session strategy + Sessions::SqlBypass lookup:
    /// private_id = "2::" + SHA256(cookie_value), TTL from settings.
    pub async fn authenticate_session_cookie(
        &self,
        cookie_header: Option<&str>,
    ) -> Result<SessionAuthOutcome, ApiError> {
        let Some(cookie_header) = cookie_header else {
            return Ok(SessionAuthOutcome::Missing);
        };
        let settings = self
            .repo
            .auth_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let cookie_name = if settings.session_cookie_name.is_empty() {
            "_open_project_session"
        } else {
            settings.session_cookie_name.as_str()
        };
        let Some(cookie_value) = extract_cookie(cookie_header, cookie_name) else {
            return Ok(SessionAuthOutcome::Missing);
        };
        let mut hasher = Sha256::new();
        hasher.update(cookie_value.as_bytes());
        let private_id = format!("2::{}", hex::encode(hasher.finalize()));
        let Some(record) = self
            .repo
            .find_session(&private_id)
            .await
            .map_err(|_| ApiError::internal())?
        else {
            return Ok(SessionAuthOutcome::Missing);
        };
        if settings.session_ttl_enabled && settings.session_ttl_minutes >= 5 {
            let now_epoch = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|duration| duration.as_secs() as i64)
                .unwrap_or(0);
            match record.updated_at_epoch {
                Some(updated) if updated + settings.session_ttl_minutes * 60 >= now_epoch => {}
                _ => return Ok(SessionAuthOutcome::Expired),
            }
        }
        let Some(user_id) = record.user_id else {
            return Ok(SessionAuthOutcome::Missing);
        };
        match record.user {
            Some(user) if user.id == user_id && !user.is_deleted() => {
                Ok(SessionAuthOutcome::Authenticated(user))
            }
            _ => Ok(SessionAuthOutcome::UnknownUser),
        }
    }

    pub fn session_private_id(cookie_value: &str) -> String {
        let mut hasher = Sha256::new();
        hasher.update(cookie_value.as_bytes());
        format!("2::{}", hex::encode(hasher.finalize()))
    }

    /// Encode a minimal Rails/OpenProject Marshal session hash:
    /// {"user_id" => Integer, "updated_at" => Time.utc(...)}
    pub fn marshal_session_bytes(user_id: i64, epoch_secs: i64) -> Vec<u8> {
        let (year, month, day, hour, minute, second) = utc_components(epoch_secs);
        let word1: u32 =
            0xC000_0000 | (((year - 1900) as u32) << 14) | ((month - 1) << 10) | (day << 5) | hour;
        let word2: u32 = (minute << 26) | (second << 20);
        let mut out = Vec::new();
        out.extend_from_slice(&[0x04, 0x08, 0x7b, 0x07]);
        out.extend_from_slice(&[0x49, 0x22, 0x0c]);
        out.extend_from_slice(b"user_id");
        out.extend_from_slice(&[0x06, 0x3a, 0x06, 0x45, 0x54, 0x69]);
        out.extend_from_slice(&marshal_fixnum(user_id));
        out.extend_from_slice(&[0x49, 0x22, 0x0f]);
        out.extend_from_slice(b"updated_at");
        out.extend_from_slice(&[0x06, 0x3b, 0x00, 0x54]);
        out.extend_from_slice(&[0x49, 0x75, 0x3a, 0x09]);
        out.extend_from_slice(b"Time");
        out.push(0x0d);
        out.extend_from_slice(&word1.to_le_bytes());
        out.extend_from_slice(&word2.to_le_bytes());
        out.extend_from_slice(&[0x06, 0x3a, 0x09]);
        out.extend_from_slice(b"zone");
        out.extend_from_slice(&[0x49, 0x22, 0x08]);
        out.extend_from_slice(b"UTC");
        out.extend_from_slice(&[0x06, 0x3b, 0x00, 0x46]);
        out
    }

    pub fn marshal_session_data(user_id: i64, epoch_secs: i64) -> String {
        base64::engine::general_purpose::STANDARD
            .encode(Self::marshal_session_bytes(user_id, epoch_secs))
    }

    pub async fn login(&self, login: &str, password: &str) -> Result<LoginOutcome, ApiError> {
        let Some(record) = self
            .repo
            .find_password_user(login)
            .await
            .map_err(|_| ApiError::internal())?
        else {
            return Ok(LoginOutcome::InvalidCredentials);
        };
        let valid = bcrypt::verify(password, &record.password_hash).unwrap_or(false);
        if !valid {
            return Ok(LoginOutcome::InvalidCredentials);
        }
        if record.force_password_change {
            return Ok(LoginOutcome::PasswordChangeRequired);
        }
        if !record.user.is_active() || record.user.is_deleted() {
            return Ok(LoginOutcome::InactiveAccount);
        }
        let random: [u8; 16] = rand::random();
        let cookie_value = hex::encode(random);
        let session_id = Self::session_private_id(&cookie_value);
        let now_epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs() as i64)
            .unwrap_or(0);
        let data = Self::marshal_session_data(record.user.id, now_epoch);
        self.repo
            .create_session(&session_id, record.user.id, &data)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(LoginOutcome::Success {
            cookie_value,
            user: record.user,
        })
    }

    pub async fn logout(&self, cookie_value: &str) -> Result<(), ApiError> {
        if cookie_value.is_empty() {
            return Ok(());
        }
        let session_id = Self::session_private_id(cookie_value);
        self.repo
            .delete_session(&session_id)
            .await
            .map_err(|_| ApiError::internal())
    }

    pub async fn logout_from_header(&self, cookie_header: Option<&str>) -> Result<(), ApiError> {
        let Some(cookie_header) = cookie_header else {
            return Ok(());
        };
        let settings = self
            .repo
            .auth_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let cookie_name = if settings.session_cookie_name.is_empty() {
            "_open_project_session"
        } else {
            settings.session_cookie_name.as_str()
        };
        if let Some(cookie_value) = extract_cookie(cookie_header, cookie_name) {
            self.logout(&cookie_value).await?;
        }
        Ok(())
    }

    pub async fn authenticate_api_token(
        &self,
        plaintext: &str,
    ) -> Result<TokenAuthOutcome, ApiError> {
        if plaintext.is_empty() {
            return Ok(TokenAuthOutcome::InvalidToken);
        }
        let settings = self
            .repo
            .auth_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        if !settings.api_tokens_enabled {
            return Ok(TokenAuthOutcome::InvalidToken);
        }
        let Some(pepper) = settings
            .hashed_token_pepper
            .as_deref()
            .filter(|value| !value.is_empty())
        else {
            return Ok(TokenAuthOutcome::InvalidToken);
        };
        let modern_hash = Self::modern_token_hash(pepper, plaintext);
        let legacy_hash = self
            .legacy_secret_key_base
            .as_deref()
            .filter(|value| !value.is_empty())
            .map(|secret| Self::legacy_token_hash(secret, plaintext));
        let lookup = self
            .repo
            .find_token_user(&modern_hash, legacy_hash.as_deref())
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(match lookup {
            TokenLookup::NotFound => TokenAuthOutcome::InvalidToken,
            TokenLookup::UserRow(None) => TokenAuthOutcome::UnknownUser,
            TokenLookup::UserRow(Some(user)) if user.is_deleted() => TokenAuthOutcome::UnknownUser,
            TokenLookup::UserRow(Some(user)) if user.is_active() => {
                TokenAuthOutcome::Authenticated(user)
            }
            TokenLookup::UserRow(Some(_)) => TokenAuthOutcome::InactiveUser,
        })
    }
}

pub struct StatusService<R> {
    repo: R,
    entitlements: Entitlements,
}

impl<R: StatusRepository> StatusService<R> {
    pub fn new(repo: R, entitlements: Entitlements) -> Self {
        Self { repo, entitlements }
    }

    async fn version_filter_allowed_ids(
        &self,
        viewer: &UserRecord,
        project_id: Option<i64>,
    ) -> Result<Vec<i64>, ApiError> {
        let versions = if let Some(project_id) = project_id {
            self.repo
                .list_project_shared_versions(project_id)
                .await
                .map_err(|_| ApiError::internal())?
        } else {
            self.repo
                .list_versions(viewer, &VersionFilterSet::default(), &[])
                .await
                .map_err(|_| ApiError::internal())?
        };
        Ok(versions.into_iter().map(|version| version.id).collect())
    }

    pub fn repo(&self) -> &R {
        &self.repo
    }

    pub async fn anonymous_user(&self) -> Result<Option<UserRecord>, ApiError> {
        self.repo
            .anonymous_user()
            .await
            .map_err(|_| ApiError::internal())
    }

    pub async fn user_by_login(&self, login: &str) -> Result<Option<UserRecord>, ApiError> {
        self.repo
            .find_user_by_login(login)
            .await
            .map_err(|_| ApiError::internal())
    }

    /// GET /api/v3/statuses. Mirrors StatusesAPI authorization followed by
    /// Status.visible collection scoping.
    pub async fn list_statuses(&self, user: &UserRecord) -> Result<Vec<StatusView>, ApiError> {
        let can_access = self
            .repo
            .user_has_view_work_package(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !can_access {
            return Err(ApiError::missing_permission());
        }

        let visible_in_any_project = self
            .repo
            .user_has_view_work_packages_in_any_project(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !visible_in_any_project {
            return Ok(Vec::new());
        }

        let rows = self
            .repo
            .list_statuses()
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(rows
            .into_iter()
            .map(|row| row.into_view(self.entitlements))
            .collect())
    }

    /// GET /api/v3/statuses/:id. Mirrors Status.visible.find(params[:id]).
    fn format_user_name(profile: &UserProfile, user_format: &str) -> String {
        let first = profile.firstname.trim();
        let last = profile.lastname.trim();
        match user_format.trim() {
            "lastname_firstname" => format!("{last} {first}"),
            "lastname_n_firstname" => format!("{last}{first}"),
            "lastname_comma_firstname" => format!("{last}, {first}"),
            "firstname" => first.to_string(),
            "username" => profile.login.clone().unwrap_or_default(),
            _ => format!("{first} {last}"),
        }
    }

    fn status_name(status: i32) -> &'static str {
        match status {
            1 => "active",
            2 => "registered",
            3 => "locked",
            4 => "invited",
            5 => "deleted",
            _ => "active",
        }
    }

    /// GET /api/v3. Mirrors RootRepresenter.
    pub async fn root_view(&self, user: &UserRecord) -> Result<RootView, ApiError> {
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let instance_name = if settings.app_title.trim().is_empty() {
            "OpenProject".to_string()
        } else {
            settings.app_title.clone()
        };
        let memberships = self
            .repo
            .user_can_view_members_in_any_project(user)
            .await
            .map_err(|_| ApiError::internal())?;
        let user_link = if user.logged_in() {
            let name = match self
                .repo
                .user_profile(user.id)
                .await
                .map_err(|_| ApiError::internal())?
            {
                Some(profile) => Self::format_user_name(&profile, &settings.user_format),
                None => user.login.clone().unwrap_or_default(),
            };
            Some((user.id, name))
        } else {
            None
        };
        let core_version = if user.active_admin() {
            Some("18.0.2".to_string())
        } else {
            None
        };
        Ok(RootView {
            instance_name,
            core_version,
            memberships,
            user: user_link,
            user_id: user.id,
        })
    }

    /// GET /api/v3/types. Authorization mirrors TypesAPI after_validation.
    pub async fn list_types(&self, user: &UserRecord) -> Result<Vec<TypeView>, ApiError> {
        let allowed = self
            .repo
            .user_has_types_permission_in_any_project(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        self.repo
            .list_types()
            .await
            .map_err(|_| ApiError::internal())
    }

    pub async fn get_type(&self, user: &UserRecord, id: i64) -> Result<TypeView, ApiError> {
        let allowed = self
            .repo
            .user_has_types_permission_in_any_project(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        self.repo
            .find_type(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)
    }

    /// GET /api/v3/priorities. Authorization mirrors authorize_in_any_work_package(:view_work_packages).
    pub async fn list_priorities(&self, user: &UserRecord) -> Result<Vec<PriorityView>, ApiError> {
        let allowed = self
            .repo
            .user_has_view_work_package(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        self.repo
            .list_priorities()
            .await
            .map_err(|_| ApiError::internal())
    }

    pub async fn get_priority(&self, user: &UserRecord, id: i64) -> Result<PriorityView, ApiError> {
        let allowed = self
            .repo
            .user_has_view_work_package(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        self.repo
            .find_priority(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)
    }

    async fn build_user_view(
        &self,
        viewer: &UserRecord,
        profile: UserProfile,
        user_format: &str,
    ) -> Result<UserView, ApiError> {
        let viewer_is_admin = viewer.active_admin();
        let is_self = viewer.id == profile.id;
        let can_manage = viewer_is_admin || is_self;
        let can_see_dates = viewer_is_admin || is_self;
        let can_view_email = viewer_is_admin || is_self;
        let name = Self::format_user_name(&profile, user_format);
        let memberships = self
            .repo
            .user_can_view_members_in_any_project(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        let avatar = if profile.mail.trim().is_empty() {
            None
        } else {
            let hash = hex::encode(Md5::digest(profile.mail.trim().to_lowercase().as_bytes()));
            Some(format!(
                "http://gravatar.com/avatar/{hash}?default=404&secure=false"
            ))
        };
        let show_user = profile.status != 3 && profile.status != 5;
        Ok(UserView {
            id: profile.id,
            name,
            created_at: if can_see_dates {
                profile.created_at
            } else {
                None
            },
            updated_at: if can_see_dates {
                profile.updated_at
            } else {
                None
            },
            login: if can_manage { profile.login } else { None },
            admin: if viewer_is_admin {
                Some(profile.admin)
            } else {
                None
            },
            first_name: can_manage.then(|| profile.firstname.clone()),
            last_name: can_manage.then(|| profile.lastname.clone()),
            email: can_view_email.then(|| profile.mail.clone()),
            avatar,
            status: can_manage.then(|| Self::status_name(profile.status).to_string()),
            identity_url: can_manage.then_some(profile.identity_url),
            language: can_manage.then_some(profile.language).flatten(),
            memberships,
            show_user,
            viewer_is_admin,
            lockable: profile.status == 1,
            activatable: profile.status == 3,
        })
    }

    fn format_plain_markdown(raw: &str) -> FormattedText {
        plain_markdown_text(raw)
    }

    fn project_status_name(code: i32) -> Option<&'static str> {
        match code {
            0 => Some("On track"),
            1 => Some("At risk"),
            2 => Some("Off track"),
            3 => Some("Not started"),
            4 => Some("Finished"),
            5 => Some("Discontinued"),
            _ => None,
        }
    }

    /// GET /api/v3/projects/:id. Mirrors ProjectsAPI route_param show + ProjectRepresenter.
    pub async fn project_detail_view(
        &self,
        viewer: &UserRecord,
        key: &str,
    ) -> Result<ProjectDetailView, ApiError> {
        let record = self
            .repo
            .visible_project_detail_record(viewer, key)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        self.build_project_detail(viewer, record).await
    }

    async fn build_project_detail(
        &self,
        viewer: &UserRecord,
        record: ProjectRecord,
    ) -> Result<ProjectDetailView, ApiError> {
        let permissions = self
            .repo
            .project_permissions(viewer, record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let is_admin = viewer.active_admin();
        let has = |name: &str| is_admin || permissions.iter().any(|p| p == name);
        let can_view_project = has("view_project");
        let description = can_view_project.then(|| {
            Self::format_plain_markdown(record.description.as_deref().unwrap_or_default())
        });
        let status_explanation = can_view_project.then(|| {
            Self::format_plain_markdown(record.status_explanation.as_deref().unwrap_or_default())
        });
        let status = if can_view_project {
            record.status_code.and_then(|code| {
                Self::project_status_name(code).map(|name| ProjectStatusView {
                    code: match code {
                        0 => "on_track",
                        1 => "at_risk",
                        2 => "off_track",
                        3 => "not_started",
                        4 => "finished",
                        5 => "discontinued",
                        _ => "",
                    }
                    .to_string(),
                    name: name.to_string(),
                })
            })
        } else {
            None
        };
        Ok(ProjectDetailView {
            favorited: record.favorited,
            id: record.id,
            identifier: record.identifier,
            name: record.name,
            active: record.active,
            public: record.public,
            description,
            created_at: record.created_at,
            updated_at: record.updated_at,
            status_explanation,
            status,
            can_view_project,
            can_add_work_packages: has("add_work_packages"),
            can_view_work_packages: has("view_work_packages"),
            can_view_file_links: has("view_file_links"),
            can_manage_versions: has("manage_versions"),
            can_view_members: has("view_members"),
            can_manage_types: has("manage_types"),
            can_edit_project: has("edit_project"),
            is_admin,
            is_logged_in: viewer.logged_in(),
        })
    }

    async fn authorize_query_metadata(&self, viewer: &UserRecord) -> Result<(), ApiError> {
        if !self
            .repo
            .user_has_any_visible_work_package(viewer)
            .await
            .map_err(|_| ApiError::internal())?
        {
            return Err(ApiError::missing_permission());
        }
        Ok(())
    }

    /// GET /api/v3/queries/columns/:id. Mirrors QueryColumnsAPI.
    pub async fn query_column_view(
        &self,
        viewer: &UserRecord,
        id: &str,
    ) -> Result<QueryColumnView, ApiError> {
        self.authorize_query_metadata(viewer).await?;
        if let Some(caption) = query_column_caption(id) {
            return Ok(QueryColumnView::Property(QueryMetadataItemView {
                id: id.to_string(),
                name: caption.to_string(),
            }));
        }
        if let Some((_, name, relation_type)) = query_metadata_data::QUERY_RELATION_OF_TYPE_COLUMNS
            .iter()
            .find(|(column_id, _, _)| *column_id == id)
        {
            return Ok(QueryColumnView::RelationOfType {
                item: QueryMetadataItemView {
                    id: id.to_string(),
                    name: (*name).to_string(),
                },
                relation_type: (*relation_type).to_string(),
            });
        }
        if let Some((_, name)) = query_metadata_data::QUERY_RELATION_CHILD_COLUMNS
            .iter()
            .find(|(column_id, _)| *column_id == id)
        {
            return Ok(QueryColumnView::RelationChild(QueryMetadataItemView {
                id: id.to_string(),
                name: (*name).to_string(),
            }));
        }
        if let Some(type_part) = id.strip_prefix("relationsToType") {
            if let Ok(type_id) = type_part.parse::<i64>() {
                if let Some(type_view) = self
                    .repo
                    .find_type(type_id)
                    .await
                    .map_err(|_| ApiError::internal())?
                {
                    return Ok(QueryColumnView::RelationToType {
                        item: QueryMetadataItemView {
                            id: id.to_string(),
                            name: format!("Relations to {}", type_view.name),
                        },
                        type_id,
                        type_name: type_view.name,
                    });
                }
            }
        }
        Err(ApiError::not_found())
    }

    /// GET /api/v3/queries/group_bys/:id. Mirrors QueryGroupBysAPI (subset).
    pub async fn query_group_by_view(
        &self,
        viewer: &UserRecord,
        id: &str,
    ) -> Result<QueryMetadataItemView, ApiError> {
        self.authorize_query_metadata(viewer).await?;
        let caption = query_group_by_caption(id).ok_or_else(ApiError::not_found)?;
        Ok(QueryMetadataItemView {
            id: id.to_string(),
            name: caption.to_string(),
        })
    }

    /// GET /api/v3/queries/operators/:id. Mirrors QueryOperatorsAPI (subset).
    pub async fn query_operator_view(
        &self,
        viewer: &UserRecord,
        id: &str,
    ) -> Result<QueryMetadataItemView, ApiError> {
        self.authorize_query_metadata(viewer).await?;
        let name = query_operator_name(id).ok_or_else(ApiError::not_found)?;
        Ok(QueryMetadataItemView {
            id: id.to_string(),
            name: name.to_string(),
        })
    }

    /// GET /api/v3/queries/filters/:id. Mirrors QueryFiltersAPI (subset).
    pub async fn query_filter_view(
        &self,
        viewer: &UserRecord,
        id: &str,
    ) -> Result<QueryMetadataItemView, ApiError> {
        self.authorize_query_metadata(viewer).await?;
        let caption = query_filter_caption(id).ok_or_else(ApiError::not_found)?;
        Ok(QueryMetadataItemView {
            id: id.to_string(),
            name: caption.to_string(),
        })
    }

    /// GET /api/v3/queries/filter_instance_schemas/:id. Mirrors QueryFilterInstanceSchemaAPI.
    pub async fn query_filter_instance_schema_view(
        &self,
        viewer: &UserRecord,
        id: &str,
    ) -> Result<QueryFilterSchemaView, ApiError> {
        self.authorize_query_metadata(viewer).await?;
        match id {
            "status" => Ok(QueryFilterSchemaView::Status),
            "assignee" => Ok(QueryFilterSchemaView::Assignee),
            "priority" => Ok(QueryFilterSchemaView::Priority),
            _ => Ok(QueryFilterSchemaView::Generic(id.to_string())),
        }
    }

    async fn filter_schema_context_view(
        &self,
        viewer: &UserRecord,
        project_key: Option<&str>,
    ) -> Result<FilterInstanceSchemasView, ApiError> {
        let project_id = match project_key {
            Some(key) => {
                let project = self.project_detail_view(viewer, key).await?;
                if !self
                    .repo
                    .user_has_work_package_permission_in_project(
                        viewer,
                        project.id,
                        "view_work_packages",
                    )
                    .await
                    .map_err(|_| ApiError::internal())?
                {
                    return Err(ApiError::missing_permission());
                }
                Some(project.id)
            }
            None => {
                if !self
                    .repo
                    .user_has_any_visible_work_package(viewer)
                    .await
                    .map_err(|_| ApiError::internal())?
                {
                    return Err(ApiError::missing_permission());
                }
                None
            }
        };
        let permissions = match project_id {
            Some(project_id) => self
                .repo
                .project_permissions(viewer, project_id)
                .await
                .map_err(|_| ApiError::internal())?,
            None => Vec::new(),
        };
        let has_permission = |name: &str| permissions.iter().any(|item| item == name);
        let modules = match project_id {
            Some(project_id) => self
                .repo
                .project_enabled_modules(project_id)
                .await
                .map_err(|_| ApiError::internal())?,
            None => Vec::new(),
        };
        let mixin_visible = match project_id {
            Some(project_id) => self
                .repo
                .user_has_visible_work_package_in_project(viewer, project_id)
                .await
                .map_err(|_| ApiError::internal())?,
            None => true,
        };
        let has_backlogs = match project_id {
            Some(_) => modules.iter().any(|module| module == "backlogs"),
            None => self
                .repo
                .user_has_project_permission_with_module_in_any_project(
                    viewer,
                    &["view_work_packages"],
                    "backlogs",
                )
                .await
                .map_err(|_| ApiError::internal())?,
        };
        let has_types = match project_id {
            Some(project_id) => !self
                .repo
                .list_enabled_types(project_id)
                .await
                .map_err(|_| ApiError::internal())?
                .is_empty(),
            None => !self
                .repo
                .list_types()
                .await
                .map_err(|_| ApiError::internal())?
                .is_empty(),
        };
        let has_categories = match project_id {
            Some(project_id) => !self
                .repo
                .list_categories_for_project(project_id)
                .await
                .map_err(|_| ApiError::internal())?
                .is_empty(),
            None => false,
        };
        let has_budgets = project_id.is_some() && modules.iter().any(|module| module == "budgets");
        let has_view_project_phases = match project_id {
            Some(_) => has_permission("view_project_phases"),
            None => self
                .repo
                .user_has_project_permission_with_module_in_any_project(
                    viewer,
                    &["view_project_phases"],
                    "work_package_tracking",
                )
                .await
                .map_err(|_| ApiError::internal())?,
        };
        let has_view_shared_user = match project_id {
            Some(_) => has_permission("view_shared_work_packages"),
            None => self
                .repo
                .user_has_project_permission_with_module_in_any_project(
                    viewer,
                    &["view_shared_work_packages"],
                    "work_package_tracking",
                )
                .await
                .map_err(|_| ApiError::internal())?,
        };
        let has_shared_with_me = self
            .repo
            .user_has_work_package_share(viewer, project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let public_writable = match project_id {
            Some(_) => has_permission("manage_public_queries"),
            None => self
                .repo
                .user_has_project_permission_with_module_in_any_project(
                    viewer,
                    &["manage_public_queries"],
                    "work_package_tracking",
                )
                .await
                .map_err(|_| ApiError::internal())?,
        };
        let mut filter_ids = Vec::new();
        for id in FILTER_SCHEMA_BASE_IDS {
            match *id {
                "backlogBucket" | "backlogInbox" | "sprint" => {
                    if !has_backlogs {
                        continue;
                    }
                }
                "type" | "isMilestone" => {
                    if !has_types {
                        continue;
                    }
                }
                "ancestor" | "id" | "parent" | "precedes" | "follows" | "relates"
                | "duplicates" | "duplicated" | "blocks" | "blocked" | "partof" | "includes"
                | "requires" | "required" => {
                    if !mixin_visible {
                        continue;
                    }
                }
                "projectPhaseDefinition" => {
                    if !has_view_project_phases {
                        continue;
                    }
                }
                "sharedWithUser" => {
                    if has_view_shared_user {
                        filter_ids.push("sharedWithUser".to_string());
                    }
                    if has_shared_with_me {
                        filter_ids.push("sharedWithMe".to_string());
                    }
                    continue;
                }
                _ => {}
            }
            filter_ids.push((*id).to_string());
            if *id == "author" && has_categories {
                filter_ids.push("category".to_string());
            }
        }
        if has_budgets {
            filter_ids.push("budget".to_string());
        }
        Ok(FilterInstanceSchemasView {
            project_id,
            filter_ids,
            public_writable,
        })
    }

    /// GET /api/v3/queries/filter_instance_schemas and workspace equivalent.
    pub async fn filter_instance_schemas_view(
        &self,
        viewer: &UserRecord,
        project_key: Option<&str>,
    ) -> Result<FilterInstanceSchemasView, ApiError> {
        self.filter_schema_context_view(viewer, project_key).await
    }

    /// GET /api/v3/queries/schema and /api/v3/workspaces/:id/queries/schema.
    pub async fn query_schema_view(
        &self,
        viewer: &UserRecord,
        project_key: Option<&str>,
    ) -> Result<FilterInstanceSchemasView, ApiError> {
        self.filter_schema_context_view(viewer, project_key).await
    }

    /// GET /api/v3/grids and grid visibility checks.
    pub async fn visible_grid_ids_view(&self, viewer: &UserRecord) -> Result<Vec<i64>, ApiError> {
        self.repo
            .list_visible_grid_ids(viewer)
            .await
            .map_err(|_| ApiError::internal())
    }

    /// Whether the viewer can read a single grid.
    pub async fn grid_visible_view(
        &self,
        viewer: &UserRecord,
        grid_id: i64,
    ) -> Result<bool, ApiError> {
        Ok(self.visible_grid_ids_view(viewer).await?.contains(&grid_id))
    }

    /// GET /api/v3/grids/:id/attachments; None when the grid is not visible.
    pub async fn grid_attachments_view(
        &self,
        viewer: &UserRecord,
        grid_id: i64,
    ) -> Result<Option<Vec<i64>>, ApiError> {
        if !self.grid_visible_view(viewer, grid_id).await? {
            return Ok(None);
        }
        let ids = self
            .repo
            .list_grid_attachment_ids(grid_id)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(Some(ids))
    }

    /// GET /api/v3/attachments/:id visibility gate.
    pub async fn attachment_visible_view(
        &self,
        viewer: &UserRecord,
        attachment_id: i64,
    ) -> Result<bool, ApiError> {
        self.repo
            .attachment_visible(viewer, attachment_id)
            .await
            .map_err(|_| ApiError::internal())
    }

    /// GET /api/v3/queries/sort_bys/:id-:direction. Mirrors QuerySortBysAPI (subset).
    pub async fn query_sort_by_view(
        &self,
        viewer: &UserRecord,
        spec: &str,
    ) -> Result<QuerySortByView, ApiError> {
        self.authorize_query_metadata(viewer).await?;
        let Some((column_id, direction)) = spec.rsplit_once('-') else {
            return Err(ApiError::not_found());
        };
        let direction_name = match direction {
            "asc" => "Ascending",
            "desc" => "Descending",
            _ => return Err(ApiError::not_found()),
        };
        let Some((_, column_name, displayable)) = query_metadata_data::QUERY_SORTABLES
            .iter()
            .find(|(sortable_id, _, _)| *sortable_id == column_id)
        else {
            return Err(ApiError::not_found());
        };
        let id = format!("{column_id}-{direction}");
        let name = format!("{column_name} ({direction_name})");
        Ok(QuerySortByView {
            id,
            name,
            displayable: *displayable,
            column_id: column_id.to_string(),
            column_name: column_name.to_string(),
            direction: direction.to_string(),
            direction_name: direction_name.to_string(),
        })
    }

    /// GET /api/v3/meetings. Mirrors MeetingsAPI index + MeetingQuery.
    pub async fn meetings_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<MeetingListView, ApiError> {
        let raw_filters = parse_api_filter_items(params.filters.as_deref())?;
        let orders = parse_api_order_items(params.sort_by.as_deref())?;
        let filters = resolve_meeting_filters(raw_filters);
        if filters.iter().any(|filter| {
            !matches!(filter.kind, MeetingFilterKind::Unknown)
                && matches!(filter.operator, ApiFilterOperator::NonString)
        }) {
            return Err(ApiError::internal());
        }
        let needs_visible_principals = filters.iter().any(|filter| {
            matches!(
                filter.kind,
                MeetingFilterKind::Author
                    | MeetingFilterKind::Attended
                    | MeetingFilterKind::Invited
            )
        });
        let visible_ids = if needs_visible_principals {
            self.repo
                .visible_principal_ids(viewer)
                .await
                .map_err(|_| ApiError::internal())?
        } else {
            Vec::new()
        };
        let (filters_json, sort_json, filter_set, list_orders) =
            validate_meeting_query(&filters, &orders, &visible_ids)?;
        if meeting_runtime_invalid(&filters) {
            return Err(ApiError::internal());
        }
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, records) = self
            .repo
            .list_visible_meetings_page(viewer, &filter_set, &list_orders, limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for record in records {
            elements.push(self.build_meeting_view(viewer, record).await?);
        }
        let can_create_meetings = self
            .repo
            .user_has_project_permission_in_any_project(viewer, &["create_meetings"])
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(MeetingListView {
            total,
            page,
            page_size,
            filters_json,
            sort_json,
            elements,
            can_create_meetings,
        })
    }

    /// GET /api/v3/meetings/:id. Mirrors MeetingsAPI show + MeetingRepresenter.
    pub async fn meeting_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<MeetingView, ApiError> {
        let record = self
            .repo
            .find_visible_meeting(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        self.build_meeting_view(viewer, record).await
    }

    async fn build_meeting_view(
        &self,
        viewer: &UserRecord,
        record: MeetingRecord,
    ) -> Result<MeetingView, ApiError> {
        let author = self.user_detail_view(viewer, record.author_id).await?;
        let participant_ids = self
            .repo
            .list_meeting_participant_ids(record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut participants = Vec::with_capacity(participant_ids.len());
        for participant_id in participant_ids {
            participants.push(self.user_detail_view(viewer, participant_id).await?);
        }
        let project = self
            .project_detail_view(viewer, &record.project_id.to_string())
            .await?;
        let attachments_total = self
            .repo
            .count_attachments_for("Meeting", record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let permissions = self
            .repo
            .project_permissions(viewer, record.project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let is_admin = viewer.active_admin();
        let can_edit = is_admin
            || permissions
                .iter()
                .any(|permission| permission == "edit_meetings");
        let can_delete = (is_admin
            || permissions
                .iter()
                .any(|permission| permission == "delete_meetings"))
            && !(record.template && record.recurring_meeting_id.is_some());
        let state = match record.state {
            0 => "open",
            1 => "draft",
            3 => "in_progress",
            4 => "cancelled",
            5 => "closed",
            _ => "open",
        }
        .to_string();
        let duration_iso = format_iso_duration_hours(record.duration);
        Ok(MeetingView {
            record,
            state,
            duration_iso,
            author,
            participants,
            project,
            attachments_total,
            can_edit,
            can_delete,
            can_add_attachment: can_edit,
        })
    }

    async fn find_visible_meeting_or_404(
        &self,
        viewer: &UserRecord,
        meeting_id: i64,
    ) -> Result<MeetingRecord, ApiError> {
        self.repo
            .find_visible_meeting(viewer, meeting_id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)
    }

    fn meeting_section_view_from_record(
        &self,
        record: MeetingSectionRecord,
        meeting: Option<MeetingView>,
    ) -> MeetingSectionView {
        let title = if record.backlog {
            Some(if record.meeting_recurring {
                "Series backlog".to_string()
            } else {
                "Agenda backlog".to_string()
            })
        } else {
            record.title.clone()
        };
        MeetingSectionView {
            record,
            title,
            meeting,
        }
    }

    /// GET /api/v3/meetings/:id/sections. Mirrors SectionsByMeetingAPI index.
    pub async fn meeting_sections_list_view(
        &self,
        viewer: &UserRecord,
        meeting_id: i64,
    ) -> Result<Vec<MeetingSectionView>, ApiError> {
        let meeting = self.find_visible_meeting_or_404(viewer, meeting_id).await?;
        let records = self
            .repo
            .list_meeting_sections_for_meeting(&meeting)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(records
            .into_iter()
            .map(|record| self.meeting_section_view_from_record(record, None))
            .collect())
    }

    /// GET /api/v3/meetings/:id/sections/:section_id and /api/v3/meeting_sections/:id.
    pub async fn meeting_section_detail_view(
        &self,
        viewer: &UserRecord,
        meeting_id: Option<i64>,
        section_id: i64,
    ) -> Result<MeetingSectionView, ApiError> {
        let record = match meeting_id {
            Some(mid) => {
                let meeting = self.find_visible_meeting_or_404(viewer, mid).await?;
                let sections = self
                    .repo
                    .list_meeting_sections_for_meeting(&meeting)
                    .await
                    .map_err(|_| ApiError::internal())?;
                sections
                    .into_iter()
                    .find(|section| section.id == section_id)
                    .ok_or_else(ApiError::not_found)?
            }
            None => self
                .repo
                .find_visible_meeting_section(viewer, section_id)
                .await
                .map_err(|_| ApiError::internal())?
                .ok_or_else(ApiError::not_found)?,
        };
        let embedded_meeting = self.meeting_detail_view(viewer, record.meeting_id).await?;
        Ok(self.meeting_section_view_from_record(record, Some(embedded_meeting)))
    }

    /// GET /api/v3/meetings/:id/agenda_items. Mirrors AgendaItemsByMeetingAPI index.
    pub async fn meeting_agenda_items_list_view(
        &self,
        viewer: &UserRecord,
        meeting_id: i64,
    ) -> Result<Vec<MeetingAgendaItemView>, ApiError> {
        let meeting = self.find_visible_meeting_or_404(viewer, meeting_id).await?;
        let records = self
            .repo
            .list_meeting_agenda_items_for_meeting(&meeting)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut views = Vec::with_capacity(records.len());
        for record in records {
            views.push(self.build_meeting_agenda_item_view(viewer, record).await?);
        }
        Ok(views)
    }

    /// GET /api/v3/meetings/:id/agenda_items/:agenda_item_id and /api/v3/meeting_agenda_items/:id.
    pub async fn meeting_agenda_item_detail_view(
        &self,
        viewer: &UserRecord,
        meeting_id: Option<i64>,
        item_id: i64,
    ) -> Result<MeetingAgendaItemView, ApiError> {
        let record = match meeting_id {
            Some(mid) => {
                let meeting = self.find_visible_meeting_or_404(viewer, mid).await?;
                self.repo
                    .find_meeting_agenda_item_in_meeting(&meeting, item_id)
                    .await
                    .map_err(|_| ApiError::internal())?
                    .ok_or_else(ApiError::not_found)?
            }
            None => self
                .repo
                .find_visible_meeting_agenda_item(viewer, item_id)
                .await
                .map_err(|_| ApiError::internal())?
                .ok_or_else(ApiError::not_found)?,
        };
        self.build_meeting_agenda_item_view(viewer, record).await
    }

    async fn build_meeting_agenda_item_view(
        &self,
        viewer: &UserRecord,
        record: MeetingAgendaItemRecord,
    ) -> Result<MeetingAgendaItemView, ApiError> {
        let meeting = self.meeting_detail_view(viewer, record.meeting_id).await?;
        let author = match record.author_id {
            Some(id) => Some(self.user_detail_view(viewer, id).await?),
            None => None,
        };
        let presenter = match record.presenter_id {
            Some(id) => Some(self.user_detail_view(viewer, id).await?),
            None => None,
        };
        let section = match record.meeting_section_id {
            Some(id) => self
                .repo
                .find_meeting_section_record(id)
                .await
                .map_err(|_| ApiError::internal())?
                .map(|section_record| self.meeting_section_view_from_record(section_record, None)),
            None => None,
        };
        let work_package = match record.work_package_id {
            Some(id) => match self.work_package_detail_view(viewer, id).await {
                Ok(view) => Some(view),
                Err(error) if error.status_code() == 404 => None,
                Err(error) => return Err(error),
            },
            None => None,
        };
        let outcome_records = self
            .repo
            .list_meeting_outcomes_for_item(record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut outcomes = Vec::with_capacity(outcome_records.len());
        for outcome in outcome_records {
            outcomes.push(self.build_meeting_outcome_view(viewer, outcome).await?);
        }
        let notes = record.notes.as_deref().map(meeting_markdown_text);
        let item_type = record.item_type.and_then(|value| match value {
            0 => Some("simple".to_string()),
            1 => Some("work_package".to_string()),
            _ => None,
        });
        Ok(MeetingAgendaItemView {
            record,
            notes,
            item_type,
            meeting,
            author,
            presenter,
            section,
            work_package,
            outcomes,
        })
    }

    async fn build_meeting_outcome_view(
        &self,
        viewer: &UserRecord,
        record: MeetingOutcomeRecord,
    ) -> Result<MeetingOutcomeView, ApiError> {
        let author = match record.author_id {
            Some(id) => Some(self.user_detail_view(viewer, id).await?),
            None => None,
        };
        let work_package = match record.work_package_id {
            Some(id) => match self.work_package_detail_view(viewer, id).await {
                Ok(view) => Some(view),
                Err(error) if error.status_code() == 404 => None,
                Err(error) => return Err(error),
            },
            None => None,
        };
        let kind = match record.kind {
            0 => "information",
            1 => "decision",
            2 => "work_package",
            _ => "information",
        }
        .to_string();
        let notes = record.notes.as_deref().map(meeting_markdown_text);
        let agenda_item_title = record.agenda_item_title.clone();
        Ok(MeetingOutcomeView {
            record,
            kind,
            notes,
            author,
            agenda_item_title,
            work_package,
        })
    }

    /// GET /api/v3/meetings/:id/agenda_items/:agenda_item_id/outcomes.
    pub async fn meeting_outcomes_list_view(
        &self,
        viewer: &UserRecord,
        meeting_id: i64,
        item_id: i64,
    ) -> Result<Vec<MeetingOutcomeView>, ApiError> {
        let meeting = self.find_visible_meeting_or_404(viewer, meeting_id).await?;
        let item = self
            .repo
            .find_meeting_agenda_item_in_meeting(&meeting, item_id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let records = self
            .repo
            .list_meeting_outcomes_for_item(item.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut views = Vec::with_capacity(records.len());
        for record in records {
            views.push(self.build_meeting_outcome_view(viewer, record).await?);
        }
        Ok(views)
    }

    /// GET /api/v3/meetings/:id/agenda_items/:agenda_item_id/outcomes/:outcome_id
    /// and /api/v3/meeting_outcomes/:id.
    pub async fn meeting_outcome_detail_view(
        &self,
        viewer: &UserRecord,
        meeting_id: Option<i64>,
        item_id: Option<i64>,
        outcome_id: i64,
    ) -> Result<MeetingOutcomeView, ApiError> {
        let record = match (meeting_id, item_id) {
            (Some(mid), Some(iid)) => {
                let meeting = self.find_visible_meeting_or_404(viewer, mid).await?;
                let item = self
                    .repo
                    .find_meeting_agenda_item_in_meeting(&meeting, iid)
                    .await
                    .map_err(|_| ApiError::internal())?
                    .ok_or_else(ApiError::not_found)?;
                self.repo
                    .find_meeting_outcome_in_item(item.id, outcome_id)
                    .await
                    .map_err(|_| ApiError::internal())?
                    .ok_or_else(ApiError::not_found)?
            }
            _ => self
                .repo
                .find_visible_meeting_outcome(viewer, outcome_id)
                .await
                .map_err(|_| ApiError::internal())?
                .ok_or_else(ApiError::not_found)?,
        };
        self.build_meeting_outcome_view(viewer, record).await
    }

    /// GET /api/v3/meetings/:id/attachments. Mirrors AttachmentsByMeetingAPI read.
    pub async fn meeting_attachments_view(
        &self,
        viewer: &UserRecord,
        meeting_id: i64,
    ) -> Result<MeetingAttachmentsView, ApiError> {
        let meeting = self.find_visible_meeting_or_404(viewer, meeting_id).await?;
        let total = self
            .repo
            .count_attachments_for("Meeting", meeting.id)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(MeetingAttachmentsView {
            meeting_id: meeting.id,
            total,
        })
    }

    /// GET /api/v3/work_packages/:id/meeting_agenda_items.
    pub async fn work_package_meeting_agenda_items_view(
        &self,
        viewer: &UserRecord,
        work_package_id: i64,
    ) -> Result<Vec<MeetingAgendaItemView>, ApiError> {
        let visible = self
            .repo
            .find_visible_work_package(viewer, work_package_id)
            .await
            .map_err(|_| ApiError::internal())?;
        if visible.is_none() {
            return Err(ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ));
        }
        let records = self
            .repo
            .list_visible_meeting_agenda_items_by_work_package(viewer, work_package_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut views = Vec::with_capacity(records.len());
        for record in records {
            views.push(self.build_meeting_agenda_item_view(viewer, record).await?);
        }
        Ok(views)
    }

    /// GET /api/v3/meetings/schema. Mirrors MeetingSchemaAPI schema endpoint.
    pub async fn meeting_schema_view(&self, viewer: &UserRecord) -> Result<(), ApiError> {
        let allowed = self
            .repo
            .user_has_project_module_permission_in_any_project(
                viewer,
                &["view_meetings"],
                "meetings",
            )
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        Ok(())
    }

    /// GET /api/v3/memberships/schema. Mirrors MembershipSchemaAPI schema endpoint.
    pub async fn membership_schema_view(&self, viewer: &UserRecord) -> Result<(), ApiError> {
        let allowed = self
            .repo
            .user_has_project_permission_in_any_project(viewer, &["view_members", "manage_members"])
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        Ok(())
    }

    /// GET /api/v3/users/schema. Mirrors UserSchemaAPI schema endpoint.
    pub async fn user_schema_view(&self, viewer: &UserRecord) -> Result<UserSchemaView, ApiError> {
        Ok(UserSchemaView {
            is_admin: viewer.active_admin(),
        })
    }

    /// GET /api/v3/projects/schema and /api/v3/workspaces/schema.
    pub async fn project_schema_view(
        &self,
        viewer: &UserRecord,
    ) -> Result<ProjectSchemaView, ApiError> {
        let can_add_project = self
            .repo
            .user_has_global_permission(viewer, "add_project")
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(ProjectSchemaView {
            parent_required: !can_add_project,
        })
    }

    /// GET /api/v3/work_packages/schemas/sums.
    pub async fn work_package_sums_schema_view(&self, viewer: &UserRecord) -> Result<(), ApiError> {
        let can_view = self
            .repo
            .user_has_view_work_package(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        if !can_view {
            return Err(ApiError::not_found());
        }
        Ok(())
    }

    /// GET /api/v3/recurring_meetings. Mirrors RecurringMeetingsAPI index.
    pub async fn recurring_meetings_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<RecurringMeetingsListView, ApiError> {
        let (filters, filters_json) = parse_recurring_meeting_filters(params.filters.as_deref())?;
        let (orders, sort_json) = parse_recurring_meeting_orders(params.sort_by.as_deref())?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, records) = self
            .repo
            .list_visible_recurring_meetings_page(viewer, &filters, &orders, limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for record in records {
            elements.push(self.build_recurring_meeting_view(viewer, record).await?);
        }
        Ok(RecurringMeetingsListView {
            total,
            page,
            page_size,
            filters_json,
            sort_json,
            elements,
        })
    }

    /// GET /api/v3/recurring_meetings/:id. Mirrors RecurringMeetingsAPI show.
    pub async fn recurring_meeting_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<RecurringMeetingView, ApiError> {
        let record = self
            .repo
            .find_visible_recurring_meeting(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        self.build_recurring_meeting_view(viewer, record).await
    }

    fn meeting_occurrence_views(
        records: Vec<MeetingOccurrenceRecord>,
    ) -> Vec<MeetingOccurrenceView> {
        records
            .into_iter()
            .map(|record| MeetingOccurrenceView {
                start_time: record.start_time,
                state: match record.state {
                    None => "planned".to_string(),
                    Some(0) => "open".to_string(),
                    Some(1) => "draft".to_string(),
                    Some(3) => "in_progress".to_string(),
                    Some(4) => "cancelled".to_string(),
                    Some(5) => "closed".to_string(),
                    Some(_) => "open".to_string(),
                },
                meeting_id: record.meeting_id,
                recurring_meeting_id: record.recurring_meeting_id,
            })
            .collect()
    }

    async fn require_visible_recurring_meeting(
        &self,
        viewer: &UserRecord,
        recurring_meeting_id: i64,
    ) -> Result<(), ApiError> {
        let visible = self
            .repo
            .find_visible_recurring_meeting(viewer, recurring_meeting_id)
            .await
            .map_err(|_| ApiError::internal())?;
        if visible.is_none() {
            return Err(ApiError::not_found());
        }
        Ok(())
    }

    /// GET /api/v3/recurring_meetings/:id/occurrences/open|cancelled.
    pub async fn recurring_meeting_occurrences_view(
        &self,
        viewer: &UserRecord,
        recurring_meeting_id: i64,
        cancelled: bool,
    ) -> Result<Vec<MeetingOccurrenceView>, ApiError> {
        self.require_visible_recurring_meeting(viewer, recurring_meeting_id)
            .await?;
        let records = self
            .repo
            .list_recurring_meeting_occurrences(recurring_meeting_id, cancelled)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(Self::meeting_occurrence_views(records))
    }

    /// GET /api/v3/recurring_meetings/:id/occurrences/past.
    pub async fn recurring_meeting_past_occurrences_view(
        &self,
        viewer: &UserRecord,
        recurring_meeting_id: i64,
    ) -> Result<Vec<MeetingOccurrenceView>, ApiError> {
        self.require_visible_recurring_meeting(viewer, recurring_meeting_id)
            .await?;
        let records = self
            .repo
            .list_recurring_meeting_past_occurrences(recurring_meeting_id)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(Self::meeting_occurrence_views(records))
    }

    /// GET /api/v3/recurring_meetings/:id/occurrences/upcoming.
    pub async fn recurring_meeting_upcoming_occurrences_view(
        &self,
        viewer: &UserRecord,
        recurring_meeting_id: i64,
        limit: i64,
    ) -> Result<Vec<MeetingOccurrenceView>, ApiError> {
        self.require_visible_recurring_meeting(viewer, recurring_meeting_id)
            .await?;
        if limit < 0 {
            return Err(ApiError::internal());
        }
        let records = self
            .repo
            .list_recurring_meeting_upcoming_occurrences(recurring_meeting_id, limit)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(Self::meeting_occurrence_views(records))
    }

    async fn build_recurring_meeting_view(
        &self,
        viewer: &UserRecord,
        record: RecurringMeetingRecord,
    ) -> Result<RecurringMeetingView, ApiError> {
        let Some(project_id) = record.project_id else {
            return Err(ApiError::internal());
        };
        let author = match record.author_id {
            Some(id) => Some(self.user_detail_view(viewer, id).await?),
            None => None,
        };
        let project = self
            .project_detail_view(viewer, &project_id.to_string())
            .await?;
        let permissions = self
            .repo
            .project_permissions(viewer, project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let is_admin = viewer.active_admin();
        let can_edit = is_admin || permissions.iter().any(|p| p == "edit_meetings");
        let can_delete = is_admin || permissions.iter().any(|p| p == "delete_meetings");
        let frequency = match record.frequency {
            0 => "daily",
            1 => "working_days",
            2 => "weekly",
            3 => "monthly_day_of_month",
            4 => "monthly_nth_weekday",
            _ => "weekly",
        }
        .to_string();
        let end_after = match record.end_after {
            0 => "specific_date",
            1 => "iterations",
            3 => "never",
            _ => "never",
        }
        .to_string();
        Ok(RecurringMeetingView {
            record,
            frequency,
            end_after,
            author,
            project,
            can_edit,
            can_delete,
        })
    }

    /// GET /api/v3/versions/:id/projects and /versions/:id/workspaces.
    /// Mirrors WorkspacesByVersionAPI (Index over all visible projects for ProjectQuery).
    pub async fn version_workspaces_view(
        &self,
        viewer: &UserRecord,
        version_id: i64,
        params: ListQueryParams,
    ) -> Result<ProjectListView, ApiError> {
        let version = self
            .repo
            .find_visible_version(viewer, version_id)
            .await
            .map_err(|_| ApiError::internal())?;
        if version.is_none() {
            return Err(ApiError::not_found());
        }
        self.projects_list_view(viewer, params).await
    }

    fn fixed_page_window(params: &ListQueryParams, default_page_size: i64) -> (i64, i64) {
        let page_raw = params.offset.as_deref().map(ruby_to_i).unwrap_or(1);
        let page = if page_raw > 0 { page_raw } else { 1 };
        let requested = params
            .page_size
            .as_deref()
            .map(ruby_to_i)
            .unwrap_or(default_page_size);
        let page_size = if requested < 0 { 0 } else { requested };
        (page, page_size)
    }

    async fn project_module_permission(
        &self,
        viewer: &UserRecord,
        project_id: i64,
        permission: &str,
        module_name: &str,
    ) -> Result<bool, ApiError> {
        let modules = self
            .repo
            .project_enabled_modules(project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        if !modules.iter().any(|name| name == module_name) {
            return Ok(false);
        }
        if viewer.active_admin() {
            return Ok(true);
        }
        let permissions = self
            .repo
            .project_permissions(viewer, project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(permissions.iter().any(|name| name == permission))
    }

    /// GET /api/v3/documents. Mirrors DocumentsAPI index (fixture documents table is empty).
    pub async fn documents_list_view(
        &self,
        _viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<SimplePageView, ApiError> {
        let (page, page_size) = Self::fixed_page_window(&params, 30);
        Ok(SimplePageView {
            total: 0,
            page,
            page_size,
        })
    }

    /// GET /api/v3/projects/:id/budgets. Mirrors BudgetsByProjectAPI.
    pub async fn project_budgets_view(
        &self,
        viewer: &UserRecord,
        project_key: &str,
    ) -> Result<i64, ApiError> {
        let project = self.project_detail_view(viewer, project_key).await?;
        let allowed = self
            .project_module_permission(viewer, project.id, "view_budgets", "budgets")
            .await?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        Ok(project.id)
    }

    /// GET /api/v3/principals/:id/hourly_rates. Mirrors HourlyRatesByPrincipalAPI index.
    pub async fn principal_hourly_rates_view(
        &self,
        viewer: &UserRecord,
        principal_id: i64,
    ) -> Result<i64, ApiError> {
        let principal = self.principal_detail_view(viewer, principal_id).await?;
        let allowed = principal.id == viewer.id
            || self
                .repo
                .user_has_project_module_permission_in_any_project(
                    viewer,
                    &["view_hourly_rates"],
                    "costs",
                )
                .await
                .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::not_found());
        }
        Ok(principal.id)
    }

    /// GET /api/v3/principals/:id/hourly_rates/:rate_id (fixture rates table is empty).
    pub async fn principal_hourly_rate_detail_view(
        &self,
        viewer: &UserRecord,
        principal_id: i64,
        _rate_id: i64,
    ) -> Result<(), ApiError> {
        self.principal_hourly_rates_view(viewer, principal_id)
            .await?;
        Err(ApiError::not_found())
    }

    /// GET /api/v3/sprints. Mirrors SprintsAPI index (fixture sprints table is empty).
    pub async fn sprints_list_view(
        &self,
        _viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<SimplePageView, ApiError> {
        let (page, page_size, _limit, _offset) = self.resolve_list_window(&params).await?;
        Ok(SimplePageView {
            total: 0,
            page,
            page_size,
        })
    }

    /// GET /api/v3/projects/:id/sprints. Mirrors SprintsByProjectAPI.
    pub async fn project_sprints_view(
        &self,
        viewer: &UserRecord,
        project_key: &str,
        params: ListQueryParams,
    ) -> Result<SimplePageView, ApiError> {
        let project = self.project_detail_view(viewer, project_key).await?;
        let allowed = self
            .project_module_permission(viewer, project.id, "view_sprints", "backlogs")
            .await?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        self.sprints_list_view(viewer, params).await
    }

    /// GET /api/v3/work_packages/:id/file_links.
    pub async fn work_package_file_links_view(
        &self,
        viewer: &UserRecord,
        work_package_id: i64,
        params: ListQueryParams,
    ) -> Result<SimplePageView, ApiError> {
        let visible = self
            .repo
            .find_visible_work_package(viewer, work_package_id)
            .await
            .map_err(|_| ApiError::internal())?;
        if visible.is_none() {
            return Err(ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ));
        }
        let (page, page_size) = Self::fixed_page_window(&params, 30);
        Ok(SimplePageView {
            total: 0,
            page,
            page_size,
        })
    }

    /// GET /api/v3/custom_actions/:id. Mirrors CustomActionsAPI authorization + find (fixture empty).
    pub async fn custom_action_detail_view(
        &self,
        viewer: &UserRecord,
        _id: &str,
    ) -> Result<(), ApiError> {
        let allowed = self
            .repo
            .user_has_project_module_permission_in_any_project(
                viewer,
                &["edit_work_packages"],
                "work_package_tracking",
            )
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        Err(ApiError::not_found())
    }

    /// GET /api/v3/work_packages/:id/activities_emoji_reactions (fixture empty).
    pub async fn work_package_activities_emoji_reactions_view(
        &self,
        viewer: &UserRecord,
        work_package_id: i64,
    ) -> Result<(), ApiError> {
        let visible = self
            .repo
            .find_visible_work_package(viewer, work_package_id)
            .await
            .map_err(|_| ApiError::internal())?;
        if visible.is_none() {
            return Err(ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ));
        }
        Ok(())
    }

    /// GET /api/v3/work_packages/:id/repository_* subresources.
    pub async fn work_package_repository_subresource_view(
        &self,
        viewer: &UserRecord,
        work_package_id: i64,
    ) -> Result<(), ApiError> {
        let record = self
            .repo
            .find_visible_work_package(viewer, work_package_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let Some(record) = record else {
            return Err(ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ));
        };
        let allowed = self
            .project_module_permission(
                viewer,
                record.project_id,
                "show_repository_content",
                "repository",
            )
            .await?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        Ok(())
    }

    /// GET /api/v3/work_packages/schemas/:project-:type.
    pub async fn work_package_schema_view(
        &self,
        viewer: &UserRecord,
        project_id: i64,
        type_id: i64,
    ) -> Result<WorkPackageSchemaView, ApiError> {
        let project_exists = self
            .repo
            .project_exists(project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let Some(type_view) = self
            .repo
            .find_type(type_id)
            .await
            .map_err(|_| ApiError::internal())?
        else {
            return Err(ApiError::not_found());
        };
        if !project_exists {
            return Err(ApiError::not_found());
        }
        let allowed = self
            .repo
            .user_has_work_package_permission_in_project(viewer, project_id, "view_work_packages")
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::not_found());
        }
        let modules = self
            .repo
            .project_enabled_modules(project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let profile = if modules.iter().any(|name| name == "backlogs") {
            SchemaProfile::Backlogs
        } else if modules.iter().any(|name| name == "costs")
            && modules.iter().any(|name| name == "budgets")
        {
            SchemaProfile::CostsBudgets
        } else {
            SchemaProfile::Base
        };
        let kind = if type_view.is_milestone {
            SchemaTypeKind::Milestone
        } else {
            match type_id {
                5 => SchemaTypeKind::Epic,
                6 => SchemaTypeKind::UserStory,
                7 => SchemaTypeKind::Bug,
                _ => SchemaTypeKind::Normal,
            }
        };
        let permissions = self
            .repo
            .project_permissions(viewer, project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let editor = viewer.active_admin() || permissions.iter().any(|p| p == "edit_work_packages");
        let can_view_sprints = modules.iter().any(|name| name == "backlogs")
            && (viewer.active_admin() || permissions.iter().any(|p| p == "view_sprints"));
        Ok(WorkPackageSchemaView {
            project_id,
            type_id,
            profile,
            kind,
            editor,
            can_view_sprints,
        })
    }

    /// GET /api/v3/work_packages/schemas?filters=...
    pub async fn work_package_schema_collection_view(
        &self,
        viewer: &UserRecord,
        filters: Option<&str>,
    ) -> Result<Vec<WorkPackageSchemaView>, ApiError> {
        self.authorize_query_metadata(viewer).await?;
        let malformed =
            || ApiError::invalid_query("The query parameter 'filters' is missing or malformed.");
        let Some(raw) = filters else {
            return Err(malformed());
        };
        let pairs = parse_schema_filter_pairs(raw)?;
        let mut schemas = Vec::new();
        for (project_id, type_id) in pairs {
            if project_id <= 0 || type_id <= 0 {
                continue;
            }
            let project_visible = self
                .repo
                .visible_project_detail_record(viewer, &project_id.to_string())
                .await
                .map_err(|_| ApiError::internal())?
                .is_some();
            if !project_visible {
                continue;
            }
            if self
                .repo
                .find_type(type_id)
                .await
                .map_err(|_| ApiError::internal())?
                .is_none()
            {
                continue;
            }
            match self
                .work_package_schema_view(viewer, project_id, type_id)
                .await
            {
                Ok(view) => schemas.push(view),
                Err(error) if error.status_code() == 404 => continue,
                Err(error) => return Err(error),
            }
        }
        Ok(schemas)
    }

    /// GET /api/v3/actions. Mirrors ActionsAPI index (static v18.0.2 action list).
    pub async fn actions_list_view(
        &self,
        _viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<ActionsListView, ApiError> {
        let parsed = parse_filter_list(params.filters.as_deref())?;
        let mut normalized = Vec::new();
        let mut include_ids: Option<Vec<String>> = None;
        let mut exclude_ids: Vec<String> = Vec::new();
        for filter in parsed {
            if filter.key != "id" {
                return Err(ApiError::invalid_query(format!(
                    "Filters {} filter does not exist.",
                    humanize(&filter.key)
                )));
            }
            if filter.operator != "=" && filter.operator != "!" {
                return Err(ApiError::invalid_query(
                    "Filters Id is not set to one of the allowed values.",
                ));
            }
            if filter.operator == "=" {
                include_ids = Some(filter.values.clone());
            } else {
                exclude_ids.extend(filter.values.clone());
            }
            normalized.push(("id".into(), filter.operator, filter.values));
        }
        let filters_json = normalized_filters_json(&normalized);
        validate_no_orders(params.sort_by.as_deref())?;
        let settings = self
            .repo
            .configuration_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let max_page_size = if settings.maximum_api_v3_page_size > 0 {
            settings.maximum_api_v3_page_size
        } else {
            1000
        };
        let default_page_size = settings.per_page_options.first().copied().unwrap_or(20);
        let page = params.offset.as_deref().map(ruby_to_i).unwrap_or(1);
        let requested = params
            .page_size
            .as_deref()
            .map(ruby_to_i)
            .unwrap_or(default_page_size);
        let page_size = if requested == -1 || requested > max_page_size {
            max_page_size
        } else {
            requested
        };
        let matched: Vec<&str> = actions_data::ACTION_IDS
            .iter()
            .copied()
            .filter(|id| {
                if let Some(include) = &include_ids {
                    if !include.iter().any(|value| value == id) {
                        return false;
                    }
                }
                !exclude_ids.iter().any(|value| value == id)
            })
            .collect();
        let total = matched.len() as i64;
        let elements = if page_size > 0 && page >= 1 {
            let start = ((page - 1).saturating_mul(page_size)) as usize;
            matched
                .into_iter()
                .skip(start)
                .take(page_size as usize)
                .map(|id| ActionView { id: id.to_string() })
                .collect()
        } else {
            Vec::new()
        };
        Ok(ActionsListView {
            total,
            page,
            page_size,
            filters_json,
            elements,
        })
    }

    /// GET /api/v3/actions/:id. Mirrors ActionsAPI wildcard show.
    pub async fn action_detail_view(
        &self,
        _viewer: &UserRecord,
        id: &str,
    ) -> Result<ActionDetailView, ApiError> {
        if !actions_data::ACTION_IDS.contains(&id) {
            return Err(ApiError::not_found());
        }
        Ok(ActionDetailView { id: id.to_string() })
    }

    /// GET /api/v3/shares/:id. Mirrors SharesAPI route_param show + ShareRepresenter.
    pub async fn share_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<ShareDetailView, ApiError> {
        let record = self
            .repo
            .find_visible_share(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let project = self
            .project_detail_view(viewer, &record.project_id.to_string())
            .await?;
        let entity = self
            .work_package_detail_view(viewer, record.entity_id)
            .await?;
        let principal_id = record.principal_id.ok_or_else(ApiError::internal)?;
        let principal = self.user_detail_view(viewer, principal_id).await?;
        Ok(ShareDetailView {
            id: record.id,
            created_at: record.created_at,
            updated_at: record.updated_at,
            project_title: record.project_name,
            entity_title: record.entity_title,
            project,
            entity,
            principal,
            roles: record.roles,
        })
    }

    /// GET /api/v3/work_packages/:id/ai_text_actions. Mirrors AI::TextActionsByWorkPackageAPI.
    pub async fn work_package_ai_text_actions_view(
        &self,
        viewer: &UserRecord,
        key: &str,
    ) -> Result<WorkPackageAiActionsView, ApiError> {
        let not_found = || {
            ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            )
        };
        let Ok(id) = key.parse::<i64>() else {
            return Err(not_found());
        };
        let record = self
            .repo
            .find_visible_work_package(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(not_found)?;
        if !viewer.active_admin() {
            let permissions = self
                .repo
                .project_permissions(viewer, record.project_id)
                .await
                .map_err(|_| ApiError::internal())?;
            if !permissions
                .iter()
                .any(|permission| permission == "edit_work_packages")
            {
                return Err(ApiError::missing_permission());
            }
        }
        Ok(WorkPackageAiActionsView {
            work_package_id: record.id,
        })
    }

    /// GET /api/v3/projects/:id/ai_text_actions?typeId=:id. Mirrors AI::TextActionsByProjectAPI.
    pub async fn project_ai_text_actions_view(
        &self,
        viewer: &UserRecord,
        key: &str,
        type_id: i64,
    ) -> Result<ProjectAiActionsView, ApiError> {
        let project = self
            .repo
            .visible_project_detail_record(viewer, key)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        if !viewer.active_admin() {
            let permissions = self
                .repo
                .project_permissions(viewer, project.id)
                .await
                .map_err(|_| ApiError::internal())?;
            if !permissions
                .iter()
                .any(|permission| permission == "add_work_packages")
            {
                return Err(ApiError::missing_permission());
            }
        }
        let enabled = self
            .repo
            .list_enabled_types(project.id)
            .await
            .map_err(|_| ApiError::internal())?;
        if !enabled.iter().any(|item| item.id == type_id) {
            return Err(ApiError::not_found());
        }
        Ok(ProjectAiActionsView {
            project_id: project.id,
            type_id,
        })
    }

    /// GET /api/v3/queries/:id. Mirrors QueriesAPI show for global fixture queries (1/2).
    pub async fn query_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
        params: QueryDetailParams,
    ) -> Result<QueryDetailView, ApiError> {
        let mut record = self
            .repo
            .find_query_record(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let view_wp = self
            .repo
            .user_has_any_visible_work_package(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        if !view_wp || (!record.public && record.user_id != viewer.id) {
            return Err(ApiError::not_found());
        }
        if let Some(project_id) = record.project_id {
            let allowed = self
                .repo
                .user_has_work_package_permission_in_project(
                    viewer,
                    project_id,
                    "view_work_packages",
                )
                .await
                .map_err(|_| ApiError::internal())?;
            if !allowed {
                return Err(ApiError::not_found());
            }
        }
        let has_backlogs = match record.project_id {
            Some(project_id) => self
                .repo
                .project_enabled_modules(project_id)
                .await
                .map_err(|_| ApiError::internal())?
                .iter()
                .any(|module_name| module_name == "backlogs"),
            None => true,
        };
        let omit_results_highlighted =
            apply_query_detail_params(&mut record, &params, has_backlogs)?;
        let page_size_override = params
            .page_size
            .as_deref()
            .map(|raw| raw.trim().parse::<i64>().unwrap_or(0));
        let offset = params
            .offset
            .as_deref()
            .and_then(|raw| raw.trim().parse::<i64>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(1);
        let display_representation = params
            .display_representation
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let mut view = self
            .build_query_detail_view_inner(viewer, record, true, true, page_size_override, offset)
            .await?;
        view.display_representation = display_representation;
        view.omit_results_highlighted = omit_results_highlighted;
        Ok(view)
    }

    /// GET /api/v3/queries. Mirrors QueriesAPI index + QueryCollectionRepresenter.
    pub async fn queries_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<QueryCollectionView, ApiError> {
        if !self
            .repo
            .user_has_any_visible_work_package(viewer)
            .await
            .map_err(|_| ApiError::internal())?
        {
            return Err(ApiError::missing_permission());
        }
        if let Some(raw) = params.sort_by.as_deref() {
            let pairs = parse_sort_pairs(raw)?;
            if let Some((key, _)) = pairs.first() {
                let snake = camel_to_snake(key);
                let display = if snake == "id" {
                    "ID".to_string()
                } else {
                    humanize_phrase(key)
                };
                return Err(ApiError::invalid_query(format!(
                    "Orders {display} does not exist."
                )));
            }
        }
        let actor_ids = self
            .repo
            .project_filter_actor_ids(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        let (filters, filters_json) = parse_query_list_filters(
            params.filters.as_deref(),
            &actor_ids.visible_project_identifiers,
        )?;
        let records = self
            .repo
            .list_visible_queries(viewer, &filters)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut views = Vec::with_capacity(records.len());
        for record in records {
            views.push(
                self.build_query_detail_view_inner(viewer, record, true, false, None, 1)
                    .await?,
            );
        }
        Ok(QueryCollectionView {
            elements: views,
            filters_json: params.filters.as_deref().map(|_| filters_json),
        })
    }

    async fn build_query_detail_view(
        &self,
        viewer: &UserRecord,
        record: QueryRecord,
        include_highlighted_in_results: bool,
    ) -> Result<QueryDetailView, ApiError> {
        self.build_query_detail_view_inner(
            viewer,
            record,
            include_highlighted_in_results,
            true,
            None,
            1,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn build_query_detail_view_inner(
        &self,
        viewer: &UserRecord,
        record: QueryRecord,
        include_highlighted_in_results: bool,
        load_results: bool,
        page_size_override: Option<i64>,
        results_offset: i64,
    ) -> Result<QueryDetailView, ApiError> {
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let user = self.user_detail_view(viewer, record.user_id).await?;
        let entries = parse_query_filter_yaml(&record.filters);
        let mut filters = Vec::with_capacity(entries.len());
        let mut param_filters: Vec<serde_json::Value> = Vec::with_capacity(entries.len());
        let mut exec_filters = QueryExecutionFilters {
            group_by: record
                .group_by
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string),
            ..Default::default()
        };
        for (key, operator, values) in entries {
            let (type_name, name, schema_id, filter_id, v3_key) = match key.as_str() {
                "type_id" => ("TypeQueryFilter", "Type", "type", "type", "type"),
                "parent" => ("ParentQueryFilter", "Parent", "parent", "parent", "parent"),
                "status_id" => ("StatusQueryFilter", "Status", "status", "status", "status"),
                "assigned_to_id" => (
                    "AssigneeQueryFilter",
                    "Assignee",
                    "assignee",
                    "assignee",
                    "assignee",
                ),
                "target_version_id" => (
                    "TargetVersionQueryFilter",
                    "Target versions",
                    "targetVersion",
                    "targetVersion",
                    "targetVersion",
                ),
                "manual_sort" => (
                    "ManualSortQueryFilter",
                    "Manual sort order",
                    "manualSort",
                    "manualSort",
                    "manualSort",
                ),
                _ => return Err(ApiError::not_found()),
            };
            let operator_title = query_filter_instance_operator_title(&operator).to_string();
            let mut value_views = Vec::with_capacity(values.len());
            let mut param_values = Vec::new();
            match key.as_str() {
                "type_id" => {
                    for value in &values {
                        if value.is_empty() {
                            continue;
                        }
                        let type_id = value.parse::<i64>().map_err(|_| ApiError::internal())?;
                        exec_filters.type_ids.push(type_id);
                        let type_view = self
                            .repo
                            .find_type(type_id)
                            .await
                            .map_err(|_| ApiError::internal())?;
                        value_views.push(QueryFilterValueView {
                            path: format!("/types/{value}"),
                            title: type_view.map(|item| item.name),
                            templated: false,
                        });
                        param_values.push(serde_json::Value::String(value.clone()));
                    }
                }
                "parent" => {
                    for value in &values {
                        if value == "{id}" {
                            exec_filters.impossible = true;
                            value_views.push(QueryFilterValueView {
                                path: "/work_packages/{id}".to_string(),
                                title: None,
                                templated: true,
                            });
                            param_values.push(serde_json::Value::String("{id}".to_string()));
                            param_values.push(serde_json::Value::String("templated".to_string()));
                        } else {
                            let parsed_id = value.parse::<i64>().ok();
                            if let Some(wp_id) = parsed_id {
                                exec_filters.parent_ids.push(wp_id);
                            }
                            let title = match parsed_id {
                                Some(wp_id) => self
                                    .repo
                                    .find_visible_work_package(viewer, wp_id)
                                    .await
                                    .map_err(|_| ApiError::internal())?
                                    .map(|wp| wp.subject),
                                None => None,
                            };
                            value_views.push(QueryFilterValueView {
                                path: format!("/work_packages/{value}"),
                                title,
                                templated: false,
                            });
                            param_values.push(serde_json::Value::String(value.clone()));
                        }
                    }
                }
                "status_id" => {
                    if operator == "o" {
                        exec_filters.status_open = true;
                    } else {
                        for value in &values {
                            if value.is_empty() {
                                continue;
                            }
                            let status_id =
                                value.parse::<i64>().map_err(|_| ApiError::internal())?;
                            exec_filters.status_ids.push(status_id);
                            let status = self
                                .repo
                                .find_status(status_id)
                                .await
                                .map_err(|_| ApiError::internal())?;
                            value_views.push(QueryFilterValueView {
                                path: format!("/statuses/{value}"),
                                title: status.map(|item| item.name),
                                templated: false,
                            });
                            param_values.push(serde_json::Value::String(value.clone()));
                        }
                    }
                }
                "assigned_to_id" => {
                    for value in &values {
                        let user_id = value.parse::<i64>().map_err(|_| ApiError::internal())?;
                        exec_filters.assignee_ids.push(user_id);
                        let title = self
                            .repo
                            .user_profile(user_id)
                            .await
                            .map_err(|_| ApiError::internal())?
                            .map(|profile| Self::format_user_name(&profile, &settings.user_format));
                        value_views.push(QueryFilterValueView {
                            path: format!("/users/{value}"),
                            title,
                            templated: false,
                        });
                        param_values.push(serde_json::Value::String(value.clone()));
                    }
                }
                "target_version_id" => {
                    for value in &values {
                        let version_id = value.parse::<i64>().map_err(|_| ApiError::internal())?;
                        exec_filters.target_version_ids.push(version_id);
                        let title = self
                            .repo
                            .find_visible_version(viewer, version_id)
                            .await
                            .map_err(|_| ApiError::internal())?
                            .map(|version| version.name);
                        value_views.push(QueryFilterValueView {
                            path: format!("/versions/{value}"),
                            title,
                            templated: false,
                        });
                        param_values.push(serde_json::Value::String(value.clone()));
                    }
                }
                "manual_sort" => {
                    if operator == "ow" {
                        exec_filters.manual_sort_ow = true;
                    }
                }
                _ => unreachable!(),
            }
            filters.push(QueryFilterInstanceView {
                type_name: type_name.to_string(),
                name: name.to_string(),
                schema_id: schema_id.to_string(),
                filter_id: filter_id.to_string(),
                operator: operator.clone(),
                operator_title,
                values: value_views,
            });
            let mut spec = serde_json::Map::new();
            spec.insert(
                "operator".to_string(),
                serde_json::Value::String(operator.clone()),
            );
            spec.insert("values".to_string(), serde_json::Value::Array(param_values));
            let mut obj = serde_json::Map::new();
            obj.insert(v3_key.to_string(), serde_json::Value::Object(spec));
            param_filters.push(serde_json::Value::Object(obj));
        }
        let filters_param =
            serde_json::to_string(&serde_json::Value::Array(param_filters)).unwrap_or_default();
        let parsed_column_keys = parse_query_list_yaml(&record.column_names);
        let include_columns_in_results = !parsed_column_keys.is_empty();
        let column_keys: Vec<String> = if include_columns_in_results {
            parsed_column_keys
        } else {
            let mut keys: Vec<String> = vec![
                "id".into(),
                "subject".into(),
                "type".into(),
                "status".into(),
                "assigned_to".into(),
                "priority".into(),
            ];
            if record.project_id.is_none() {
                keys.push("project".into());
            }
            keys
        };
        let mut columns = Vec::with_capacity(column_keys.len());
        for key in column_keys {
            let ar = key.trim_start_matches(':');
            if let Some((column_id, caption)) = query_column_from_ar(ar) {
                columns.push(QueryMetadataItemView {
                    id: column_id.to_string(),
                    name: caption.to_string(),
                });
            }
        }
        let sort_pairs = parse_query_sort_yaml(&record.sort_criteria);
        let mut sort_by = Vec::with_capacity(sort_pairs.len());
        let mut sort_norm: Vec<(String, String)> = Vec::with_capacity(sort_pairs.len());
        for (column, direction) in sort_pairs {
            let Some((column_id, caption)) = query_column_from_ar(column.trim_start_matches(':'))
            else {
                return Err(ApiError::internal());
            };
            let direction_name = match direction.as_str() {
                "asc" => "Ascending",
                "desc" => "Descending",
                _ => return Err(ApiError::internal()),
            };
            sort_by.push(QuerySortByView {
                id: format!("{column_id}-{direction}"),
                name: format!("{caption} ({direction_name})"),
                displayable: column_id != "manualSorting",
                column_id: column_id.to_string(),
                column_name: caption.to_string(),
                direction: direction.clone(),
                direction_name: direction_name.to_string(),
            });
            sort_norm.push((column_id.to_string(), direction));
        }
        let sort_param = if sort_norm.is_empty() {
            None
        } else {
            Some(normalized_sort_json(&sort_norm))
        };
        let highlighted_keys = match record
            .highlighted_attributes
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(raw) => {
                let parsed = parse_query_list_yaml(raw);
                if parsed.is_empty() {
                    vec!["status".into(), "priority".into(), "due_date".into()]
                } else {
                    parsed
                }
            }
            None => vec!["status".into(), "priority".into(), "due_date".into()],
        };
        let mut highlighted_columns = Vec::new();
        for key in highlighted_keys {
            if let Some((column_id, caption)) = query_column_from_ar(key.trim_start_matches(':')) {
                highlighted_columns.push(QueryMetadataItemView {
                    id: column_id.to_string(),
                    name: caption.to_string(),
                });
            }
        }
        let timeline_labels_json = match record
            .timeline_labels
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(raw) if serde_json::from_str::<serde_json::Value>(raw).is_ok() => raw.to_string(),
            _ => "{}".to_string(),
        };
        let timestamps = match record
            .timestamps
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            Some(raw) => {
                let parsed = parse_query_list_yaml(raw);
                if parsed.is_empty() {
                    vec!["PT0S".to_string()]
                } else {
                    parsed
                }
            }
            None => vec!["PT0S".to_string()],
        };
        let timeline_zoom_level = match record.timeline_zoom_level {
            Some(0) => "days",
            Some(1) => "weeks",
            Some(2) => "months",
            Some(3) => "quarters",
            Some(4) => "years",
            _ => "auto",
        };
        let highlighting_mode_param = record
            .highlighting_mode
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let highlighting_mode = highlighting_mode_param
            .clone()
            .unwrap_or_else(|| "inline".to_string());
        let group_by = record
            .group_by
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .and_then(|name| {
                query_column_from_ar(name.trim_start_matches(':')).map(|(column_id, caption)| {
                    QueryMetadataItemView {
                        id: column_id.to_string(),
                        name: caption.to_string(),
                    }
                })
            });
        let manual_sorting = sort_by.iter().any(|item| item.column_id == "manualSorting");
        let results_page_size = page_size_override
            .unwrap_or(if manual_sorting { 250 } else { 20 })
            .max(0);
        let results_query_id = manual_sorting.then_some(record.id);
        let mut result_total = 0usize;
        let mut result_elements = Vec::new();
        let mut result_schemas = Vec::new();
        let mut result_groups = Vec::new();
        let mut results_total_sums: Option<WorkPackageSumsView> = None;
        if load_results {
            let mut exec_sorts: Vec<(String, String)> = Vec::new();
            for item in &sort_by {
                let column = match item.column_id.as_str() {
                    "status" => "status",
                    "manualSorting" => "manual_sorting",
                    "sprint" => "sprint",
                    "position" => "position",
                    "type" => "type",
                    "subject" => "subject",
                    "priority" => "priority",
                    "assignee" => "assigned_to",
                    "author" => "author",
                    "responsible" => "responsible",
                    "category" => "category",
                    "project" => "project",
                    "startDate" => "start_date",
                    "dueDate" => "due_date",
                    "percentageDone" => "done_ratio",
                    "estimatedTime" => "estimated_hours",
                    "remainingTime" => "remaining_hours",
                    "createdAt" => "created_at",
                    "updatedAt" => "updated_at",
                    "duration" => "duration",
                    "storyPoints" => "story_points",
                    "targetVersions" => "target_versions",
                    "observedInVersions" => "observed_in_versions",
                    "labels" => "labels",
                    _ => "id",
                };
                exec_sorts.push((column.to_string(), item.direction.clone()));
            }
            if let Some((_, manual_direction)) = exec_sorts
                .iter()
                .find(|(column, _)| column == "manual_sorting")
                .cloned()
            {
                if !exec_sorts.iter().any(|(column, _)| column == "id") {
                    exec_sorts.push(("id".to_string(), manual_direction));
                }
            } else if !exec_sorts.iter().any(|(column, _)| column == "id") {
                exec_sorts.push(("id".to_string(), "desc".to_string()));
            }
            let ids = self
                .repo
                .query_work_package_ids(
                    viewer,
                    record.id,
                    record.project_id,
                    record.include_subprojects,
                    &exec_filters,
                    &exec_sorts,
                    None,
                )
                .await
                .map_err(|_| ApiError::internal())?;
            result_total = ids.len();
            let page_ids: Vec<i64> = if results_page_size <= 0 {
                Vec::new()
            } else {
                let start = ((results_offset - 1) as i128 * results_page_size as i128)
                    .clamp(0, usize::MAX as i128) as usize;
                ids.iter()
                    .skip(start)
                    .take(results_page_size as usize)
                    .copied()
                    .collect()
            };
            for work_package_id in page_ids {
                result_elements.push(
                    self.work_package_detail_view(viewer, work_package_id)
                        .await?,
                );
            }
            let mut pairs: Vec<(i64, i64)> = Vec::new();
            for element in &result_elements {
                let pair = (element.record.project_id, element.record.type_id);
                if !pairs.contains(&pair) {
                    pairs.push(pair);
                }
            }
            for (project_id, type_id) in pairs {
                result_schemas.push(
                    self.work_package_schema_view(viewer, project_id, type_id)
                        .await?,
                );
            }
            let show_sums = record.display_sums;
            let include_costs = match record.project_id {
                Some(project_id) => self
                    .repo
                    .project_enabled_modules(project_id)
                    .await
                    .map_err(|_| ApiError::internal())?
                    .iter()
                    .any(|module| module == "costs"),
                None => true,
            };
            let (currency_format, currency_unit) = if show_sums {
                self.repo
                    .cost_currency_settings()
                    .await
                    .map_err(|_| ApiError::internal())?
            } else {
                (String::new(), String::new())
            };
            let zero_costs = if show_sums {
                format_currency_value(0.0, &currency_format, &currency_unit)
            } else {
                String::new()
            };
            if let Some(normalized_group) = record
                .group_by
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
            {
                let aggregates = self
                    .repo
                    .work_package_group_aggregates(&ids, normalized_group)
                    .await
                    .map_err(|_| ApiError::internal())?;
                let user_format =
                    if matches!(normalized_group, "assigned_to" | "author" | "responsible") {
                        Some(
                            self.repo
                                .instance_settings()
                                .await
                                .map_err(|_| ApiError::internal())?
                                .user_format,
                        )
                    } else {
                        None
                    };
                let scalar_links = |path: Option<String>| {
                    vec![WorkPackageGroupValueLinkView { path, title: None }]
                };
                let mut prepared: Vec<PreparedWorkPackageGroup> =
                    Vec::with_capacity(aggregates.len());
                for aggregate in aggregates {
                    let (value, links, sort_key) = match normalized_group {
                        "status" => (
                            aggregate.value.clone(),
                            scalar_links(aggregate.key_id.map(|id| format!("/statuses/{id}"))),
                            None,
                        ),
                        "priority" => (
                            aggregate.value.clone(),
                            scalar_links(aggregate.key_id.map(|id| format!("/priorities/{id}"))),
                            None,
                        ),
                        "type" => (
                            aggregate.value.clone(),
                            scalar_links(aggregate.key_id.map(|id| format!("/types/{id}"))),
                            None,
                        ),
                        "project" => (
                            aggregate.value.clone(),
                            scalar_links(aggregate.key_id.map(|id| format!("/projects/{id}"))),
                            None,
                        ),
                        "category" => (
                            aggregate.value.clone(),
                            scalar_links(aggregate.key_id.map(|id| format!("/categories/{id}"))),
                            None,
                        ),
                        "done_ratio" => (
                            aggregate.key_id.map(|percent| format!("{percent}%")),
                            scalar_links(None),
                            None,
                        ),
                        "assigned_to" | "author" | "responsible" => match aggregate.key_id {
                            Some(user_id) => {
                                let profile = self
                                    .repo
                                    .user_profile(user_id)
                                    .await
                                    .map_err(|_| ApiError::internal())?;
                                let name = profile.map(|profile| {
                                    Self::format_user_name(
                                        &profile,
                                        user_format.as_deref().unwrap_or("firstname_lastname"),
                                    )
                                });
                                (name, scalar_links(Some(format!("/users/{user_id}"))), None)
                            }
                            None => (None, scalar_links(None), None),
                        },
                        "target_versions" | "observed_in_versions" => {
                            let mut refs: Vec<(i64, String)> = Vec::new();
                            if let Some(key) = aggregate.value.as_deref() {
                                for part in key.split('.').filter(|part| !part.is_empty()) {
                                    if let Ok(version_id) = part.parse::<i64>() {
                                        if let Some(version) = self
                                            .repo
                                            .find_visible_version(viewer, version_id)
                                            .await
                                            .map_err(|_| ApiError::internal())?
                                        {
                                            refs.push((version_id, version.name));
                                        }
                                    }
                                }
                            }
                            let links: Vec<WorkPackageGroupValueLinkView> = refs
                                .iter()
                                .map(|(id, name)| WorkPackageGroupValueLinkView {
                                    path: Some(format!("/versions/{id}")),
                                    title: Some(name.clone()),
                                })
                                .collect();
                            let mut names: Vec<String> =
                                refs.iter().map(|(_, name)| name.clone()).collect();
                            names.sort();
                            let value = if names.is_empty() {
                                None
                            } else {
                                Some(names.join(", "))
                            };
                            let sort_key = if refs.is_empty() {
                                None
                            } else {
                                Some(
                                    refs.iter()
                                        .map(|(_, name)| name.to_lowercase())
                                        .collect::<Vec<_>>()
                                        .join(" "),
                                )
                            };
                            (value, links, sort_key)
                        }
                        "labels" => {
                            let mut refs: Vec<(i64, String)> = Vec::new();
                            if let Some(key) = aggregate.value.as_deref() {
                                for part in key.split('.').filter(|part| !part.is_empty()) {
                                    if let Ok(label_id) = part.parse::<i64>() {
                                        if let Some(label) = self
                                            .repo
                                            .find_label(label_id)
                                            .await
                                            .map_err(|_| ApiError::internal())?
                                        {
                                            refs.push((label_id, label.name));
                                        }
                                    }
                                }
                            }
                            let links: Vec<WorkPackageGroupValueLinkView> = refs
                                .iter()
                                .map(|(id, name)| WorkPackageGroupValueLinkView {
                                    path: Some(format!("/labels/{id}")),
                                    title: Some(name.clone()),
                                })
                                .collect();
                            let mut names: Vec<String> =
                                refs.iter().map(|(_, name)| name.clone()).collect();
                            names.sort();
                            let value = if names.is_empty() {
                                None
                            } else {
                                Some(names.join(", "))
                            };
                            let sort_key = if refs.is_empty() {
                                None
                            } else {
                                Some(
                                    refs.iter()
                                        .map(|(_, name)| name.to_lowercase())
                                        .collect::<Vec<_>>()
                                        .join(" "),
                                )
                            };
                            (value, links, sort_key)
                        }
                        _ => (aggregate.value.clone(), scalar_links(None), None),
                    };
                    prepared.push(PreparedWorkPackageGroup {
                        value,
                        count: usize::try_from(aggregate.count).unwrap_or(0),
                        aggregate,
                        links,
                        sort_key,
                    });
                }
                if matches!(
                    normalized_group,
                    "target_versions" | "observed_in_versions" | "labels"
                ) {
                    prepared.sort_by(|left, right| match (&left.sort_key, &right.sort_key) {
                        (Some(a), Some(b)) => a.cmp(b),
                        (Some(_), None) => std::cmp::Ordering::Less,
                        (None, Some(_)) => std::cmp::Ordering::Greater,
                        (None, None) => std::cmp::Ordering::Equal,
                    });
                }
                for prepared_group in prepared {
                    let aggregate = prepared_group.aggregate;
                    let sums = show_sums.then(|| WorkPackageSumsView {
                        estimated_hours: aggregate.estimated_hours,
                        story_points: aggregate.story_points,
                        percentage_done: weighted_percentage_done(
                            aggregate.estimated_hours,
                            aggregate.remaining_hours,
                        ),
                        remaining_hours: aggregate.remaining_hours,
                        include_costs,
                        overall_costs: zero_costs.clone(),
                        labor_costs: zero_costs.clone(),
                        material_costs: zero_costs.clone(),
                    });
                    result_groups.push(QueryGroupView {
                        value: prepared_group.value,
                        count: prepared_group.count,
                        links: prepared_group.links,
                        sums,
                    });
                }
            }
            if show_sums {
                let aggregate = self
                    .repo
                    .work_package_sums(&ids)
                    .await
                    .map_err(|_| ApiError::internal())?;
                results_total_sums = Some(WorkPackageSumsView {
                    estimated_hours: aggregate.estimated_hours,
                    story_points: aggregate.story_points,
                    percentage_done: weighted_percentage_done(
                        aggregate.estimated_hours,
                        aggregate.remaining_hours,
                    ),
                    remaining_hours: aggregate.remaining_hours,
                    include_costs,
                    overall_costs: zero_costs.clone(),
                    labor_costs: zero_costs.clone(),
                    material_costs: zero_costs,
                });
            }
        }
        let project = if load_results {
            match record.project_id {
                Some(project_id) => Some(
                    self.project_detail_view(viewer, &project_id.to_string())
                        .await?,
                ),
                None => None,
            }
        } else {
            None
        };
        Ok(QueryDetailView {
            id: record.id,
            name: record.name.clone(),
            starred: record.starred,
            created_at: record.created_at,
            updated_at: record.updated_at,
            filters,
            include_subprojects: record.include_subprojects,
            sums: record.display_sums,
            public: record.public,
            hidden: !record.has_views,
            timeline_visible: record.timeline_visible,
            show_hierarchies: record.show_hierarchies,
            timeline_zoom_level: timeline_zoom_level.to_string(),
            timeline_labels_json,
            timestamps,
            display_representation: None,
            highlighting_mode,
            highlighting_mode_param,
            user,
            sort_by,
            group_by,
            group_by_param: record
                .group_by
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_string),
            columns,
            highlighted_columns,
            filters_param,
            sort_param,
            project_id: record.project_id,
            project_title: record.project_title.clone(),
            project_identifier: record.project_identifier.clone(),
            include_columns_in_results,
            include_highlighted_in_results,
            project,
            result_total,
            result_elements,
            result_schemas,
            result_groups,
            results_page_size,
            results_offset,
            results_query_id,
            results_total_sums,
            omit_results_highlighted: false,
        })
    }

    /// GET /api/v3/queries/default and /api/v3/workspaces/:id/queries/default.
    pub async fn query_default_view(
        &self,
        viewer: &UserRecord,
        project_key: Option<&str>,
        mut params: WorkPackageCollectionParams,
    ) -> Result<QueryDefaultView, ApiError> {
        let timeline_visible = match params.timeline_visible.as_deref() {
            Some("true") => true,
            Some("false") => false,
            _ => false,
        };
        let timeline_zoom_level = match params
            .timeline_zoom_level
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            None => "auto".to_string(),
            Some(value @ ("days" | "weeks" | "months" | "quarters" | "years" | "auto")) => {
                value.to_string()
            }
            Some(_) => return Err(ApiError::internal()),
        };
        let highlighting_mode_param = params
            .highlighting_mode
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let highlighting_mode = highlighting_mode_param
            .clone()
            .unwrap_or_else(|| "inline".to_string());
        let valid_subset = parse_grape_boolean_param(params.valid_subset.as_deref())? == Some(true);
        let display_representation = params
            .display_representation
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let timeline_labels_json = match params.timeline_labels.as_deref() {
            Some(raw) => parse_query_timeline_labels(raw)?,
            None => "{}".to_string(),
        };
        let timestamps = match params.timestamps.as_deref() {
            Some(raw) => {
                let values = parse_query_timestamps(raw)?;
                if values.is_empty() {
                    vec!["PT0S".to_string()]
                } else {
                    values
                }
            }
            None => vec!["PT0S".to_string()],
        };
        let mut project_view: Option<ProjectDetailView> = None;
        let (project_id, project_identifier, project_title) = match project_key {
            Some(key) => {
                let project = self.project_detail_view(viewer, key).await?;
                if !self
                    .repo
                    .user_has_work_package_permission_in_project(
                        viewer,
                        project.id,
                        "view_work_packages",
                    )
                    .await
                    .map_err(|_| ApiError::internal())?
                {
                    return Err(ApiError::missing_permission());
                }
                let result = (
                    Some(project.id),
                    project.identifier.clone(),
                    project.name.clone(),
                );
                project_view = Some(project);
                result
            }
            None => {
                if !self
                    .repo
                    .user_has_any_visible_work_package(viewer)
                    .await
                    .map_err(|_| ApiError::internal())?
                {
                    return Err(ApiError::missing_permission());
                }
                (None, None, None)
            }
        };
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let user = self.user_detail_view(viewer, viewer.id).await?;
        params.apply_valid_subset = valid_subset;
        let mut collection = self
            .build_work_package_collection_view(
                viewer,
                project_id,
                project_identifier.clone(),
                params,
            )
            .await?;
        if valid_subset {
            collection.filters_param = strip_empty_filter_values(&collection.filters_param);
        }
        let request_columns = collection.columns_param.clone();
        let request_highlighted = collection.highlighted_attributes_param.clone();
        let request_group_by = collection.group_by_param.clone();
        let filters = self
            .build_default_query_filters(viewer, &collection.filters_param, &settings.user_format)
            .await?;
        let mut sort_by = Vec::new();
        if let Some(raw) = collection.sort_param.as_deref() {
            if let Ok(serde_json::Value::Array(entries)) =
                serde_json::from_str::<serde_json::Value>(raw)
            {
                for entry in entries {
                    let Some(pair) = entry.as_array() else {
                        continue;
                    };
                    let column = pair
                        .first()
                        .and_then(|value| value.as_str())
                        .unwrap_or_default();
                    let direction = pair
                        .get(1)
                        .and_then(|value| value.as_str())
                        .unwrap_or("asc");
                    let (column_id, caption) = match column {
                        "id" => ("id", "ID"),
                        "subject" => ("subject", "Subject"),
                        "type" => ("type", "Type"),
                        "status" => ("status", "Status"),
                        "assignee" => ("assignee", "Assignee"),
                        "priority" => ("priority", "Priority"),
                        "project" => ("project", "Project"),
                        "startDate" => ("startDate", "Start date"),
                        "dueDate" => ("dueDate", "Finish date"),
                        "duration" => ("duration", "Duration"),
                        "storyPoints" => ("storyPoints", "Story Points"),
                        "sprint" => ("sprint", "Sprint"),
                        "position" => ("position", "Position"),
                        "percentageDone" => ("percentageDone", "% Complete"),
                        "manualSorting" => ("manualSorting", "Manual sort order"),
                        other => (other, other),
                    };
                    let direction_name = if direction == "desc" {
                        "Descending"
                    } else {
                        "Ascending"
                    };
                    sort_by.push(QuerySortByView {
                        id: format!("{column_id}-{direction}"),
                        name: format!("{caption} ({direction_name})"),
                        displayable: column_id != "manualSorting",
                        column_id: column_id.to_string(),
                        column_name: caption.to_string(),
                        direction: direction.to_string(),
                        direction_name: direction_name.to_string(),
                    });
                }
            }
        }
        let mut columns = Vec::new();
        match request_columns.as_deref() {
            Some(column_ids) => {
                for column_id in column_ids {
                    columns.push(query_metadata_for_v3_column(column_id));
                }
            }
            None => {
                for (id, name) in [
                    ("id", "ID"),
                    ("subject", "Subject"),
                    ("type", "Type"),
                    ("status", "Status"),
                    ("assignee", "Assignee"),
                    ("priority", "Priority"),
                ] {
                    columns.push(QueryMetadataItemView {
                        id: id.to_string(),
                        name: name.to_string(),
                    });
                }
                if project_id.is_none() {
                    columns.push(QueryMetadataItemView {
                        id: "project".to_string(),
                        name: "Project".to_string(),
                    });
                }
            }
        }
        let highlighted_columns = match request_highlighted.as_deref() {
            Some(attribute_ids) => attribute_ids
                .iter()
                .map(|attribute_id| query_metadata_for_v3_column(attribute_id))
                .collect(),
            None => vec![
                QueryMetadataItemView {
                    id: "status".to_string(),
                    name: "Status".to_string(),
                },
                QueryMetadataItemView {
                    id: "priority".to_string(),
                    name: "Priority".to_string(),
                },
                QueryMetadataItemView {
                    id: "dueDate".to_string(),
                    name: "Finish date".to_string(),
                },
            ],
        };
        let group_by = request_group_by.as_deref().map(query_metadata_for_group_by);
        let can_create_query = match project_id {
            Some(project_id) => self
                .repo
                .project_permissions(viewer, project_id)
                .await
                .map_err(|_| ApiError::internal())?
                .iter()
                .any(|permission| permission == "save_queries"),
            None => self
                .repo
                .user_has_project_permission_with_module_in_any_project(
                    viewer,
                    &["save_queries"],
                    "work_package_tracking",
                )
                .await
                .map_err(|_| ApiError::internal())?,
        };
        let include_subprojects = collection.include_subprojects;
        let sums = collection.show_sums;
        let show_hierarchies = collection.show_hierarchies;
        Ok(QueryDefaultView {
            project: project_view,
            user,
            filters,
            include_subprojects,
            sums,
            show_hierarchies,
            project_id,
            project_title,
            project_identifier,
            sort_by,
            group_by,
            columns,
            highlighted_columns,
            timeline_visible,
            timeline_zoom_level,
            timeline_labels_json,
            timestamps,
            display_representation,
            highlighting_mode,
            highlighting_mode_param,
            collection,
            can_create_query,
        })
    }

    async fn build_default_query_filters(
        &self,
        viewer: &UserRecord,
        filters_param: &str,
        user_format: &str,
    ) -> Result<Vec<QueryFilterInstanceView>, ApiError> {
        let parsed: serde_json::Value = serde_json::from_str(filters_param)
            .unwrap_or_else(|_| serde_json::Value::Array(Vec::new()));
        let entries = parsed.as_array().cloned().unwrap_or_default();
        let mut out = Vec::new();
        for entry in entries {
            let Some(object) = entry.as_object() else {
                continue;
            };
            let Some((key, spec)) = object.iter().next() else {
                continue;
            };
            let Some(spec_object) = spec.as_object() else {
                continue;
            };
            let operator = spec_object
                .get("operator")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string();
            let values: Vec<String> = match spec_object.get("values") {
                Some(serde_json::Value::Array(items)) => items
                    .iter()
                    .filter_map(|item| item.as_str().map(|value| value.to_string()))
                    .collect(),
                _ => Vec::new(),
            };
            let (type_name, name, schema_id, filter_id) = match key.as_str() {
                "status" => ("StatusQueryFilter", "Status", "status", "status"),
                "type" => ("TypeQueryFilter", "Type", "type", "type"),
                "assignee" => ("AssigneeQueryFilter", "Assignee", "assignee", "assignee"),
                "targetVersion" => (
                    "TargetVersionQueryFilter",
                    "Target versions",
                    "targetVersion",
                    "targetVersion",
                ),
                "parent" => ("ParentQueryFilter", "Parent", "parent", "parent"),
                "manualSort" => (
                    "ManualSortQueryFilter",
                    "Manual sort order",
                    "manualSort",
                    "manualSort",
                ),
                "relatable" => (
                    "RelatableQueryFilter",
                    "Relatable",
                    "relatable",
                    "relatable",
                ),
                "typeahead" => ("SearchQueryFilter", "Autocomplete", "search", "search"),
                other => (other, other, other, other),
            };
            let mut value_views = Vec::new();
            match key.as_str() {
                "status" => {
                    if operator != "o" {
                        for value in &values {
                            if value.is_empty() {
                                continue;
                            }
                            let status_id =
                                value.parse::<i64>().map_err(|_| ApiError::internal())?;
                            let status = self
                                .repo
                                .find_status(status_id)
                                .await
                                .map_err(|_| ApiError::internal())?;
                            value_views.push(QueryFilterValueView {
                                path: format!("/statuses/{value}"),
                                title: status.map(|item| item.name),
                                templated: false,
                            });
                        }
                    }
                }
                "type" => {
                    for value in &values {
                        if value.is_empty() {
                            continue;
                        }
                        let type_id = value.parse::<i64>().map_err(|_| ApiError::internal())?;
                        let type_view = self
                            .repo
                            .find_type(type_id)
                            .await
                            .map_err(|_| ApiError::internal())?;
                        value_views.push(QueryFilterValueView {
                            path: format!("/types/{value}"),
                            title: type_view.map(|item| item.name),
                            templated: false,
                        });
                    }
                }
                "assignee" => {
                    for value in &values {
                        if value.is_empty() {
                            continue;
                        }
                        let user_id = value.parse::<i64>().map_err(|_| ApiError::internal())?;
                        let title = self
                            .repo
                            .user_profile(user_id)
                            .await
                            .map_err(|_| ApiError::internal())?
                            .map(|profile| Self::format_user_name(&profile, user_format));
                        value_views.push(QueryFilterValueView {
                            path: format!("/users/{value}"),
                            title,
                            templated: false,
                        });
                    }
                }
                "targetVersion" => {
                    for value in &values {
                        if value.is_empty() {
                            continue;
                        }
                        let version_id = value.parse::<i64>().map_err(|_| ApiError::internal())?;
                        let title = self
                            .repo
                            .find_visible_version(viewer, version_id)
                            .await
                            .map_err(|_| ApiError::internal())?
                            .map(|item| item.name);
                        value_views.push(QueryFilterValueView {
                            path: format!("/versions/{value}"),
                            title,
                            templated: false,
                        });
                    }
                }
                "parent" => {
                    for value in &values {
                        if value.is_empty() {
                            continue;
                        }
                        let wp_id = value.parse::<i64>().map_err(|_| ApiError::internal())?;
                        let title = self
                            .repo
                            .find_visible_work_package(viewer, wp_id)
                            .await
                            .map_err(|_| ApiError::internal())?
                            .map(|item| item.subject);
                        value_views.push(QueryFilterValueView {
                            path: format!("/work_packages/{value}"),
                            title,
                            templated: false,
                        });
                    }
                }
                _ => {}
            }
            out.push(QueryFilterInstanceView {
                type_name: type_name.to_string(),
                name: name.to_string(),
                schema_id: schema_id.to_string(),
                filter_id: filter_id.to_string(),
                operator,
                operator_title: query_filter_instance_operator_title(
                    spec_object
                        .get("operator")
                        .and_then(|value| value.as_str())
                        .unwrap_or_default(),
                )
                .to_string(),
                values: value_views,
            });
        }
        Ok(out)
    }

    /// GET /api/v3/work_packages and /api/v3/workspaces/:id/work_packages.
    pub async fn work_package_collection_view(
        &self,
        viewer: &UserRecord,
        project_key: Option<&str>,
        params: WorkPackageCollectionParams,
    ) -> Result<WorkPackageCollectionView, ApiError> {
        let (project_id, project_identifier) = match project_key {
            Some(key) => {
                let project = self.project_detail_view(viewer, key).await?;
                if !self
                    .repo
                    .user_has_work_package_permission_in_project(
                        viewer,
                        project.id,
                        "view_work_packages",
                    )
                    .await
                    .map_err(|_| ApiError::internal())?
                {
                    return Err(ApiError::missing_permission());
                }
                (Some(project.id), project.identifier.clone())
            }
            None => {
                if !self
                    .repo
                    .user_has_any_visible_work_package(viewer)
                    .await
                    .map_err(|_| ApiError::internal())?
                {
                    return Err(ApiError::missing_permission());
                }
                (None, None)
            }
        };
        self.build_work_package_collection_view(viewer, project_id, project_identifier, params)
            .await
    }

    /// GET /api/v3/work_packages/:id/available_relation_candidates.
    pub async fn available_relation_candidates_view(
        &self,
        viewer: &UserRecord,
        work_package_id: i64,
        params: WorkPackageCollectionParams,
    ) -> Result<WorkPackageCollectionView, ApiError> {
        self.work_package_detail_view(viewer, work_package_id)
            .await?;
        if params
            .valid_subset
            .as_deref()
            .is_some_and(|value| !value.trim().is_empty())
        {
            return Err(ApiError::internal());
        }
        self.build_work_package_collection_view(viewer, None, None, params)
            .await
    }

    async fn build_work_package_collection_view(
        &self,
        viewer: &UserRecord,
        project_id: Option<i64>,
        project_identifier: Option<String>,
        params: WorkPackageCollectionParams,
    ) -> Result<WorkPackageCollectionView, ApiError> {
        let valid_subset = params.apply_valid_subset;
        let has_backlogs = match project_id {
            Some(project_id) => self
                .repo
                .project_enabled_modules(project_id)
                .await
                .map_err(|_| ApiError::internal())?
                .iter()
                .any(|module_name| module_name == "backlogs"),
            None => true,
        };
        let group_by = match params.group_by.as_deref().map(str::trim) {
            Some(raw) if !raw.is_empty() => match raw {
                "status" | "status_id" => Some(("status", "status", "Status")),
                "assignee" | "assignedTo" | "assigned_to" | "assigned_to_id" => {
                    Some(("assigned_to", "assignee", "Assignee"))
                }
                "priority" | "priority_id" => Some(("priority", "priority", "Priority")),
                "type" | "type_id" => Some(("type", "type", "Type")),
                "project" | "project_id" => Some(("project", "project", "Project")),
                "author" | "author_id" => Some(("author", "author", "Author")),
                "responsible" | "responsible_id" => {
                    Some(("responsible", "responsible", "Accountable"))
                }
                "category" | "category_id" => Some(("category", "category", "Category")),
                "targetVersions" | "target_versions" => {
                    Some(("target_versions", "targetVersions", "Target versions"))
                }
                "observedInVersions" | "observed_in_versions" => Some((
                    "observed_in_versions",
                    "observedInVersions",
                    "Observed in versions",
                )),
                "percentageDone" | "done_ratio" => {
                    Some(("done_ratio", "percentageDone", "% Complete"))
                }
                "labels" => Some(("labels", "labels", "Labels")),
                other => {
                    if valid_subset {
                        None
                    } else {
                        return Err(ApiError::invalid_query(format!("Can't group by: {other}")));
                    }
                }
            },
            _ => None,
        };
        let group_by_param = group_by.map(|(param, _, _)| param.to_string());
        let needs_relation_type_ids = params
            .columns
            .as_deref()
            .map(|values| {
                values.iter().any(|value| {
                    collection_column_ar_name(value.trim()).starts_with("relations_to_type_")
                })
            })
            .unwrap_or(false);
        let relation_type_ids: Vec<i64> = if needs_relation_type_ids {
            self.repo
                .list_types()
                .await
                .map_err(|_| ApiError::internal())?
                .into_iter()
                .map(|type_view| type_view.id)
                .collect()
        } else {
            Vec::new()
        };
        let mut column_errors: Vec<ApiError> = Vec::new();
        let columns_param = match params.columns.as_deref() {
            Some(values) => {
                let mut normalized: Vec<String> = Vec::with_capacity(values.len());
                let mut seen_ar: Vec<String> = Vec::new();
                for value in values {
                    let raw = value.trim();
                    if raw.is_empty() {
                        continue;
                    }
                    let ar_name = collapse_custom_field_ar_name(&collection_column_ar_name(raw));
                    if seen_ar.contains(&ar_name) {
                        continue;
                    }
                    seen_ar.push(ar_name.clone());
                    if let Some(canonical) =
                        collection_column_canonical_from_ar(&ar_name, &relation_type_ids)
                    {
                        if !normalized.iter().any(|existing| existing == &canonical) {
                            normalized.push(canonical);
                        }
                    } else if !valid_subset {
                        column_errors.push(ApiError::invalid_query(format!(
                            "Invalid query column: {ar_name}"
                        )));
                    }
                }
                if valid_subset && normalized.is_empty() {
                    None
                } else {
                    Some(normalized)
                }
            }
            None => None,
        };
        let mut highlighted_errors: Vec<ApiError> = Vec::new();
        let highlighted_attributes_param = match params.highlighted_attributes.as_deref() {
            Some(values) => {
                let mut normalized = Vec::with_capacity(values.len());
                let mut invalid: Vec<String> = Vec::new();
                for value in values {
                    let trimmed = value.trim();
                    let attr = trimmed.rsplit('/').next().unwrap_or(trimmed);
                    let attr_ar = collection_column_ar_name(attr);
                    let canonical = match attr_ar.as_str() {
                        "status" | "status_id" => Some("status"),
                        "priority" | "priority_id" => Some("priority"),
                        "due_date" => Some("dueDate"),
                        _ => None,
                    };
                    match canonical {
                        Some(canonical) => normalized.push(canonical.to_string()),
                        None => {
                            if !valid_subset {
                                invalid.push(attr_ar);
                            }
                        }
                    }
                }
                if !invalid.is_empty() {
                    let names: Vec<String> =
                        invalid.iter().map(|name| ruby_capitalize(name)).collect();
                    highlighted_errors.push(ApiError::invalid_query(format!(
                        "Highlighted attributes Attribute(s) not highlightable: {}",
                        names.join(", ")
                    )));
                }
                if valid_subset && normalized.is_empty() {
                    None
                } else {
                    Some(normalized)
                }
            }
            None => {
                if valid_subset {
                    Some(vec![
                        "status".to_string(),
                        "priority".to_string(),
                        "dueDate".to_string(),
                    ])
                } else {
                    None
                }
            }
        };
        let mut validation_errors = highlighted_errors;
        validation_errors.extend(column_errors);
        if !validation_errors.is_empty() {
            return Err(ApiError::multiple_errors(validation_errors));
        }
        let had_filters_param = params.filters.is_some()
            || params.typeahead.is_some()
            || params.relatable_wp_id.is_some();
        let mut deduped: Vec<CollectionFilterSpec> = Vec::new();
        if let Some(raw) = params.filters.as_deref() {
            let parsed: serde_json::Value = serde_json::from_str(raw)
                .map_err(|error| ApiError::invalid_query(ruby_json_parse_error(raw, &error)))?;
            let entries = parsed
                .as_array()
                .ok_or_else(|| ApiError::invalid_query("Filters must be a JSON array."))?;
            for entry in entries {
                let object = entry
                    .as_object()
                    .ok_or_else(|| ApiError::invalid_query("Filter must be a JSON object."))?;
                let Some((key, spec)) = object.iter().next() else {
                    return Err(ApiError::invalid_query("Filter must be a JSON object."));
                };
                let spec_object = spec
                    .as_object()
                    .ok_or_else(|| ApiError::invalid_query("Filter must be a JSON object."))?;
                let operator = spec_object
                    .get("operator")
                    .and_then(|value| value.as_str())
                    .unwrap_or_default()
                    .to_string();
                let mut values = Vec::new();
                match spec_object.get("values") {
                    Some(serde_json::Value::Array(items)) => {
                        for item in items {
                            match item {
                                serde_json::Value::String(value) => values.push(value.clone()),
                                serde_json::Value::Number(value) => values.push(value.to_string()),
                                serde_json::Value::Bool(value) => values.push(value.to_string()),
                                serde_json::Value::Null => {}
                                other => values.push(other.to_string()),
                            }
                        }
                    }
                    Some(serde_json::Value::String(value)) => values.push(value.clone()),
                    Some(serde_json::Value::Number(value)) => values.push(value.to_string()),
                    _ => {}
                }
                let key = normalize_collection_filter_key(key);
                if let Some(existing) = deduped.iter_mut().find(|item| item.key == key) {
                    existing.operator = operator;
                    existing.values = values;
                } else {
                    deduped.push(CollectionFilterSpec {
                        key,
                        operator,
                        values,
                    });
                }
            }
        }
        if let Some(query) = params.typeahead.clone() {
            deduped.push(CollectionFilterSpec {
                key: "typeahead".to_string(),
                operator: "**".to_string(),
                values: vec![query],
            });
        }
        if let Some(wp_id) = params.relatable_wp_id {
            deduped.push(CollectionFilterSpec {
                key: "relatable".to_string(),
                operator: params
                    .relatable_operator
                    .clone()
                    .unwrap_or_else(|| "relates".to_string()),
                values: vec![wp_id.to_string()],
            });
        }
        if !had_filters_param {
            deduped.push(CollectionFilterSpec {
                key: "status".to_string(),
                operator: "o".to_string(),
                values: if valid_subset {
                    Vec::new()
                } else {
                    vec![String::new()]
                },
            });
        }
        if valid_subset {
            let needs_status_ids = deduped.iter().any(|filter| {
                filter.key == "status" && matches!(filter.operator.as_str(), "=" | "!")
            });
            let allowed_status_ids: Vec<i64> = if needs_status_ids {
                self.repo
                    .list_statuses()
                    .await
                    .map_err(|_| ApiError::internal())?
                    .into_iter()
                    .map(|status| status.id)
                    .collect()
            } else {
                Vec::new()
            };
            deduped.retain_mut(|filter| match filter.key.as_str() {
                "status" => match filter.operator.as_str() {
                    "=" | "!" => {
                        filter.values.retain(|value| {
                            let trimmed = value.trim();
                            if trimmed.is_empty() {
                                return false;
                            }
                            match trimmed.parse::<i64>() {
                                Ok(id) => allowed_status_ids.contains(&id) || id == -1,
                                Err(_) => false,
                            }
                        });
                        !filter.values.is_empty()
                    }
                    "o" | "to_do" | "in_progress" | "c" | "*" => {
                        filter.values.clear();
                        true
                    }
                    _ => false,
                },
                "subject" | "description" => {
                    if matches!(filter.operator.as_str(), "~" | "!~") {
                        filter.values.retain(|value| !value.trim().is_empty());
                        !filter.values.is_empty()
                    } else {
                        false
                    }
                }
                other => collection_filter_supported(other),
            });
        }
        let mut exec_filters = QueryExecutionFilters {
            group_by: group_by_param.clone(),
            ..Default::default()
        };
        for filter in &deduped {
            match filter.key.as_str() {
                "status" => {
                    let allowed_status_ids: Vec<i64> = self
                        .repo
                        .list_statuses()
                        .await
                        .map_err(|_| ApiError::internal())?
                        .into_iter()
                        .map(|status| status.id)
                        .collect();
                    match filter.operator.as_str() {
                        "o" => {
                            validate_optional_list_values("Status", filter, &allowed_status_ids)?;
                            exec_filters.status_open = true;
                        }
                        "to_do" => {
                            validate_optional_list_values("Status", filter, &allowed_status_ids)?;
                            exec_filters.status_to_do = true;
                        }
                        "in_progress" => {
                            validate_optional_list_values("Status", filter, &allowed_status_ids)?;
                            exec_filters.status_in_progress = true;
                        }
                        "c" => {
                            validate_optional_list_values("Status", filter, &allowed_status_ids)?;
                            exec_filters.status_closed = true;
                        }
                        "*" => {
                            validate_optional_list_values("Status", filter, &allowed_status_ids)?;
                            exec_filters.status_any = true;
                        }
                        "=" | "!" => {
                            match parse_list_filter_condition(
                                "Status",
                                filter,
                                &allowed_status_ids,
                                false,
                                viewer.id,
                            )? {
                                CollectionListFilterMode::In(ids, include_null) => {
                                    exec_filters.status_ids.extend(ids);
                                    exec_filters.status_in_null |= include_null;
                                }
                                CollectionListFilterMode::NotIn(ids) => {
                                    exec_filters.status_not_ids.extend(ids);
                                }
                                CollectionListFilterMode::Any => exec_filters.status_any = true,
                                CollectionListFilterMode::None => {}
                            }
                        }
                        _ => {
                            return Err(ApiError::invalid_query(
                                "Status Operator is not set to one of the allowed values.",
                            ))
                        }
                    }
                }
                "type" => {
                    if !matches!(filter.operator.as_str(), "=" | "!") {
                        return Err(ApiError::invalid_query(
                            "Type Operator is not set to one of the allowed values.",
                        ));
                    }
                    let allowed_type_ids: Vec<i64> = self
                        .repo
                        .list_types()
                        .await
                        .map_err(|_| ApiError::internal())?
                        .into_iter()
                        .map(|type_view| type_view.id)
                        .collect();
                    match parse_list_filter_condition(
                        "Type",
                        filter,
                        &allowed_type_ids,
                        false,
                        viewer.id,
                    )? {
                        CollectionListFilterMode::In(ids, include_null) => {
                            exec_filters.type_ids.extend(ids);
                            exec_filters.type_in_null |= include_null;
                        }
                        CollectionListFilterMode::NotIn(ids) => {
                            exec_filters.type_not_ids.extend(ids);
                        }
                        _ => {
                            return Err(ApiError::invalid_query(
                                "Type Operator is not set to one of the allowed values.",
                            ))
                        }
                    }
                }
                "assignee" => {
                    let allowed = self
                        .repo
                        .filter_principal_ids(viewer, project_id, false)
                        .await
                        .map_err(|_| ApiError::internal())?;
                    match parse_list_filter_condition(
                        "Assignee", filter, &allowed, true, viewer.id,
                    )? {
                        CollectionListFilterMode::In(ids, include_null) => {
                            exec_filters.assignee_ids.extend(ids);
                            exec_filters.assignee_in_null |= include_null;
                        }
                        CollectionListFilterMode::NotIn(ids) => {
                            exec_filters.assignee_not_ids.extend(ids);
                        }
                        CollectionListFilterMode::Any => exec_filters.assignee_any = true,
                        CollectionListFilterMode::None => exec_filters.assignee_none = true,
                    }
                }
                "responsible" => {
                    let allowed = self
                        .repo
                        .filter_principal_ids(viewer, project_id, false)
                        .await
                        .map_err(|_| ApiError::internal())?;
                    match parse_list_filter_condition(
                        "Accountable",
                        filter,
                        &allowed,
                        true,
                        viewer.id,
                    )? {
                        CollectionListFilterMode::In(ids, include_null) => {
                            exec_filters.responsible_ids.extend(ids);
                            exec_filters.responsible_in_null |= include_null;
                        }
                        CollectionListFilterMode::NotIn(ids) => {
                            exec_filters.responsible_not_ids.extend(ids);
                        }
                        CollectionListFilterMode::Any => exec_filters.responsible_any = true,
                        CollectionListFilterMode::None => exec_filters.responsible_none = true,
                    }
                }
                "category" => {
                    let Some(project_id) = project_id else {
                        return Err(ApiError::internal());
                    };
                    let allowed: Vec<i64> = self
                        .repo
                        .list_categories_for_project(project_id)
                        .await
                        .map_err(|_| ApiError::internal())?
                        .into_iter()
                        .map(|category| category.id)
                        .collect();
                    match parse_list_filter_condition(
                        "Category", filter, &allowed, false, viewer.id,
                    )? {
                        CollectionListFilterMode::In(ids, include_null) => {
                            exec_filters.category_ids.extend(ids);
                            exec_filters.category_in_null |= include_null;
                        }
                        CollectionListFilterMode::NotIn(ids) => {
                            exec_filters.category_not_ids.extend(ids);
                        }
                        CollectionListFilterMode::Any => exec_filters.category_any = true,
                        CollectionListFilterMode::None => exec_filters.category_none = true,
                    }
                }
                "targetVersion" => {
                    let allowed_ids = self.version_filter_allowed_ids(viewer, project_id).await?;
                    match filter.operator.as_str() {
                        "=" | "!" => {
                            let ids =
                                parse_version_filter_ids("Target versions", filter, &allowed_ids)?;
                            if filter.operator == "=" {
                                exec_filters.target_version_ids.extend(ids);
                            } else {
                                exec_filters.target_version_not_ids.extend(ids);
                            }
                        }
                        "*" | "!*" | "o" | "c" | "l" => {
                            validate_optional_list_values("Target versions", filter, &allowed_ids)?;
                            match filter.operator.as_str() {
                                "*" => exec_filters.target_version_any = true,
                                "!*" => exec_filters.target_version_none = true,
                                "o" => {
                                    exec_filters.target_version_status = Some("open".to_string())
                                }
                                "c" => {
                                    exec_filters.target_version_status = Some("closed".to_string())
                                }
                                "l" => {
                                    exec_filters.target_version_status = Some("locked".to_string())
                                }
                                _ => {}
                            }
                        }
                        _ => {
                            return Err(ApiError::invalid_query(
                                "Target versions Operator is not set to one of the allowed values.",
                            ))
                        }
                    }
                }
                "observedInVersion" => {
                    let allowed_ids = self.version_filter_allowed_ids(viewer, project_id).await?;
                    match filter.operator.as_str() {
                        "=" | "!" => {
                            let ids = parse_version_filter_ids(
                                "Observed in versions",
                                filter,
                                &allowed_ids,
                            )?;
                            if filter.operator == "=" {
                                exec_filters.observed_in_version_ids.extend(ids);
                            } else {
                                exec_filters.observed_in_version_not_ids.extend(ids);
                            }
                        }
                        "*" | "!*" | "o" | "c" | "l" => {
                            validate_optional_list_values(
                                "Observed in versions",
                                filter,
                                &allowed_ids,
                            )?;
                            match filter.operator.as_str() {
                                "*" => exec_filters.observed_in_version_any = true,
                                "!*" => exec_filters.observed_in_version_none = true,
                                "o" => {
                                    exec_filters.observed_in_version_status =
                                        Some("open".to_string())
                                }
                                "c" => {
                                    exec_filters.observed_in_version_status =
                                        Some("closed".to_string())
                                }
                                "l" => {
                                    exec_filters.observed_in_version_status =
                                        Some("locked".to_string())
                                }
                                _ => {}
                            }
                        }
                        _ => {
                            return Err(ApiError::invalid_query(
                                "Observed in versions Operator is not set to one of the allowed values.",
                            ))
                        }
                    }
                }
                "id" => {
                    let target = match filter.operator.as_str() {
                        "=" => &mut exec_filters.id_in,
                        "!" => &mut exec_filters.id_not_in,
                        _ => {
                            return Err(ApiError::invalid_query(
                                "Id Operator is not set to one of the allowed values.",
                            ))
                        }
                    };
                    for value in &filter.values {
                        if value.is_empty() {
                            continue;
                        }
                        let id = value.parse::<i64>().map_err(|_| {
                            ApiError::invalid_query("Id filter has invalid values.")
                        })?;
                        target.push(id);
                    }
                }
                "project" => {
                    let negated = match filter.operator.as_str() {
                        "=" => false,
                        "!" => true,
                        _ => {
                            return Err(ApiError::invalid_query(
                                "Project Operator is not set to one of the allowed values.",
                            ))
                        }
                    };
                    for value in &filter.values {
                        if value.is_empty() {
                            continue;
                        }
                        let id = value.parse::<i64>().map_err(|_| {
                            ApiError::invalid_query("Project filter has invalid values.")
                        })?;
                        let visible = self
                            .repo
                            .visible_project_detail_record(viewer, &id.to_string())
                            .await
                            .map_err(|_| ApiError::internal())?
                            .is_some();
                        if !visible {
                            return Err(ApiError::invalid_query(
                                "Project filter has invalid values.",
                            ));
                        }
                        if negated {
                            exec_filters.project_not_in.push(id);
                        } else {
                            exec_filters.project_in.push(id);
                        }
                    }
                }
                "priority" => {
                    if !matches!(filter.operator.as_str(), "=" | "!") {
                        return Err(ApiError::invalid_query(
                            "Priority Operator is not set to one of the allowed values.",
                        ));
                    }
                    let allowed_priority_ids: Vec<i64> = self
                        .repo
                        .list_priorities()
                        .await
                        .map_err(|_| ApiError::internal())?
                        .into_iter()
                        .filter(|priority| priority.is_active)
                        .map(|priority| priority.id)
                        .collect();
                    match parse_list_filter_condition(
                        "Priority",
                        filter,
                        &allowed_priority_ids,
                        false,
                        viewer.id,
                    )? {
                        CollectionListFilterMode::In(ids, include_null) => {
                            exec_filters.priority_in.extend(ids);
                            exec_filters.priority_in_null |= include_null;
                        }
                        CollectionListFilterMode::NotIn(ids) => {
                            exec_filters.priority_not_in.extend(ids);
                        }
                        _ => {
                            return Err(ApiError::invalid_query(
                                "Priority Operator is not set to one of the allowed values.",
                            ))
                        }
                    }
                }
                "author" => {
                    if !matches!(filter.operator.as_str(), "=" | "!") {
                        return Err(ApiError::invalid_query(
                            "Author Operator is not set to one of the allowed values.",
                        ));
                    }
                    let allowed_author_ids = self
                        .repo
                        .filter_principal_ids(viewer, project_id, true)
                        .await
                        .map_err(|_| ApiError::internal())?;
                    match parse_list_filter_condition(
                        "Author",
                        filter,
                        &allowed_author_ids,
                        true,
                        viewer.id,
                    )? {
                        CollectionListFilterMode::In(ids, include_null) => {
                            exec_filters.author_in.extend(ids);
                            exec_filters.author_in_null |= include_null;
                        }
                        CollectionListFilterMode::NotIn(ids) => {
                            exec_filters.author_not_in.extend(ids);
                        }
                        _ => {
                            return Err(ApiError::invalid_query(
                                "Author Operator is not set to one of the allowed values.",
                            ))
                        }
                    }
                }
                "subject" => {
                    let negated = match filter.operator.as_str() {
                        "~" => false,
                        "!~" => true,
                        _ => {
                            return Err(ApiError::invalid_query(
                                "Subject Operator is not set to one of the allowed values.",
                            ))
                        }
                    };
                    if !filter.values.iter().any(|value| !value.trim().is_empty()) {
                        return Err(ApiError::invalid_query("Subject can't be blank."));
                    }
                    for value in &filter.values {
                        let value = value.trim();
                        if value.is_empty() {
                            continue;
                        }
                        if negated {
                            exec_filters.subject_not_terms.push(value.to_string());
                        } else {
                            exec_filters.subject_terms.push(value.to_string());
                        }
                    }
                }
                "description" => {
                    let negated = match filter.operator.as_str() {
                        "~" => false,
                        "!~" => true,
                        _ => {
                            return Err(ApiError::invalid_query(
                                "Description Operator is not set to one of the allowed values.",
                            ))
                        }
                    };
                    if !filter.values.iter().any(|value| !value.trim().is_empty()) {
                        return Err(ApiError::invalid_query("Description can't be blank."));
                    }
                    for value in &filter.values {
                        let value = value.trim();
                        if value.is_empty() {
                            continue;
                        }
                        if negated {
                            exec_filters.description_not_terms.push(value.to_string());
                        } else {
                            exec_filters.description_terms.push(value.to_string());
                        }
                    }
                }
                "startDate" | "dueDate" => {
                    let is_start = filter.key == "startDate";
                    let label = if is_start {
                        "Start date"
                    } else {
                        "Finish date"
                    };
                    let (from, to, _, empty) =
                        parse_date_filter_condition(label, &filter.operator, &filter.values, true)?;
                    if is_start {
                        exec_filters.start_date_from = from;
                        exec_filters.start_date_to = to;
                        exec_filters.start_date_empty = empty;
                    } else {
                        exec_filters.due_date_from = from;
                        exec_filters.due_date_to = to;
                        exec_filters.due_date_empty = empty;
                    }
                }
                "createdAt" | "updatedAt" => {
                    let is_created = filter.key == "createdAt";
                    let label = if is_created {
                        "Created on"
                    } else {
                        "Updated on"
                    };
                    let (from, to, end_of_day_upper, _) = parse_date_filter_condition(
                        label,
                        &filter.operator,
                        &filter.values,
                        false,
                    )?;
                    if is_created {
                        exec_filters.created_at_from = from;
                        exec_filters.created_at_to = to;
                        exec_filters.created_at_end_of_day_upper = end_of_day_upper;
                    } else {
                        exec_filters.updated_at_from = from;
                        exec_filters.updated_at_to = to;
                        exec_filters.updated_at_end_of_day_upper = end_of_day_upper;
                    }
                }
                "percentageDone" => {
                    exec_filters.percentage_done_filter =
                        Some(parse_numeric_filter_condition("% complete", filter)?);
                }
                "estimatedTime" => {
                    exec_filters.estimated_hours_filter =
                        Some(parse_numeric_filter_condition("Work", filter)?);
                }
                "duration" => {
                    exec_filters.duration_filter =
                        Some(parse_numeric_filter_condition("Duration", filter)?);
                }
                "isMilestone" => {
                    exec_filters.is_milestone =
                        Some(parse_boolean_filter_condition("Is milestone", filter)?);
                }
                "watcher" => {
                    if !matches!(filter.operator.as_str(), "=" | "!") {
                        return Err(ApiError::invalid_query(
                            "Watcher Operator is not set to one of the allowed values.",
                        ));
                    }
                    let mut allowed = Vec::new();
                    if self
                        .repo
                        .can_view_work_package_watchers(viewer, project_id)
                        .await
                        .map_err(|_| ApiError::internal())?
                    {
                        allowed = self
                            .repo
                            .filter_principal_ids(viewer, project_id, true)
                            .await
                            .map_err(|_| ApiError::internal())?;
                    }
                    match parse_list_filter_condition("Watcher", filter, &allowed, true, viewer.id)?
                    {
                        CollectionListFilterMode::In(ids, include_null) => {
                            exec_filters.watcher_ids.extend(ids);
                            if include_null {
                                exec_filters.watcher_ids.push(-1);
                            }
                        }
                        CollectionListFilterMode::NotIn(ids) => {
                            exec_filters.watcher_not_ids.extend(ids);
                        }
                        _ => {
                            return Err(ApiError::invalid_query(
                                "Watcher Operator is not set to one of the allowed values.",
                            ))
                        }
                    }
                }
                "sharedWithMe" => {
                    let operator_valid = matches!(filter.operator.as_str(), "=" | "!");
                    let mut errors: Vec<&str> = Vec::new();
                    if !operator_valid {
                        errors.push("Operator is not set to one of the allowed values.");
                    }
                    let present: Vec<&str> = filter
                        .values
                        .iter()
                        .map(|value| value.trim())
                        .filter(|value| !value.is_empty())
                        .collect();
                    if operator_valid && present.is_empty() {
                        errors.push("can't be blank.");
                    }
                    let mut unique_present: Vec<&str> = Vec::new();
                    for value in &present {
                        if !unique_present.contains(value) {
                            unique_present.push(value);
                        }
                    }
                    let values_valid = present.iter().all(|value| *value == "t" || *value == "f")
                        && unique_present.len() == present.len();
                    if !values_valid {
                        errors.push("filter has invalid values.");
                    }
                    if present.len() > 1 {
                        errors.push("only one value allowed");
                    }
                    if !errors.is_empty() {
                        return Err(ApiError::invalid_query(format!(
                            "Shared with me {}",
                            errors.join(" and ")
                        )));
                    }
                    let filtering_for_true = (filter.operator == "=" && present == ["t"])
                        || (filter.operator == "!" && present == ["f"]);
                    exec_filters.shared_with_me = Some(filtering_for_true);
                }
                "assigneeOrGroup" => {
                    let allowed = self
                        .repo
                        .filter_principal_ids(viewer, project_id, false)
                        .await
                        .map_err(|_| ApiError::internal())?;
                    match parse_list_filter_condition(
                        "Assignee or belonging group",
                        filter,
                        &allowed,
                        true,
                        viewer.id,
                    )? {
                        CollectionListFilterMode::Any | CollectionListFilterMode::None => {
                            return Err(ApiError::internal());
                        }
                        CollectionListFilterMode::In(ids, _) => {
                            let mut expanded = ids.clone();
                            expanded.extend(
                                self.repo
                                    .group_member_user_ids(&ids)
                                    .await
                                    .map_err(|_| ApiError::internal())?,
                            );
                            expanded.extend(
                                self.repo
                                    .user_group_ids(&ids)
                                    .await
                                    .map_err(|_| ApiError::internal())?,
                            );
                            expanded.sort_unstable();
                            expanded.dedup();
                            exec_filters.assignee_or_group_in = Some(expanded);
                        }
                        CollectionListFilterMode::NotIn(ids) => {
                            let mut expanded = ids.clone();
                            expanded.extend(
                                self.repo
                                    .group_member_user_ids(&ids)
                                    .await
                                    .map_err(|_| ApiError::internal())?,
                            );
                            expanded.extend(
                                self.repo
                                    .user_group_ids(&ids)
                                    .await
                                    .map_err(|_| ApiError::internal())?,
                            );
                            expanded.sort_unstable();
                            expanded.dedup();
                            exec_filters.assignee_or_group_not_in = Some(expanded);
                        }
                    }
                }
                "sharedWithUser" => {
                    let operator_valid = matches!(filter.operator.as_str(), "=" | "&=" | "*");
                    let mut errors: Vec<&str> = Vec::new();
                    if !operator_valid {
                        errors.push("Operator is not set to one of the allowed values.");
                    }
                    let present: Vec<&str> = filter
                        .values
                        .iter()
                        .map(|value| value.trim())
                        .filter(|value| !value.is_empty())
                        .collect();
                    if operator_valid
                        && matches!(filter.operator.as_str(), "=" | "&=")
                        && present.is_empty()
                    {
                        errors.push("can't be blank.");
                    }
                    let allowed = self
                        .repo
                        .shareable_principal_ids(viewer)
                        .await
                        .map_err(|_| ApiError::internal())?;
                    let mut unique_raw: Vec<&str> = Vec::new();
                    for value in &filter.values {
                        let raw = value.as_str();
                        if !unique_raw.contains(&raw) {
                            unique_raw.push(raw);
                        }
                    }
                    let values_valid = unique_raw.iter().all(|value| {
                        *value == "me"
                            || value
                                .parse::<i64>()
                                .map(|id| allowed.contains(&id))
                                .unwrap_or(false)
                    });
                    if !values_valid {
                        errors.push("filter has invalid values.");
                    }
                    if !errors.is_empty() {
                        return Err(ApiError::invalid_query(format!(
                            "Shared with users {}",
                            errors.join(" and ")
                        )));
                    }
                    let mut replaced_ids: Vec<i64> = Vec::new();
                    let mut has_me = false;
                    for value in &filter.values {
                        if value == "me" {
                            has_me = true;
                        } else if let Ok(id) = value.parse::<i64>() {
                            replaced_ids.push(id);
                        }
                    }
                    if has_me {
                        replaced_ids.push(viewer.id);
                    }
                    let querying_for_self = replaced_ids.len() == 1 && replaced_ids[0] == viewer.id;
                    let scope_project_ids = if querying_for_self {
                        None
                    } else {
                        Some(
                            self.repo
                                .projects_allowed_to_permission(viewer, "view_shared_work_packages")
                                .await
                                .map_err(|_| ApiError::internal())?,
                        )
                    };
                    exec_filters.shared_with_user_scope_project_ids = scope_project_ids;
                    match filter.operator.as_str() {
                        "=" => {
                            exec_filters.shared_with_user_any = Some(replaced_ids);
                        }
                        "&=" => {
                            exec_filters.shared_with_user_all = replaced_ids;
                        }
                        "*" => {
                            exec_filters.shared_with_user_any_share = true;
                        }
                        _ => {}
                    }
                }
                "label" => {
                    let (_, labels) = self
                        .repo
                        .list_labels_page(None, 10_000, 0)
                        .await
                        .map_err(|_| ApiError::internal())?;
                    let allowed: Vec<i64> = labels.into_iter().map(|label| label.id).collect();
                    match parse_list_optional_filter("Labels", filter, &allowed)? {
                        CollectionListFilterMode::Any => exec_filters.label_any = true,
                        CollectionListFilterMode::None => exec_filters.label_none = true,
                        CollectionListFilterMode::In(mut ids, include_null) => {
                            if include_null {
                                ids.push(-1);
                            }
                            exec_filters.label_ids.extend(ids);
                        }
                        CollectionListFilterMode::NotIn(ids) => {
                            exec_filters.label_not_ids.extend(ids);
                        }
                    }
                }
                "datesInterval" => {
                    if filter.operator != "<>d" {
                        return Err(ApiError::invalid_query(
                            "Date range Operator is not set to one of the allowed values.",
                        ));
                    }
                    let from_raw = filter
                        .values
                        .first()
                        .map(|value| value.trim())
                        .unwrap_or("");
                    let to_raw = filter.values.get(1).map(|value| value.trim()).unwrap_or("");
                    if from_raw.is_empty() && to_raw.is_empty() {
                        return Err(ApiError::invalid_query("Date range can't be blank."));
                    }
                    if !from_raw.is_empty() && !is_iso_date(from_raw) {
                        return Err(ApiError::invalid_query("Date range is not a valid date."));
                    }
                    if !to_raw.is_empty() && !is_iso_date(to_raw) {
                        return Err(ApiError::invalid_query("Date range is not a valid date."));
                    }
                    if from_raw.is_empty() {
                        return Err(ApiError::internal());
                    }
                    exec_filters.dates_interval_from = Some(from_raw.to_string());
                    if !to_raw.is_empty() {
                        exec_filters.dates_interval_to = Some(to_raw.to_string());
                    }
                }
                "ancestor" => {
                    let visible_ids: Vec<i64> = self
                        .repo
                        .query_work_package_ids(
                            viewer,
                            0,
                            project_id,
                            true,
                            &QueryExecutionFilters::default(),
                            &[("id".to_string(), "asc".to_string())],
                            None,
                        )
                        .await
                        .map_err(|_| ApiError::internal())?;
                    let (negated, ids) =
                        parse_huge_list_filter("Descendants of", filter, &visible_ids)?;
                    if negated {
                        exec_filters.ancestor_not_ids.extend(ids);
                    } else {
                        if ids.is_empty() {
                            exec_filters.impossible = true;
                        }
                        exec_filters.ancestor_ids.extend(ids);
                    }
                }
                "memberOfGroup" => {
                    let (_, groups) = self
                        .repo
                        .list_groups_page(10_000, 0)
                        .await
                        .map_err(|_| ApiError::internal())?;
                    let allowed: Vec<i64> = groups.into_iter().map(|group| group.id).collect();
                    let mode = parse_list_optional_filter("Assignee's group", filter, &allowed)?;
                    let group_ids: Vec<i64> = match &mode {
                        CollectionListFilterMode::Any | CollectionListFilterMode::None => {
                            allowed.clone()
                        }
                        CollectionListFilterMode::In(ids, _)
                        | CollectionListFilterMode::NotIn(ids) => ids.clone(),
                    };
                    let user_ids = if group_ids.is_empty() {
                        Vec::new()
                    } else {
                        self.repo
                            .group_member_user_ids(&group_ids)
                            .await
                            .map_err(|_| ApiError::internal())?
                    };
                    match mode {
                        CollectionListFilterMode::Any | CollectionListFilterMode::In(_, _) => {
                            exec_filters.group_assignee_in = Some(user_ids);
                        }
                        CollectionListFilterMode::None | CollectionListFilterMode::NotIn(_) => {
                            exec_filters.group_assignee_not_in = Some(user_ids);
                        }
                    }
                }
                "assignedToRole" => {
                    let allowed = self
                        .repo
                        .assigned_role_ids()
                        .await
                        .map_err(|_| ApiError::internal())?;
                    let mode = parse_list_optional_filter("Assignee's role", filter, &allowed)?;
                    let role_ids: Vec<i64> = match &mode {
                        CollectionListFilterMode::Any | CollectionListFilterMode::None => {
                            allowed.clone()
                        }
                        CollectionListFilterMode::In(ids, _)
                        | CollectionListFilterMode::NotIn(ids) => ids.clone(),
                    };
                    let effective_project_id = match mode {
                        CollectionListFilterMode::Any | CollectionListFilterMode::None => None,
                        _ => project_id,
                    };
                    let user_ids = if role_ids.is_empty() {
                        Vec::new()
                    } else {
                        self.repo
                            .role_member_user_ids(&role_ids, effective_project_id)
                            .await
                            .map_err(|_| ApiError::internal())?
                    };
                    match mode {
                        CollectionListFilterMode::Any | CollectionListFilterMode::In(_, _) => {
                            exec_filters.role_assignee_in = Some(user_ids);
                        }
                        CollectionListFilterMode::None | CollectionListFilterMode::NotIn(_) => {
                            exec_filters.role_assignee_not_in = Some(user_ids);
                        }
                    }
                }
                "subjectOr" => {
                    if filter.operator != "**" {
                        return Err(ApiError::invalid_query(
                            "Subject or id Operator is not set to one of the allowed values.",
                        ));
                    }
                    let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                    if !has_present {
                        return Err(ApiError::invalid_query(
                            "Subject or id can't be blank. and is invalid.",
                        ));
                    }
                    let text = filter
                        .values
                        .first()
                        .map(|value| value.trim().to_string())
                        .unwrap_or_default();
                    let ids: Option<Vec<i64>> = filter
                        .values
                        .iter()
                        .map(|value| value.trim().parse::<i64>().ok())
                        .collect();
                    let ids = ids.unwrap_or_default();
                    if text.split_whitespace().next().is_none() && ids.is_empty() {
                        return Err(ApiError::invalid_query(
                            "Subject or id can't be blank. and is invalid.",
                        ));
                    }
                    exec_filters.subject_or = Some(SubjectOrCondition { text, ids });
                }
                "comment" => {
                    let invalid_op = || {
                        ApiError::invalid_query(
                            "Comment Operator is not set to one of the allowed values.",
                        )
                    };
                    let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                    if !has_present {
                        return Err(ApiError::invalid_query("Comment can't be blank."));
                    }
                    let value = filter.values.first().cloned().unwrap_or_default();
                    match filter.operator.as_str() {
                        "~" => {
                            exec_filters.comment_filter =
                                Some(TextFilterCondition::Contains(value));
                        }
                        "!~" => {
                            exec_filters.comment_filter =
                                Some(TextFilterCondition::NotContains(value));
                        }
                        _ => return Err(invalid_op()),
                    }
                }
                "search" => {
                    if filter.operator != "**" {
                        return Err(ApiError::invalid_query(
                            "Search Operator is not set to one of the allowed values.",
                        ));
                    }
                    let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                    if !has_present {
                        return Err(ApiError::invalid_query(
                            "Search can't be blank. and is invalid.",
                        ));
                    }
                    let value = filter
                        .values
                        .first()
                        .map(|value| value.trim().to_string())
                        .unwrap_or_default();
                    if value.split_whitespace().next().is_none() {
                        return Err(ApiError::invalid_query(
                            "Search can't be blank. and is invalid.",
                        ));
                    }
                    exec_filters.search_filter = Some(value);
                }
                "attachmentFileName" | "attachmentContent" => {
                    let is_file_name = filter.key == "attachmentFileName";
                    let label = if is_file_name {
                        "Attachment file name"
                    } else {
                        "Attachment content"
                    };
                    if filter.operator != "~" && filter.operator != "!~" {
                        return Err(ApiError::invalid_query(format!(
                            "{label} Operator is not set to one of the allowed values."
                        )));
                    }
                    let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                    if !has_present {
                        return Err(ApiError::invalid_query(format!("{label} can't be blank.")));
                    }
                    let value = filter.values.first().cloned().unwrap_or_default();
                    let condition = if filter.operator == "!~" {
                        TextFilterCondition::NotContains(value)
                    } else {
                        TextFilterCondition::Contains(value)
                    };
                    if is_file_name {
                        exec_filters.attachment_file_name_filter = Some(condition);
                    } else {
                        exec_filters.attachment_content_filter = Some(condition);
                    }
                }
                "relates" | "precedes" | "follows" | "duplicates" | "duplicated" | "blocks"
                | "blocked" | "partof" | "includes" | "requires" | "required" => {
                    let (kind, label) = match filter.key.as_str() {
                        "relates" => (RelationFilterKind::Relates, "Related to"),
                        "precedes" => (RelationFilterKind::Precedes, "Precedes"),
                        "follows" => (RelationFilterKind::Follows, "Follows"),
                        "duplicates" => (RelationFilterKind::Duplicates, "Duplicates"),
                        "duplicated" => (RelationFilterKind::Duplicated, "Duplicated by"),
                        "blocks" => (RelationFilterKind::Blocks, "Blocks"),
                        "blocked" => (RelationFilterKind::Blocked, "Blocked by"),
                        "partof" => (RelationFilterKind::Partof, "Part of"),
                        "includes" => (RelationFilterKind::Includes, "Includes"),
                        "requires" => (RelationFilterKind::Requires, "Requires"),
                        _ => (RelationFilterKind::Required, "Required"),
                    };
                    let visible_ids: Vec<i64> = self
                        .repo
                        .query_work_package_ids(
                            viewer,
                            0,
                            project_id,
                            true,
                            &QueryExecutionFilters::default(),
                            &[("id".to_string(), "asc".to_string())],
                            None,
                        )
                        .await
                        .map_err(|_| ApiError::internal())?;
                    let (negated, ids) = parse_huge_list_filter(label, filter, &visible_ids)?;
                    if !negated && ids.is_empty() {
                        exec_filters.impossible = true;
                    }
                    exec_filters.relation_filters.push(RelationFilterCondition {
                        kind,
                        ids,
                        negated,
                    });
                }
                "parent" => {
                    let operator_valid = matches!(filter.operator.as_str(), "=" | "!");
                    let mut errors: Vec<&str> = Vec::new();
                    if !operator_valid {
                        errors.push("Operator is not set to one of the allowed values.");
                    }
                    let request_present =
                        filter.values.iter().any(|value| !value.trim().is_empty());
                    if operator_valid && !request_present {
                        errors.push("can't be blank.");
                    }
                    let visible_ids: Vec<i64> = self
                        .repo
                        .query_work_package_ids(
                            viewer,
                            0,
                            project_id,
                            true,
                            &QueryExecutionFilters::default(),
                            &[("id".to_string(), "asc".to_string())],
                            None,
                        )
                        .await
                        .map_err(|_| ApiError::internal())?;
                    let visible_strings: Vec<String> =
                        visible_ids.iter().map(|id| id.to_string()).collect();
                    let mut unique_values: Vec<&str> = Vec::new();
                    for value in &filter.values {
                        let raw = value.as_str();
                        if !unique_values.contains(&raw) {
                            unique_values.push(raw);
                        }
                    }
                    let values_valid = unique_values.iter().all(|value| {
                        *value == "{id}"
                            || *value == "templated"
                            || visible_strings.iter().any(|id| id == value)
                    });
                    if !values_valid {
                        errors.push("filter has invalid values.");
                    }
                    if !errors.is_empty() {
                        return Err(ApiError::invalid_query(format!(
                            "Parent {}",
                            errors.join(" and ")
                        )));
                    }
                    for value in unique_values {
                        if value == "{id}" || value == "templated" {
                            continue;
                        }
                        let id = value.parse::<i64>().map_err(|_| {
                            ApiError::invalid_query("Parent filter has invalid values.")
                        })?;
                        if filter.operator == "=" {
                            exec_filters.parent_ids.push(id);
                        } else {
                            exec_filters.parent_not_ids.push(id);
                        }
                    }
                    if filter.operator == "=" && exec_filters.parent_ids.is_empty() {
                        exec_filters.impossible = true;
                    }
                }
                "subprojectId" => {
                    let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
                    let mut errors: Vec<&str> = Vec::new();
                    if !operator_valid {
                        errors.push("Operator is not set to one of the allowed values.");
                    }
                    let present: Vec<&str> = filter
                        .values
                        .iter()
                        .map(|value| value.trim())
                        .filter(|value| !value.is_empty())
                        .collect();
                    let requires_values = matches!(filter.operator.as_str(), "=" | "!");
                    if requires_values && present.is_empty() {
                        errors.push("can't be blank.");
                    }
                    let allowed_ids: Vec<i64> = match project_id {
                        Some(pid) => self
                            .repo
                            .list_visible_subproject_ids(viewer, pid)
                            .await
                            .map_err(|_| ApiError::internal())?,
                        None => Vec::new(),
                    };
                    let mut value_error = false;
                    let mut seen: Vec<&str> = Vec::new();
                    let mut ids: Vec<i64> = Vec::new();
                    for raw in &present {
                        if seen.contains(raw) {
                            value_error = true;
                            continue;
                        }
                        seen.push(raw);
                        match raw.parse::<i64>() {
                            Ok(id) if allowed_ids.contains(&id) => ids.push(id),
                            _ => value_error = true,
                        }
                    }
                    if value_error {
                        errors.push("filter has invalid values.");
                    }
                    if !errors.is_empty() {
                        return Err(ApiError::invalid_query(format!(
                            "Including subproject {}",
                            errors.join(" and ")
                        )));
                    }
                    match filter.operator.as_str() {
                        "*" | "!*" => {
                            let Some(pid) = project_id else {
                                return Err(ApiError::internal());
                            };
                            let mode = if filter.operator == "*" {
                                SubprojectFilterMode::Any
                            } else {
                                SubprojectFilterMode::None
                            };
                            exec_filters.subproject_filter = Some(SubprojectFilterCondition {
                                project_id: pid,
                                mode,
                                values: Vec::new(),
                            });
                        }
                        "=" | "!" => {
                            let Some(pid) = project_id else {
                                return Err(ApiError::internal());
                            };
                            let mode = if filter.operator == "=" {
                                SubprojectFilterMode::Equals
                            } else {
                                SubprojectFilterMode::NotEquals
                            };
                            exec_filters.subproject_filter = Some(SubprojectFilterCondition {
                                project_id: pid,
                                mode,
                                values: ids,
                            });
                        }
                        _ => {}
                    }
                }
                "onlySubprojectId" => {
                    let operator_valid = matches!(filter.operator.as_str(), "=" | "!");
                    let mut errors: Vec<&str> = Vec::new();
                    if !operator_valid {
                        errors.push("Operator is not set to one of the allowed values.");
                    }
                    let present: Vec<&str> = filter
                        .values
                        .iter()
                        .map(|value| value.trim())
                        .filter(|value| !value.is_empty())
                        .collect();
                    if operator_valid && present.is_empty() {
                        errors.push("can't be blank.");
                    }
                    let allowed_ids: Vec<i64> = match project_id {
                        Some(pid) => self
                            .repo
                            .list_visible_subproject_ids(viewer, pid)
                            .await
                            .map_err(|_| ApiError::internal())?,
                        None => Vec::new(),
                    };
                    let mut value_error = false;
                    let mut seen: Vec<&str> = Vec::new();
                    let mut ids: Vec<i64> = Vec::new();
                    for raw in &present {
                        if seen.contains(raw) {
                            value_error = true;
                            continue;
                        }
                        seen.push(raw);
                        match raw.parse::<i64>() {
                            Ok(id) if allowed_ids.contains(&id) => ids.push(id),
                            _ => value_error = true,
                        }
                    }
                    if value_error {
                        errors.push("filter has invalid values.");
                    }
                    if !errors.is_empty() {
                        return Err(ApiError::invalid_query(format!(
                            "Only subproject {}",
                            errors.join(" and ")
                        )));
                    }
                    if operator_valid {
                        if filter.operator == "=" {
                            exec_filters.only_subproject_ids = Some(ids);
                        } else {
                            let remaining: Vec<i64> = allowed_ids
                                .iter()
                                .filter(|id| !ids.contains(id))
                                .copied()
                                .collect();
                            exec_filters.only_subproject_ids = Some(remaining);
                        }
                    }
                }
                "projectPhaseDefinition" => {
                    let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
                    let mut errors: Vec<&str> = Vec::new();
                    if !operator_valid {
                        errors.push("Operator is not set to one of the allowed values.");
                    }
                    let present: Vec<&str> = filter
                        .values
                        .iter()
                        .map(|value| value.trim())
                        .filter(|value| !value.is_empty())
                        .collect();
                    let requires_values = matches!(filter.operator.as_str(), "=" | "!");
                    if requires_values && present.is_empty() {
                        errors.push("can't be blank.");
                    }
                    let has_view_phases = match project_id {
                        Some(pid) => self
                            .repo
                            .project_permissions(viewer, pid)
                            .await
                            .map_err(|_| ApiError::internal())?
                            .iter()
                            .any(|permission| permission == "view_project_phases"),
                        None => self
                            .repo
                            .user_has_project_permission_in_any_project(
                                viewer,
                                &["view_project_phases"],
                            )
                            .await
                            .map_err(|_| ApiError::internal())?,
                    };
                    let allowed_ids: Vec<i64> = if has_view_phases {
                        self.repo
                            .list_phase_definitions()
                            .await
                            .map_err(|_| ApiError::internal())?
                            .into_iter()
                            .map(|definition| definition.id)
                            .collect()
                    } else {
                        Vec::new()
                    };
                    let mut value_error = false;
                    let mut seen: Vec<&str> = Vec::new();
                    let mut ids: Vec<i64> = Vec::new();
                    for raw in &present {
                        if seen.contains(raw) {
                            value_error = true;
                            continue;
                        }
                        seen.push(raw);
                        match raw.parse::<i64>() {
                            Ok(id) if allowed_ids.contains(&id) => ids.push(id),
                            _ => value_error = true,
                        }
                    }
                    if value_error {
                        errors.push("filter has invalid values.");
                    }
                    if !errors.is_empty() {
                        return Err(ApiError::invalid_query(format!(
                            "Project phase {}",
                            errors.join(" and ")
                        )));
                    }
                    match filter.operator.as_str() {
                        "*" => exec_filters.project_phase_definition_any = true,
                        "!*" => exec_filters.project_phase_definition_none = true,
                        "=" => exec_filters.project_phase_definition_ids = ids,
                        "!" => exec_filters.project_phase_definition_not_ids = ids,
                        _ => {}
                    }
                }
                "manualSort" => {
                    if filter.operator == "ow" {
                        exec_filters.manual_sort_ow = true;
                    } else {
                        return Err(ApiError::invalid_query(
                            "Manual sort order Operator is not set to one of the allowed values.",
                        ));
                    }
                }
                "relatable" => {
                    if filter.operator != "relates" {
                        return Err(ApiError::invalid_query(
                            "Relatable Operator is not set to one of the allowed values.",
                        ));
                    }
                    if let Some(value) = filter.values.first() {
                        let id = value.parse::<i64>().map_err(|_| {
                            ApiError::invalid_query("Relatable is not set to a valid value.")
                        })?;
                        exec_filters.relatable_wp_id = Some(id);
                    }
                }
                "typeahead" => {
                    if filter.operator != "**" {
                        return Err(ApiError::invalid_query(
                            "Autocomplete Operator is not set to one of the allowed values.",
                        ));
                    }
                    let mut terms = Vec::new();
                    for value in &filter.values {
                        for part in value.split_whitespace() {
                            terms.push(part.to_string());
                        }
                    }
                    if terms.is_empty() {
                        return Err(ApiError::invalid_query("Autocomplete can't be blank."));
                    }
                    exec_filters.typeahead_terms.extend(terms);
                }
                other => {
                    return Err(ApiError::invalid_query(format!(
                        "Filters {other} does not exist."
                    )))
                }
            }
        }
        let filters_param = serialize_collection_filters(&deduped);

        let mut sort_criteria: Vec<(String, String)> = vec![("id".to_string(), "asc".to_string())];
        if let Some(raw) = params.sort_by.as_deref() {
            let parsed: serde_json::Value = serde_json::from_str(raw).map_err(|error| {
                ApiError::invalid_query(query_json_gem_parse_error(raw, &error))
            })?;
            let entries = parsed
                .as_array()
                .ok_or_else(|| ApiError::invalid_query("SortBy must be a JSON array."))?;
            if !entries.is_empty() {
                let mut parsed_sorts: Vec<(String, String)> = Vec::new();
                for entry in entries {
                    let (attribute, direction) = match entry {
                        serde_json::Value::Array(pair) => {
                            let attribute = pair
                                .first()
                                .and_then(|value| value.as_str())
                                .unwrap_or_default()
                                .to_string();
                            let direction = pair
                                .get(1)
                                .and_then(|value| value.as_str())
                                .unwrap_or("asc");
                            (
                                attribute,
                                if direction == "desc" { "desc" } else { "asc" }.to_string(),
                            )
                        }
                        serde_json::Value::String(value) => {
                            let mut parts = value.split(':');
                            let attribute = parts.next().unwrap_or_default().to_string();
                            let direction = parts.next().unwrap_or("asc");
                            (
                                attribute,
                                if direction == "desc" { "desc" } else { "asc" }.to_string(),
                            )
                        }
                        _ => continue,
                    };
                    let Some(internal) = query_v3_column_to_ar(&attribute) else {
                        if valid_subset {
                            continue;
                        }
                        return Err(ApiError::invalid_query(format!(
                            "Can't sort by column: {attribute}"
                        )));
                    };
                    if matches!(internal, "sprint" | "position" | "story_points") && !has_backlogs {
                        if valid_subset {
                            continue;
                        }
                        return Err(ApiError::invalid_query(format!(
                            "Can't sort by column: {internal}"
                        )));
                    }
                    parsed_sorts.push((internal.to_string(), direction));
                    if parsed_sorts.len() == 3 {
                        break;
                    }
                }
                sort_criteria = parsed_sorts;
            }
        }
        let sort_param = if sort_criteria.is_empty() {
            None
        } else {
            let pairs: Vec<Vec<String>> = sort_criteria
                .iter()
                .map(|(column, direction)| {
                    vec![v3_sort_column(column).to_string(), direction.clone()]
                })
                .collect();
            Some(serde_json::to_string(&pairs).unwrap_or_default())
        };

        let show_sums = parse_collection_bool(params.show_sums.as_deref(), false);
        let show_hierarchies = if params.group_by.is_some() && params.show_hierarchies.is_none() {
            false
        } else {
            parse_collection_bool(params.show_hierarchies.as_deref(), true)
        };
        let highlighting_mode_param = params
            .highlighting_mode
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        if let Some(mode) = highlighting_mode_param.as_deref() {
            if !matches!(mode, "inline" | "none" | "status" | "type" | "priority") {
                return Err(ApiError::invalid_query(
                    "Highlight mode is not set to one of the allowed values.",
                ));
            }
        }
        if let Some(zoom) = params
            .timeline_zoom_level
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
        {
            if !matches!(
                zoom,
                "days" | "weeks" | "months" | "quarters" | "years" | "auto"
            ) {
                return Err(ApiError::internal());
            }
        }
        if let Some(raw) = params.timeline_labels.as_deref() {
            parse_query_timeline_labels(raw)?;
        }
        let timestamps_param = match params.timestamps.as_deref() {
            Some(raw) => {
                let values = parse_query_timestamps(raw)?;
                if values.is_empty() || (values.len() == 1 && values[0] == "PT0S") {
                    None
                } else {
                    Some(values.join(","))
                }
            }
            None => None,
        };
        if let Some((normalized_group, _, _)) = group_by {
            if params.show_hierarchies.is_some() && show_hierarchies {
                return Err(ApiError::invalid_query(format!(
                    "Display mode is mutually exclusive with group by '{normalized_group}'. You cannot activate both."
                )));
            }
        }
        let include_subprojects =
            parse_collection_bool(params.include_subprojects.as_deref(), true);
        let page = params
            .offset
            .as_deref()
            .and_then(|value| value.parse::<i64>().ok())
            .filter(|value| *value > 0)
            .unwrap_or(1);
        let maximum_page_size = 1000_i64;
        let resolved_page_size = match params
            .page_size
            .as_deref()
            .and_then(|value| value.parse::<i64>().ok())
        {
            Some(value) if value == -1 || value > maximum_page_size => maximum_page_size,
            Some(value) => value.min(maximum_page_size),
            None => {
                let default = if params.default_page_size > 0 {
                    params.default_page_size
                } else {
                    20
                };
                default.min(maximum_page_size)
            }
        };
        let ids = self
            .repo
            .query_work_package_ids(
                viewer,
                0,
                project_id,
                include_subprojects,
                &exec_filters,
                &sort_criteria,
                None,
            )
            .await
            .map_err(|_| ApiError::internal())?;
        let total = ids.len();
        let include_costs = match project_id {
            Some(project_id) => self
                .repo
                .project_enabled_modules(project_id)
                .await
                .map_err(|_| ApiError::internal())?
                .iter()
                .any(|module| module == "costs"),
            None => true,
        };
        let (currency_format, currency_unit) = if show_sums {
            self.repo
                .cost_currency_settings()
                .await
                .map_err(|_| ApiError::internal())?
        } else {
            (String::new(), String::new())
        };
        let zero_costs = if show_sums {
            format_currency_value(0.0, &currency_format, &currency_unit)
        } else {
            String::new()
        };
        let total_sums = if show_sums {
            let aggregate = self
                .repo
                .work_package_sums(&ids)
                .await
                .map_err(|_| ApiError::internal())?;
            Some(WorkPackageSumsView {
                estimated_hours: aggregate.estimated_hours,
                story_points: aggregate.story_points,
                percentage_done: weighted_percentage_done(
                    aggregate.estimated_hours,
                    aggregate.remaining_hours,
                ),
                remaining_hours: aggregate.remaining_hours,
                include_costs,
                overall_costs: zero_costs.clone(),
                labor_costs: zero_costs.clone(),
                material_costs: zero_costs.clone(),
            })
        } else {
            None
        };
        let groups = if let Some((normalized_group, group_link, group_title)) = group_by {
            let aggregates = self
                .repo
                .work_package_group_aggregates(&ids, normalized_group)
                .await
                .map_err(|_| ApiError::internal())?;
            let user_format =
                if matches!(normalized_group, "assigned_to" | "author" | "responsible") {
                    Some(
                        self.repo
                            .instance_settings()
                            .await
                            .map_err(|_| ApiError::internal())?
                            .user_format,
                    )
                } else {
                    None
                };
            let scalar_links =
                |path: Option<String>| vec![WorkPackageGroupValueLinkView { path, title: None }];
            let mut prepared: Vec<PreparedWorkPackageGroup> = Vec::with_capacity(aggregates.len());
            for aggregate in aggregates {
                let (value, links, sort_key) = match normalized_group {
                    "status" => (
                        aggregate.value.clone(),
                        scalar_links(
                            aggregate
                                .key_id
                                .map(|status_id| format!("/statuses/{status_id}")),
                        ),
                        None,
                    ),
                    "assigned_to" | "author" | "responsible" => match aggregate.key_id {
                        Some(user_id) => {
                            let profile = self
                                .repo
                                .user_profile(user_id)
                                .await
                                .map_err(|_| ApiError::internal())?;
                            let name = profile.map(|profile| {
                                Self::format_user_name(
                                    &profile,
                                    user_format.as_deref().unwrap_or("firstname_lastname"),
                                )
                            });
                            (name, scalar_links(Some(format!("/users/{user_id}"))), None)
                        }
                        None => (None, scalar_links(None), None),
                    },
                    "priority" => (
                        aggregate.value.clone(),
                        scalar_links(
                            aggregate
                                .key_id
                                .map(|priority_id| format!("/priorities/{priority_id}")),
                        ),
                        None,
                    ),
                    "type" => (
                        aggregate.value.clone(),
                        scalar_links(aggregate.key_id.map(|type_id| format!("/types/{type_id}"))),
                        None,
                    ),
                    "project" => (
                        aggregate.value.clone(),
                        scalar_links(
                            aggregate
                                .key_id
                                .map(|project_id| format!("/projects/{project_id}")),
                        ),
                        None,
                    ),
                    "category" => (
                        aggregate.value.clone(),
                        scalar_links(
                            aggregate
                                .key_id
                                .map(|category_id| format!("/categories/{category_id}")),
                        ),
                        None,
                    ),
                    "done_ratio" => (
                        aggregate.key_id.map(|percent| format!("{percent}%")),
                        scalar_links(None),
                        None,
                    ),
                    "target_versions" | "observed_in_versions" => {
                        let mut refs: Vec<(i64, String)> = Vec::new();
                        if let Some(key) = aggregate.value.as_deref() {
                            for part in key.split('.').filter(|part| !part.is_empty()) {
                                if let Ok(version_id) = part.parse::<i64>() {
                                    if let Some(version) = self
                                        .repo
                                        .find_visible_version(viewer, version_id)
                                        .await
                                        .map_err(|_| ApiError::internal())?
                                    {
                                        refs.push((version_id, version.name));
                                    }
                                }
                            }
                        }
                        let links: Vec<WorkPackageGroupValueLinkView> = refs
                            .iter()
                            .map(|(id, name)| WorkPackageGroupValueLinkView {
                                path: Some(format!("/versions/{id}")),
                                title: Some(name.clone()),
                            })
                            .collect();
                        let mut names: Vec<String> =
                            refs.iter().map(|(_, name)| name.clone()).collect();
                        names.sort();
                        let value = if names.is_empty() {
                            None
                        } else {
                            Some(names.join(", "))
                        };
                        let sort_key = if refs.is_empty() {
                            None
                        } else {
                            Some(
                                refs.iter()
                                    .map(|(_, name)| name.to_lowercase())
                                    .collect::<Vec<_>>()
                                    .join(" "),
                            )
                        };
                        (value, links, sort_key)
                    }
                    "labels" => {
                        let mut refs: Vec<(i64, String)> = Vec::new();
                        if let Some(key) = aggregate.value.as_deref() {
                            for part in key.split('.').filter(|part| !part.is_empty()) {
                                if let Ok(label_id) = part.parse::<i64>() {
                                    if let Some(label) = self
                                        .repo
                                        .find_label(label_id)
                                        .await
                                        .map_err(|_| ApiError::internal())?
                                    {
                                        refs.push((label_id, label.name));
                                    }
                                }
                            }
                        }
                        let links: Vec<WorkPackageGroupValueLinkView> = refs
                            .iter()
                            .map(|(id, name)| WorkPackageGroupValueLinkView {
                                path: Some(format!("/labels/{id}")),
                                title: Some(name.clone()),
                            })
                            .collect();
                        let mut names: Vec<String> =
                            refs.iter().map(|(_, name)| name.clone()).collect();
                        names.sort();
                        let value = if names.is_empty() {
                            None
                        } else {
                            Some(names.join(", "))
                        };
                        let sort_key = if refs.is_empty() {
                            None
                        } else {
                            Some(
                                refs.iter()
                                    .map(|(_, name)| name.to_lowercase())
                                    .collect::<Vec<_>>()
                                    .join(" "),
                            )
                        };
                        (value, links, sort_key)
                    }
                    _ => (aggregate.value.clone(), scalar_links(None), None),
                };
                prepared.push(PreparedWorkPackageGroup {
                    value,
                    count: usize::try_from(aggregate.count).unwrap_or(0),
                    aggregate,
                    links,
                    sort_key,
                });
            }
            if matches!(
                normalized_group,
                "target_versions" | "observed_in_versions" | "labels"
            ) {
                prepared.sort_by(|left, right| match (&left.sort_key, &right.sort_key) {
                    (Some(a), Some(b)) => a.cmp(b),
                    (Some(_), None) => std::cmp::Ordering::Less,
                    (None, Some(_)) => std::cmp::Ordering::Greater,
                    (None, None) => std::cmp::Ordering::Equal,
                });
            }
            let mut groups = Vec::with_capacity(prepared.len());
            for prepared in prepared {
                let aggregate = prepared.aggregate;
                let sums = show_sums.then(|| WorkPackageSumsView {
                    estimated_hours: aggregate.estimated_hours,
                    story_points: aggregate.story_points,
                    percentage_done: weighted_percentage_done(
                        aggregate.estimated_hours,
                        aggregate.remaining_hours,
                    ),
                    remaining_hours: aggregate.remaining_hours,
                    include_costs,
                    overall_costs: zero_costs.clone(),
                    labor_costs: zero_costs.clone(),
                    material_costs: zero_costs.clone(),
                });
                groups.push(WorkPackageGroupView {
                    value: prepared.value,
                    count: prepared.count,
                    sums,
                    links: prepared.links,
                    group_by_link: group_link.to_string(),
                    group_by_title: group_title.to_string(),
                });
            }
            groups
        } else {
            Vec::new()
        };
        let selected_ids: Vec<i64> = if resolved_page_size <= 0 {
            Vec::new()
        } else {
            let per_page = resolved_page_size as usize;
            let start = (page.saturating_sub(1) as usize).saturating_mul(per_page);
            ids.into_iter().skip(start).take(per_page).collect()
        };
        let mut elements = Vec::with_capacity(selected_ids.len());
        for work_package_id in selected_ids {
            elements.push(
                self.work_package_detail_view(viewer, work_package_id)
                    .await?,
            );
        }
        let mut pairs: Vec<(i64, i64)> = Vec::new();
        for element in &elements {
            let pair = (element.record.project_id, element.record.type_id);
            if !pairs.contains(&pair) {
                pairs.push(pair);
            }
        }
        let mut schemas = Vec::with_capacity(pairs.len());
        for (schema_project_id, type_id) in pairs {
            schemas.push(
                self.work_package_schema_view(viewer, schema_project_id, type_id)
                    .await?,
            );
        }
        let (can_edit_work_packages, can_add_work_packages, can_export_work_packages) =
            if let Some(project_id) = project_id {
                let permissions = self
                    .repo
                    .project_permissions(viewer, project_id)
                    .await
                    .map_err(|_| ApiError::internal())?;
                let can_edit = self
                    .repo
                    .user_has_work_package_permission_in_project(
                        viewer,
                        project_id,
                        "edit_work_packages",
                    )
                    .await
                    .map_err(|_| ApiError::internal())?;
                let can_add = permissions.iter().any(|item| item == "add_work_packages");
                let can_export = self
                    .repo
                    .user_has_work_package_permission_in_project(
                        viewer,
                        project_id,
                        "export_work_packages",
                    )
                    .await
                    .map_err(|_| ApiError::internal())?;
                (can_edit, can_add, can_export)
            } else {
                let can_edit = self
                    .repo
                    .user_has_work_package_permission_in_any_project(viewer, "edit_work_packages")
                    .await
                    .map_err(|_| ApiError::internal())?;
                let can_add = self
                    .repo
                    .user_has_project_permission_with_module_in_any_project(
                        viewer,
                        &["add_work_packages"],
                        "work_package_tracking",
                    )
                    .await
                    .map_err(|_| ApiError::internal())?;
                let can_export = self
                    .repo
                    .user_has_work_package_permission_in_any_project(viewer, "export_work_packages")
                    .await
                    .map_err(|_| ApiError::internal())?;
                (can_edit, can_add, can_export)
            };
        Ok(WorkPackageCollectionView {
            total,
            page,
            page_size: resolved_page_size,
            elements,
            schemas,
            groups,
            group_by_param,
            columns_param,
            highlighted_attributes_param,
            highlighting_mode_param,
            timestamps_param,
            total_sums,
            filters_param,
            sort_param,
            include_subprojects,
            show_hierarchies,
            show_sums,
            project_id,
            project_identifier,
            can_edit_work_packages,
            can_add_work_packages,
            can_export_work_packages,
        })
    }

    /// GET /api/v3/views/:id. Mirrors ViewsAPI show + ViewRepresenter (embedded query without links).
    pub async fn view_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<ViewDetailView, ApiError> {
        let record = self
            .repo
            .find_visible_view(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let query_record = self
            .repo
            .find_query_record(record.query_id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let query = self
            .build_query_detail_view(viewer, query_record, false)
            .await?;
        let project = match record.project_id {
            Some(project_id) => Some(
                self.project_detail_view(viewer, &project_id.to_string())
                    .await?,
            ),
            None => None,
        };
        Ok(ViewDetailView {
            id: record.id,
            view_type: record.view_type,
            name: record.name,
            public: record.public,
            starred: record.starred,
            created_at: record.created_at,
            updated_at: record.updated_at,
            project_id: record.project_id,
            project_name: record.project_name,
            query,
            project,
        })
    }

    /// GET /api/v3/shares. Mirrors SharesAPI index (Member.visible without inherited roles of any entity).
    pub async fn shares_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<SharesListView, ApiError> {
        let actor_ids = self
            .repo
            .project_filter_actor_ids(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let (_, groups) = self
            .repo
            .list_groups_page(10_000, 0)
            .await
            .map_err(|_| ApiError::internal())?;
        let group_ids: Vec<i64> = groups.into_iter().map(|group| group.id).collect();
        let (principal_ids, allow_email) = self
            .repo
            .membership_filter_principals(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        let (mut filters, filters_json) = parse_member_filters(
            params.filters.as_deref(),
            &actor_ids.role_ids,
            &group_ids,
            &principal_ids,
            viewer.id,
        )?;
        filters.user_format = settings.user_format.clone();
        filters.allow_email = allow_email;
        let (orders, sort_json) = parse_member_orders(params.sort_by.as_deref())?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, records) = self
            .repo
            .list_visible_shares_page(viewer, &filters, &orders, limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for record in records {
            let principal_name = match record.principal_id {
                Some(user_id) => self
                    .repo
                    .user_profile(user_id)
                    .await
                    .map_err(|_| ApiError::internal())?
                    .map(|profile| Self::format_user_name(&profile, &settings.user_format)),
                None => None,
            };
            elements.push(ShareSummary {
                id: record.id,
                project_id: record.project_id,
                project_name: record.project_name,
                entity_id: record.entity_id,
                entity_title: record.entity_title,
                principal_id: record.principal_id,
                principal_name,
                roles: record.roles,
                created_at: record.created_at,
                updated_at: record.updated_at,
            });
        }
        Ok(SharesListView {
            total,
            page,
            page_size,
            filters_json,
            sort_json,
            elements,
        })
    }

    /// GET /api/v3/work_packages/:id/reminders. Mirrors RemindersByWorkPackageAPI index.
    pub async fn work_package_reminders_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<WorkPackageRemindersView, ApiError> {
        let record = self
            .repo
            .find_visible_work_package(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(|| {
                ApiError::not_found_with(
                    "The work package you are looking for cannot be found or has been deleted.",
                )
            })?;
        let permissions = self
            .repo
            .project_permissions(viewer, record.project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        if !permissions
            .iter()
            .any(|permission| permission == "view_work_packages")
        {
            return Err(ApiError::missing_permission());
        }
        Ok(WorkPackageRemindersView {
            work_package_id: record.id,
        })
    }

    /// GET /api/v3/help_texts/:id/attachments. Mirrors AttachmentsByHelpTextAPI read.
    pub async fn help_text_attachments_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<HelpTextAttachmentsView, ApiError> {
        let record = self
            .repo
            .find_visible_help_text(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let total = self
            .repo
            .count_attachments_for("AttributeHelpText", record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(HelpTextAttachmentsView {
            help_text_id: record.id,
            total,
        })
    }

    /// GET /api/v3/wiki_pages/:id/attachments. Mirrors AttachmentsByWikiPageAPI read.
    pub async fn wiki_page_attachments_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<WikiPageAttachmentsView, ApiError> {
        let record = self
            .repo
            .find_visible_wiki_page(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let total = self
            .repo
            .count_attachments_for("WikiPage", record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(WikiPageAttachmentsView {
            wiki_page_id: record.id,
            total,
        })
    }

    async fn resolve_working_time_target(
        &self,
        viewer: &UserRecord,
        key: &str,
    ) -> Result<UserProfile, ApiError> {
        let profile = if key == "me" {
            self.repo
                .visible_user_profile(viewer, viewer.id)
                .await
                .map_err(|_| ApiError::internal())?
        } else {
            let by_id = if let Ok(id) = key.parse::<i64>() {
                self.repo
                    .visible_user_profile(viewer, id)
                    .await
                    .map_err(|_| ApiError::internal())?
            } else {
                None
            };
            match by_id {
                Some(profile) => Some(profile),
                None => match self
                    .repo
                    .find_user_by_login(key)
                    .await
                    .map_err(|_| ApiError::internal())?
                {
                    Some(user) => self
                        .repo
                        .visible_user_profile(viewer, user.id)
                        .await
                        .map_err(|_| ApiError::internal())?,
                    None => None,
                },
            }
        }
        .ok_or_else(ApiError::not_found)?;
        if profile.id != viewer.id
            && !self
                .repo
                .user_has_global_permission(viewer, "manage_working_times")
                .await
                .map_err(|_| ApiError::internal())?
        {
            return Err(ApiError::not_found());
        }
        Ok(profile)
    }

    async fn working_time_target_name(&self, profile: &UserProfile) -> Result<String, ApiError> {
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(Self::format_user_name(profile, &settings.user_format))
    }

    /// GET /api/v3/users/:id/working_hours. Mirrors WorkingHoursByUserAPI index.
    pub async fn user_working_hours_view(
        &self,
        viewer: &UserRecord,
        key: &str,
    ) -> Result<UserWorkingHoursView, ApiError> {
        let profile = self.resolve_working_time_target(viewer, key).await?;
        let user_name = self.working_time_target_name(&profile).await?;
        let elements = self
            .repo
            .list_user_working_hours(profile.id)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(UserWorkingHoursView {
            user_id: profile.id,
            user_name,
            elements,
        })
    }

    /// GET /api/v3/users/:id/non_working_times. Mirrors NonWorkingTimesByUserAPI index.
    pub async fn user_non_working_times_view(
        &self,
        viewer: &UserRecord,
        key: &str,
        year: Option<i32>,
    ) -> Result<UserNonWorkingTimesView, ApiError> {
        let profile = self.resolve_working_time_target(viewer, key).await?;
        let user_name = self.working_time_target_name(&profile).await?;
        let elements = self
            .repo
            .list_user_non_working_times(profile.id, year)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(UserNonWorkingTimesView {
            user_id: profile.id,
            user_name,
            elements,
        })
    }

    /// GET /api/v3/days. Mirrors DaysAPI index (DayQuery date/working filter subset).
    pub async fn days_list_view(
        &self,
        _viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<DaysListView, ApiError> {
        let parsed = parse_filter_list(params.filters.as_deref())?;
        let mut normalized: Vec<(String, String, Vec<String>)> = Vec::new();
        let mut range_from: Option<String> = None;
        let mut range_to: Option<String> = None;
        let mut range_seen = false;
        let mut working_filter: Option<bool> = None;
        for filter in parsed {
            match filter.key.as_str() {
                "date" => {
                    if filter.operator != "<>d" {
                        return Err(ApiError::invalid_query(
                            "Filters Date is not set to one of the allowed values.",
                        ));
                    }
                    for value in &filter.values {
                        if !value.is_empty() && parse_day_filter_date(value).is_none() {
                            return Err(ApiError::invalid_query(
                                "Filters Date is not a valid date.",
                            ));
                        }
                    }
                    if !range_seen {
                        let first = filter
                            .values
                            .first()
                            .filter(|value| !value.is_empty())
                            .and_then(|value| parse_day_filter_date(value));
                        let second = filter
                            .values
                            .get(1)
                            .filter(|value| !value.is_empty())
                            .and_then(|value| parse_day_filter_date(value));
                        range_from = first.map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}"));
                        range_to = second.map(|(y, m, d)| format!("{y:04}-{m:02}-{d:02}"));
                        range_seen = true;
                    }
                    normalized.push(("date".into(), filter.operator, filter.values));
                }
                "working" => {
                    if filter.operator != "=" && filter.operator != "!" {
                        return Err(ApiError::invalid_query(
                            "Filters Working is not set to one of the allowed values.",
                        ));
                    }
                    let value = filter
                        .values
                        .iter()
                        .find(|value| !value.is_empty())
                        .map(String::as_str)
                        .unwrap_or("");
                    if value != "t" && value != "f" {
                        return Err(ApiError::invalid_query(
                            "Filters Working filter has invalid values.",
                        ));
                    }
                    working_filter = Some(matches!(
                        (filter.operator.as_str(), value),
                        ("=", "t") | ("!", "f")
                    ));
                    normalized.push(("working".into(), filter.operator, filter.values));
                }
                _ => {
                    return Err(ApiError::invalid_query(format!(
                        "Filters {} filter does not exist.",
                        humanize(&filter.key)
                    )))
                }
            }
        }
        let mut elements = self
            .repo
            .list_days(range_from, range_to)
            .await
            .map_err(|_| ApiError::internal())?;
        if let Some(working) = working_filter {
            elements.retain(|day| day.working == working);
        }
        Ok(DaysListView {
            elements,
            filters_json: normalized_filters_json(&normalized),
        })
    }

    /// GET /api/v3/users/:id/working_hours/:working_hours_id. Mirrors WorkingHoursByUserAPI show.
    pub async fn user_working_hours_record_view(
        &self,
        viewer: &UserRecord,
        key: &str,
        record_id: i64,
    ) -> Result<UserWorkingHoursView, ApiError> {
        let profile = self.resolve_working_time_target(viewer, key).await?;
        let user_name = self.working_time_target_name(&profile).await?;
        let record = self
            .repo
            .find_user_working_hours(profile.id, record_id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        Ok(UserWorkingHoursView {
            user_id: profile.id,
            user_name,
            elements: vec![record],
        })
    }

    /// GET /api/v3/users/:id/non_working_times/:non_working_time_id. Mirrors NonWorkingTimesByUserAPI show.
    pub async fn user_non_working_time_record_view(
        &self,
        viewer: &UserRecord,
        key: &str,
        record_id: i64,
    ) -> Result<UserNonWorkingTimesView, ApiError> {
        let profile = self.resolve_working_time_target(viewer, key).await?;
        let user_name = self.working_time_target_name(&profile).await?;
        let record = self
            .repo
            .find_user_non_working_time(profile.id, record_id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        Ok(UserNonWorkingTimesView {
            user_id: profile.id,
            user_name,
            elements: vec![record],
        })
    }

    /// GET /api/v3/days/:date. Mirrors DaysAPI show (Day.find_by! within default month scope).
    pub async fn day_detail_view(
        &self,
        _viewer: &UserRecord,
        date: &str,
    ) -> Result<DayRecord, ApiError> {
        let Some((year, month, day)) = parse_day_filter_date(date) else {
            return Err(ApiError::not_found());
        };
        let canonical = format!("{year:04}-{month:02}-{day:02}");
        self.repo
            .find_day(canonical)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)
    }

    /// GET /api/v3/values/schemas/:property. Mirrors Values::Schemas::ValueSchemaAPI.
    pub fn value_schema_view(&self, property: &str) -> Result<ValueSchemaView, ApiError> {
        let mut chars = property.chars();
        let valid = matches!(chars.next(), Some(first) if first.is_ascii_lowercase())
            && chars.all(|ch| ch.is_ascii_alphanumeric());
        if !valid {
            return Err(ApiError::bad_request("Bad request: property is invalid"));
        }
        let (value_type, value_name) = match property {
            "startDate" => ("Date", "Start date"),
            "dueDate" => ("Date", "Finish date"),
            "date" => ("Date", "Date"),
            "note" => ("String", "Note"),
            _ => return Err(ApiError::not_found()),
        };
        Ok(ValueSchemaView {
            property: property.to_string(),
            value_type: value_type.to_string(),
            value_name: value_name.to_string(),
        })
    }

    /// GET /api/v3/notifications. Mirrors NotificationsAPI index (empty fixture subset).
    pub async fn notifications_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<NotificationsListView, ApiError> {
        let raw_filters = parse_api_filter_items(params.filters.as_deref())?;
        let orders = parse_api_order_items(params.sort_by.as_deref())?;
        let filters = resolve_notification_filters(raw_filters);
        if filters.iter().any(|filter| {
            !matches!(filter.kind, NotificationFilterKind::Unknown)
                && matches!(filter.operator, ApiFilterOperator::NonString)
        }) {
            return Err(ApiError::internal());
        }
        let mut visible_work_package_ids: Vec<String> = Vec::new();
        if filters
            .iter()
            .any(|filter| matches!(filter.kind, NotificationFilterKind::ResourceId))
        {
            let exec_filters = QueryExecutionFilters::default();
            let ids = self
                .repo
                .query_work_package_ids(viewer, 0, None, false, &exec_filters, &[], None)
                .await
                .map_err(|_| ApiError::internal())?;
            visible_work_package_ids = ids.into_iter().map(|id| id.to_string()).collect();
        }
        let (filters_json, sort_json) =
            validate_notification_query(&filters, &orders, &visible_work_package_ids)?;
        ensure_notification_runtime_filters(&filters)?;
        let (page, page_size, _limit, _offset) = self.resolve_list_window(&params).await?;
        Ok(NotificationsListView {
            page,
            page_size,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/views. Mirrors ViewsAPI index + ViewQuery (Query.visible).
    pub async fn views_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<ViewsListView, ApiError> {
        let (filters, filters_json) = parse_view_filters(params.filters.as_deref())?;
        let (orders, sort_json) = parse_view_orders(params.sort_by.as_deref())?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, elements) = self
            .repo
            .list_visible_views_page(viewer, &filters, &orders, limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(ViewsListView {
            total,
            page,
            page_size,
            filters_json,
            sort_json,
            elements,
        })
    }

    /// GET /api/v3/days/week. Mirrors WeekAPI index (WeekDay.all).
    pub async fn week_days_view(&self, _viewer: &UserRecord) -> Result<Vec<WeekDayView>, ApiError> {
        let working_days = self
            .repo
            .working_days()
            .await
            .map_err(|_| ApiError::internal())?;
        Ok((1..=7)
            .map(|day| WeekDayView {
                day,
                name: weekday_name(day).to_string(),
                working: working_days.is_empty() || working_days.contains(&day),
            })
            .collect())
    }

    /// GET /api/v3/days/week/:day. Mirrors WeekAPI route_param :day.
    pub async fn week_day_view(
        &self,
        viewer: &UserRecord,
        day: &str,
    ) -> Result<WeekDayView, ApiError> {
        let Ok(day_number) = day.parse::<i64>() else {
            return Err(ApiError::not_found());
        };
        if !(1..=7).contains(&day_number) {
            return Err(ApiError::not_found());
        }
        let working_days = self
            .repo
            .working_days()
            .await
            .map_err(|_| ApiError::internal())?;
        let _ = viewer;
        Ok(WeekDayView {
            day: day_number,
            name: weekday_name(day_number).to_string(),
            working: working_days.is_empty() || working_days.contains(&day_number),
        })
    }

    /// GET /api/v3/days/non_working. Mirrors NonWorkingDaysAPI index.
    pub async fn non_working_days_view(
        &self,
        _viewer: &UserRecord,
    ) -> Result<Vec<NonWorkingDayView>, ApiError> {
        let records = self
            .repo
            .list_non_working_days()
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(records
            .into_iter()
            .map(|record| NonWorkingDayView {
                id: record.id,
                name: record.name,
                date: record.date,
            })
            .collect())
    }

    /// GET /api/v3/days/non_working/:date. Mirrors NonWorkingDaysAPI route_param :date.
    pub async fn non_working_day_view(
        &self,
        _viewer: &UserRecord,
        date: &str,
    ) -> Result<NonWorkingDayView, ApiError> {
        if !is_valid_iso_date(date) {
            return Err(ApiError::not_found());
        }
        let record = self
            .repo
            .find_non_working_day(date)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        Ok(NonWorkingDayView {
            id: record.id,
            name: record.name,
            date: record.date,
        })
    }

    /// GET /api/v3/projects/:id/types (and /workspaces/:id/types).
    pub async fn project_types_view(
        &self,
        viewer: &UserRecord,
        key: &str,
    ) -> Result<ProjectTypesView, ApiError> {
        let record = self
            .repo
            .visible_project_detail_record(viewer, key)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let permissions = self
            .repo
            .project_permissions(viewer, record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        if !permissions
            .iter()
            .any(|permission| permission == "view_work_packages" || permission == "manage_types")
        {
            return Err(ApiError::missing_permission());
        }
        let elements = self
            .repo
            .list_enabled_types(record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(ProjectTypesView {
            project_id: record.id,
            elements,
        })
    }

    /// GET /api/v3/projects/:id/categories (and /workspaces/:id/categories).
    pub async fn project_categories_view(
        &self,
        viewer: &UserRecord,
        key: &str,
    ) -> Result<ProjectCategoriesView, ApiError> {
        let record = self
            .repo
            .visible_project_detail_record(viewer, key)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let records = self
            .repo
            .list_categories_for_project(record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for record in records {
            let default_assignee = match record.assigned_to_id {
                Some(user_id) => match self
                    .repo
                    .user_profile(user_id)
                    .await
                    .map_err(|_| ApiError::internal())?
                {
                    Some(profile) => Some((
                        user_id,
                        Self::format_user_name(&profile, &settings.user_format),
                    )),
                    None => None,
                },
                None => None,
            };
            elements.push(CategoryView {
                id: record.id,
                name: record.name,
                project_id: record.project_id,
                project_name: record.project_name,
                default_assignee,
            });
        }
        Ok(ProjectCategoriesView {
            project_id: record.id,
            project_identifier: record.identifier,
            elements,
        })
    }

    /// GET /api/v3/projects/:id/versions (and /workspaces/:id/versions).
    pub async fn project_versions_view(
        &self,
        viewer: &UserRecord,
        key: &str,
        params: ProjectVersionQueryParams,
    ) -> Result<ProjectVersionsView, ApiError> {
        let record = self
            .repo
            .visible_project_detail_record(viewer, key)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let permissions = self
            .repo
            .project_permissions(viewer, record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        if !permissions
            .iter()
            .any(|permission| permission == "view_work_packages" || permission == "manage_versions")
        {
            return Err(ApiError::missing_permission());
        }
        let can_manage_versions = viewer.active_admin()
            || permissions
                .iter()
                .any(|permission| permission == "manage_versions");
        let (filters, orders, _, _) = parse_version_collection_query(
            params.filters.as_deref(),
            params.sort_by.as_deref(),
            params.group_by.as_deref(),
        )?;
        let records = self
            .repo
            .list_project_shared_versions_filtered(record.id, &filters, &orders)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for version in records {
            elements.push(VersionView {
                id: version.id,
                name: version.name,
                description: version.description,
                start_date: version.start_date,
                end_date: version.end_date,
                status: version.status,
                sharing: version.sharing,
                created_at: version.created_at,
                updated_at: version.updated_at,
                project_id: version.project_id,
                project_name: version.project_name,
                can_manage_versions,
                defining_project: None,
            });
        }
        Ok(ProjectVersionsView {
            project_id: record.id,
            elements,
            can_manage_versions,
        })
    }

    /// GET /api/v3/projects/:id/configuration. Mirrors ProjectConfigurationAPI.
    pub async fn project_configuration_view(
        &self,
        viewer: &UserRecord,
        key: &str,
        host_name: &str,
    ) -> Result<ProjectConfigurationView, ApiError> {
        let record = self
            .repo
            .visible_project_detail_record(viewer, key)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let configuration = self.configuration_view(viewer, host_name).await?;
        let enabled_internal_comments = self
            .repo
            .project_enabled_internal_comments(record.id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        Ok(ProjectConfigurationView {
            project_id: record.id,
            configuration,
            enabled_internal_comments,
        })
    }

    /// GET /api/v3/configuration. Mirrors ConfigurationAPI + ConfigurationRepresenter + UserPreferenceRepresenter.
    pub async fn configuration_view(
        &self,
        user: &UserRecord,
        host_name: &str,
    ) -> Result<ConfigurationView, ApiError> {
        let settings = self
            .repo
            .configuration_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let instance_settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let record = self
            .repo
            .user_preferences_record(user.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let user_name = if user.is_anonymous() {
            "Anonymous".to_string()
        } else {
            match self
                .repo
                .user_profile(user.id)
                .await
                .map_err(|_| ApiError::internal())?
            {
                Some(profile) => Self::format_user_name(&profile, &instance_settings.user_format),
                None => user.login.clone().unwrap_or_default(),
            }
        };
        let obj = &record.settings;
        let get_bool = |key: &str, default: bool| {
            obj.get(key)
                .and_then(|value| value.as_bool())
                .unwrap_or(default)
        };
        let time_zone = obj
            .get("time_zone")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| {
                settings
                    .user_default_timezone
                    .clone()
                    .filter(|value| !value.is_empty())
            })
            .unwrap_or_else(|| "Etc/UTC".to_string());
        let daily_reminders = match obj.get("daily_reminders") {
            Some(value) if value.is_object() => DailyRemindersView {
                enabled: value
                    .get("enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
                times: value
                    .get("times")
                    .and_then(|v| v.as_array())
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str())
                            .map(|time| {
                                if time.len() >= 5 && time.as_bytes()[2] == b':' {
                                    time[..5].to_string()
                                } else {
                                    time.to_string()
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            },
            _ => DailyRemindersView {
                enabled: true,
                times: vec!["08:00".to_string()],
            },
        };
        let immediate_reminders = match obj.get("immediate_reminders") {
            Some(value) if value.is_object() => ImmediateRemindersView {
                mentioned: value
                    .get("mentioned")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
                personal_reminder: value
                    .get("personal_reminder")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
            },
            _ => ImmediateRemindersView {
                mentioned: true,
                personal_reminder: true,
            },
        };
        let pause_reminders = match obj.get("pause_reminders") {
            Some(value) if value.is_object() => PauseRemindersView {
                enabled: value
                    .get("enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            },
            _ => PauseRemindersView { enabled: false },
        };
        let workdays: Vec<i64> = obj
            .get("workdays")
            .and_then(|value| value.as_array())
            .map(|items| items.iter().filter_map(|item| item.as_i64()).collect())
            .filter(|items: &Vec<i64>| !items.is_empty())
            .unwrap_or_else(|| vec![1, 2, 3, 4, 5]);
        let notifications: Vec<NotificationSettingView> = record
            .notifications
            .into_iter()
            .map(|item| NotificationSettingView {
                watched: item.watched,
                assignee: item.assignee,
                responsible: item.responsible,
                mentioned: item.mentioned,
                shared: item.shared,
                work_package_created: item.work_package_created,
                work_package_commented: item.work_package_commented,
                work_package_processed: item.work_package_processed,
                work_package_prioritized: item.work_package_prioritized,
                work_package_scheduled: item.work_package_scheduled,
                start_date: item.start_date.map(|days| format!("P{days}D")),
                due_date: item.due_date.map(|days| format!("P{days}D")),
                overdue: item.overdue.map(|days| format!("P{days}D")),
                news_added: item.news_added,
                news_commented: item.news_commented,
                document_added: item.document_added,
                forum_messages: item.forum_messages,
                wiki_page_added: item.wiki_page_added,
                wiki_page_updated: item.wiki_page_updated,
                membership_added: item.membership_added,
                membership_updated: item.membership_updated,
                project_id: item.project_id,
            })
            .collect();
        let user_preferences = UserPreferencesView {
            user_id: user.id,
            user_name,
            time_zone,
            date_format: None,
            time_format: None,
            disable_keyboard_shortcuts: get_bool("disable_keyboard_shortcuts", false),
            require_double_click_for_inline_edit: get_bool(
                "require_double_click_for_inline_edit",
                false,
            ),
            warn_on_leaving_unsaved: get_bool("warn_on_leaving_unsaved", true),
            comment_sort_descending: obj.get("comments_sorting").and_then(|value| value.as_str())
                == Some("desc"),
            auto_hide_popups: get_bool("auto_hide_popups", true),
            daily_reminders,
            immediate_reminders,
            pause_reminders,
            workdays,
            notifications,
        };
        Ok(ConfigurationView {
            maximum_attachment_file_size: settings.maximum_attachment_file_size,
            maximum_api_v3_page_size: settings.maximum_api_v3_page_size,
            per_page_options: settings.per_page_options,
            date_format: settings.date_format,
            duration_format: settings.duration_format,
            time_format: settings.time_format,
            user_default_timezone: settings.user_default_timezone,
            start_of_week: settings.start_of_week,
            hours_per_day: settings.hours_per_day,
            days_per_month: settings.days_per_month,
            host_name: host_name.to_string(),
            active_feature_flags: vec![
                "builtInOAuthApplications".to_string(),
                "sprintReports".to_string(),
                "aiTextActions".to_string(),
                "projectSettingsEstimationUnit".to_string(),
                "llmConnection".to_string(),
            ],
            available_features: Vec::new(),
            trialling_features: Vec::new(),
            allowed_link_protocols: settings.allowed_link_protocols,
            wikis_available: true,
            user_preferences,
        })
    }

    /// GET /api/v3/users/:user_id/preferences. Mirrors PreferencesByUserAPI show + UserPreferenceRepresenter.
    pub async fn user_preferences_view(
        &self,
        viewer: &UserRecord,
        key: &str,
    ) -> Result<UserPreferencesView, ApiError> {
        let target_id = if key == "me" {
            viewer.id
        } else {
            key.parse::<i64>().map_err(|_| ApiError::not_found())?
        };
        let profile = self
            .repo
            .visible_user_profile(viewer, target_id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let allowed = viewer.active_admin() || target_id == viewer.id;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        let settings = self
            .repo
            .configuration_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let instance_settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let record = self
            .repo
            .user_preferences_record(target_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let user_name = Self::format_user_name(&profile, &instance_settings.user_format);
        let obj = &record.settings;
        let get_bool = |key: &str, default: bool| {
            obj.get(key)
                .and_then(|value| value.as_bool())
                .unwrap_or(default)
        };
        let time_zone = obj
            .get("time_zone")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .map(str::to_string)
            .or_else(|| {
                settings
                    .user_default_timezone
                    .clone()
                    .filter(|value| !value.is_empty())
            })
            .unwrap_or_else(|| "Etc/UTC".to_string());
        let date_format = obj
            .get("date_format")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let time_format = obj
            .get("time_format")
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .map(str::to_string);
        let daily_reminders = match obj.get("daily_reminders") {
            Some(value) if value.is_object() => DailyRemindersView {
                enabled: value
                    .get("enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
                times: value
                    .get("times")
                    .and_then(|v| v.as_array())
                    .map(|items| {
                        items
                            .iter()
                            .filter_map(|item| item.as_str())
                            .map(|time| {
                                if time.len() >= 5 && time.as_bytes()[2] == b':' {
                                    time[..5].to_string()
                                } else {
                                    time.to_string()
                                }
                            })
                            .collect()
                    })
                    .unwrap_or_default(),
            },
            _ => DailyRemindersView {
                enabled: true,
                times: vec!["08:00".to_string()],
            },
        };
        let immediate_reminders = match obj.get("immediate_reminders") {
            Some(value) if value.is_object() => ImmediateRemindersView {
                mentioned: value
                    .get("mentioned")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
                personal_reminder: value
                    .get("personal_reminder")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true),
            },
            _ => ImmediateRemindersView {
                mentioned: true,
                personal_reminder: true,
            },
        };
        let pause_reminders = match obj.get("pause_reminders") {
            Some(value) if value.is_object() => PauseRemindersView {
                enabled: value
                    .get("enabled")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(false),
            },
            _ => PauseRemindersView { enabled: false },
        };
        let workdays: Vec<i64> = obj
            .get("workdays")
            .and_then(|value| value.as_array())
            .map(|items| items.iter().filter_map(|item| item.as_i64()).collect())
            .filter(|items: &Vec<i64>| !items.is_empty())
            .unwrap_or_else(|| vec![1, 2, 3, 4, 5]);
        let notifications: Vec<NotificationSettingView> = record
            .notifications
            .into_iter()
            .map(|item| NotificationSettingView {
                watched: item.watched,
                assignee: item.assignee,
                responsible: item.responsible,
                mentioned: item.mentioned,
                shared: item.shared,
                work_package_created: item.work_package_created,
                work_package_commented: item.work_package_commented,
                work_package_processed: item.work_package_processed,
                work_package_prioritized: item.work_package_prioritized,
                work_package_scheduled: item.work_package_scheduled,
                start_date: item.start_date.map(|days| format!("P{days}D")),
                due_date: item.due_date.map(|days| format!("P{days}D")),
                overdue: item.overdue.map(|days| format!("P{days}D")),
                news_added: item.news_added,
                news_commented: item.news_commented,
                document_added: item.document_added,
                forum_messages: item.forum_messages,
                wiki_page_added: item.wiki_page_added,
                wiki_page_updated: item.wiki_page_updated,
                membership_added: item.membership_added,
                membership_updated: item.membership_updated,
                project_id: item.project_id,
            })
            .collect();
        Ok(UserPreferencesView {
            user_id: target_id,
            user_name,
            time_zone,
            date_format,
            time_format,
            disable_keyboard_shortcuts: get_bool("disable_keyboard_shortcuts", false),
            require_double_click_for_inline_edit: get_bool(
                "require_double_click_for_inline_edit",
                false,
            ),
            warn_on_leaving_unsaved: get_bool("warn_on_leaving_unsaved", true),
            comment_sort_descending: obj.get("comments_sorting").and_then(|value| value.as_str())
                == Some("desc"),
            auto_hide_popups: get_bool("auto_hide_popups", true),
            daily_reminders,
            immediate_reminders,
            pause_reminders,
            workdays,
            notifications,
        })
    }

    /// GET /api/v3/queries/available_projects. Mirrors QueriesAPI available_projects.
    pub async fn query_available_projects_view(
        &self,
        viewer: &UserRecord,
    ) -> Result<QueryAvailableProjectsView, ApiError> {
        if !self
            .repo
            .user_has_any_visible_work_package(viewer)
            .await
            .map_err(|_| ApiError::internal())?
        {
            return Err(ApiError::missing_permission());
        }
        let ids = self
            .repo
            .list_projects_with_visible_work_packages(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(ids.len());
        for id in ids {
            let record = self
                .repo
                .visible_project_detail_record(viewer, &id.to_string())
                .await
                .map_err(|_| ApiError::internal())?
                .ok_or_else(ApiError::internal)?;
            elements.push(self.build_project_detail(viewer, record).await?);
        }
        let total = elements.len() as i64;
        Ok(QueryAvailableProjectsView { total, elements })
    }

    async fn available_projects_for_permission_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
        permission: &'static str,
        module: Option<&str>,
    ) -> Result<ProjectListView, ApiError> {
        let allowed = match module {
            Some(module_name) => self
                .repo
                .user_has_project_permission_with_module_in_any_project(
                    viewer,
                    &[permission],
                    module_name,
                )
                .await
                .map_err(|_| ApiError::internal())?,
            None => self
                .repo
                .user_has_project_permission_in_any_project(viewer, &[permission])
                .await
                .map_err(|_| ApiError::internal())?,
        };
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        let actor_ids = self
            .repo
            .project_filter_actor_ids(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        precheck_project_query_syntax(params.filters.as_deref(), params.sort_by.as_deref())?;
        let (mut filters, filters_json) =
            parse_project_filters(params.filters.as_deref(), &actor_ids)?;
        filters.push(ProjectListFilter::AllowedToProjectPermission(permission));
        let (orders, sort_json) =
            parse_project_orders(params.sort_by.as_deref(), &actor_ids.phase_definitions)?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, records) = self
            .repo
            .list_projects_page(viewer, &filters, &orders, limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for record in records {
            elements.push(self.build_project_detail(viewer, record).await?);
        }
        Ok(ProjectListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/memberships/available_projects. Mirrors Memberships::AvailableProjectsAPI.
    pub async fn memberships_available_projects_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<ProjectListView, ApiError> {
        self.available_projects_for_permission_view(viewer, params, "manage_members", None)
            .await
    }

    /// GET /api/v3/versions/available_projects. Mirrors Versions::AvailableProjectsAPI.
    pub async fn versions_available_projects_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<ProjectListView, ApiError> {
        self.available_projects_for_permission_view(viewer, params, "manage_versions", None)
            .await
    }

    /// GET /api/v3/projects/available_parent_projects. Mirrors Projects::AvailableParentsAPI.
    pub async fn projects_available_parent_projects_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
        of: Option<&str>,
        workspace_type: Option<&str>,
    ) -> Result<ProjectListView, ApiError> {
        let global_allowed = self
            .repo
            .user_has_global_permission(viewer, "add_project")
            .await
            .map_err(|_| ApiError::internal())?;
        let project_allowed = if global_allowed {
            true
        } else {
            self.repo
                .user_has_project_permission_in_any_project(
                    viewer,
                    &["add_subprojects", "edit_project"],
                )
                .await
                .map_err(|_| ApiError::internal())?
        };
        if !project_allowed {
            return Err(ApiError::missing_permission());
        }
        let mut exclude_id: Option<i64> = None;
        let mut target_type = workspace_type.unwrap_or("project").to_string();
        if let Some(raw) = of {
            let project_id = raw.parse::<i64>().map_err(|_| ApiError::not_found())?;
            let found_type = self
                .repo
                .project_workspace_type(project_id)
                .await
                .map_err(|_| ApiError::internal())?
                .ok_or_else(ApiError::not_found)?;
            exclude_id = Some(project_id);
            target_type = found_type;
        }
        let allowed_types: Vec<String> = match target_type.as_str() {
            "project" => vec![
                "project".to_string(),
                "program".to_string(),
                "portfolio".to_string(),
            ],
            "program" => vec!["portfolio".to_string()],
            "portfolio" => Vec::new(),
            _ => Vec::new(),
        };
        let actor_ids = self
            .repo
            .project_filter_actor_ids(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        precheck_project_query_syntax(params.filters.as_deref(), params.sort_by.as_deref())?;
        let (mut filters, filters_json) =
            parse_project_filters(params.filters.as_deref(), &actor_ids)?;
        filters.push(ProjectListFilter::AllowedToProjectPermission(
            "add_subprojects",
        ));
        filters.push(ProjectListFilter::AvailableParent {
            exclude_id,
            workspace_types: allowed_types,
        });
        let (orders, sort_json) =
            parse_project_orders(params.sort_by.as_deref(), &actor_ids.phase_definitions)?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, records) = self
            .repo
            .list_projects_page(viewer, &filters, &orders, limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for record in records {
            elements.push(self.build_project_detail(viewer, record).await?);
        }
        Ok(ProjectListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/work_packages/available_projects. Mirrors WorkPackages::AvailableProjectsOnCreateAPI.
    pub async fn work_packages_available_projects_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<ProjectListView, ApiError> {
        self.available_projects_for_permission_view(
            viewer,
            params,
            "add_work_packages",
            Some("work_package_tracking"),
        )
        .await
    }

    /// GET /api/v3/work_packages/:id/available_projects. Mirrors WorkPackages::AvailableProjectsOnEditAPI.
    pub async fn work_package_available_projects_on_edit_view(
        &self,
        viewer: &UserRecord,
        id: i64,
        params: ListQueryParams,
    ) -> Result<ProjectListView, ApiError> {
        let record = self
            .repo
            .find_visible_work_package(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(|| {
                ApiError::not_found_with(
                    "The work package you are looking for cannot be found or has been deleted.",
                )
            })?;
        let permissions = self
            .repo
            .work_package_permissions(viewer, record.project_id, record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        if !permissions
            .iter()
            .any(|permission| permission == "edit_work_packages")
        {
            return Err(ApiError::missing_permission());
        }
        let actor_ids = self
            .repo
            .project_filter_actor_ids(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        precheck_project_query_syntax(params.filters.as_deref(), params.sort_by.as_deref())?;
        let (mut filters, filters_json) =
            parse_project_filters(params.filters.as_deref(), &actor_ids)?;
        filters.push(ProjectListFilter::AllowedToProjectPermission(
            "move_work_packages",
        ));
        let (orders, sort_json) =
            parse_project_orders(params.sort_by.as_deref(), &actor_ids.phase_definitions)?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, records) = self
            .repo
            .list_projects_page(viewer, &filters, &orders, limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for record in records {
            elements.push(self.build_project_detail(viewer, record).await?);
        }
        Ok(ProjectListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/time_entries/available_projects. Mirrors AvailableProjectsAPI + ProjectCollectionRepresenter.
    pub async fn time_entries_available_projects_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<ProjectListView, ApiError> {
        if !self
            .repo
            .user_can_list_time_entry_available_projects(viewer)
            .await
            .map_err(|_| ApiError::internal())?
        {
            return Err(ApiError::missing_permission());
        }
        let actor_ids = self
            .repo
            .project_filter_actor_ids(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        precheck_project_query_syntax(params.filters.as_deref(), params.sort_by.as_deref())?;
        let (mut filters, filters_json) =
            parse_project_filters(params.filters.as_deref(), &actor_ids)?;
        filters.push(ProjectListFilter::TimeEntryAvailable);
        let (orders, sort_json) =
            parse_project_orders(params.sort_by.as_deref(), &actor_ids.phase_definitions)?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, records) = self
            .repo
            .list_projects_page(viewer, &filters, &orders, limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for record in records {
            elements.push(self.build_project_detail(viewer, record).await?);
        }
        Ok(ProjectListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/time_entries/activities/:id. Mirrors TimeEntriesActivityAPI + TimeEntriesActivityRepresenter.
    pub async fn time_entries_activity_view(
        &self,
        viewer: &UserRecord,
        id: &str,
    ) -> Result<TimeEntriesActivityView, ApiError> {
        if !self
            .repo
            .user_can_access_time_entries_activity(viewer)
            .await
            .map_err(|_| ApiError::internal())?
        {
            return Err(ApiError::not_found());
        }
        let activity_id = id.parse::<i64>().map_err(|_| ApiError::not_found())?;
        let activity = self
            .repo
            .find_shared_time_entry_activity(activity_id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let project_ids = self
            .repo
            .list_projects_visible_with_activated_time_activity(
                viewer,
                activity.id,
                activity.active,
            )
            .await
            .map_err(|_| ApiError::internal())?;
        let mut projects = Vec::with_capacity(project_ids.len());
        for project_id in project_ids {
            let record = self
                .repo
                .visible_project_detail_record(viewer, &project_id.to_string())
                .await
                .map_err(|_| ApiError::internal())?
                .ok_or_else(ApiError::internal)?;
            projects.push(self.build_project_detail(viewer, record).await?);
        }
        Ok(TimeEntriesActivityView {
            id: activity.id,
            name: activity.name,
            position: activity.position,
            is_default: activity.is_default,
            projects,
        })
    }

    /// GET /api/v3/time_entries. Mirrors TimeEntriesAPI index + TimeEntryQuery.
    pub async fn time_entries_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<TimeEntryListView, ApiError> {
        let raw_filters = parse_api_filter_items(params.filters.as_deref())?;
        let orders = parse_time_entry_order_items(params.sort_by.as_deref())?;
        let filters = resolve_time_entry_filters(raw_filters);
        if filters.iter().any(|filter| {
            !matches!(filter.kind, TimeEntryFilterKind::Unknown)
                && matches!(filter.operator, ApiFilterOperator::NonString)
        }) {
            return Err(ApiError::internal());
        }
        let mut visible_user_ids: Vec<i64> = Vec::new();
        if filters
            .iter()
            .any(|filter| matches!(filter.kind, TimeEntryFilterKind::User))
        {
            visible_user_ids = self
                .repo
                .visible_project_member_user_ids(viewer)
                .await
                .map_err(|_| ApiError::internal())?;
        }
        let mut activity_ids: Vec<i64> = Vec::new();
        if filters
            .iter()
            .any(|filter| matches!(filter.kind, TimeEntryFilterKind::Activity))
        {
            activity_ids = self
                .repo
                .shared_time_entry_activity_ids()
                .await
                .map_err(|_| ApiError::internal())?;
        }
        let (filters_json, sort_json) =
            validate_time_entry_query(&filters, &orders, &visible_user_ids, &activity_ids)?;
        ensure_time_entry_runtime_filters(&filters)?;
        let (page, page_size, _limit, _offset) = self.resolve_list_window(&params).await?;
        let can_create = self
            .repo
            .user_has_project_permission_in_any_project(viewer, &["log_own_time", "log_time"])
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(TimeEntryListView {
            total: 0,
            page,
            page_size,
            filters_json,
            sort_json,
            can_create,
        })
    }

    /// GET /api/v3/users/me. Mirrors UsersAPI route_param :id == "me" + UserRepresenter.
    pub async fn me_view(&self, user: &UserRecord) -> Result<UserView, ApiError> {
        self.user_detail_view(user, user.id).await
    }

    /// GET /api/v3/users/:id. Mirrors User.visible.find_by_unique!(id) + UserRepresenter.
    pub async fn user_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<UserView, ApiError> {
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let profile = self
            .repo
            .visible_user_profile(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        self.build_user_view(viewer, profile, &settings.user_format)
            .await
    }

    /// GET /api/v3/users. Mirrors UsersAPI SqlFallbackedIndex for the admin (manage_user) list.
    pub async fn users_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<UserListView, ApiError> {
        if !viewer.active_admin() {
            return Err(ApiError::missing_permission());
        }
        let (_, groups) = self
            .repo
            .list_groups_page(10_000, 0)
            .await
            .map_err(|_| ApiError::internal())?;
        let allowed_group_ids: Vec<i64> = groups.into_iter().map(|group| group.id).collect();
        let (filters, filters_json) =
            parse_user_filters(params.filters.as_deref(), &allowed_group_ids)?;
        let (orders, sort_json) = parse_user_orders(params.sort_by.as_deref())?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let (total, profiles) = self
            .repo
            .list_users_page(&filters, &orders, &settings.user_format, limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(profiles.len());
        for profile in profiles {
            elements.push(
                self.build_user_view(viewer, profile, &settings.user_format)
                    .await?,
            );
        }
        Ok(UserListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/projects. Mirrors ProjectsAPI SqlFallbackedIndex + ProjectCollectionRepresenter.
    pub async fn projects_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<ProjectListView, ApiError> {
        self.projects_list_view_for_workspace_type(viewer, params, None)
            .await
    }

    /// GET /api/v3/portfolios. Mirrors PortfoliosAPI (Project.portfolio scope + ProjectQuery).
    pub async fn portfolios_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<ProjectListView, ApiError> {
        self.projects_list_view_for_workspace_type(viewer, params, Some("portfolio"))
            .await
    }

    /// GET /api/v3/programs. Mirrors ProgramsAPI (Project.program scope + ProjectQuery).
    pub async fn programs_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<ProjectListView, ApiError> {
        self.projects_list_view_for_workspace_type(viewer, params, Some("program"))
            .await
    }

    async fn projects_list_view_for_workspace_type(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
        workspace_type: Option<&'static str>,
    ) -> Result<ProjectListView, ApiError> {
        let actor_ids = self
            .repo
            .project_filter_actor_ids(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        precheck_project_query_syntax(params.filters.as_deref(), params.sort_by.as_deref())?;
        let (mut filters, filters_json) =
            parse_project_filters(params.filters.as_deref(), &actor_ids)?;
        if let Some(workspace_type) = workspace_type {
            filters.push(ProjectListFilter::WorkspaceType(workspace_type));
        }
        let (orders, sort_json) =
            parse_project_orders(params.sort_by.as_deref(), &actor_ids.phase_definitions)?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, records) = self
            .repo
            .list_projects_page(viewer, &filters, &orders, limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for record in records {
            elements.push(self.build_project_detail(viewer, record).await?);
        }
        Ok(ProjectListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/roles. Mirrors RolesAPI index (UnpaginatedCollection + RoleQuery).
    pub async fn roles_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<RoleListView, ApiError> {
        self.authorize_roles_access(viewer).await?;
        let (filters, filters_json) = parse_role_filters(params.filters.as_deref())?;
        if let Some(raw) = params.sort_by.as_deref() {
            let pairs = parse_sort_pairs(raw)?;
            if let Some((key, _)) = pairs.first() {
                let snake = camel_to_snake(key);
                let display = if snake == "id" {
                    "ID".to_string()
                } else {
                    humanize(key)
                };
                return Err(ApiError::invalid_query(format!(
                    "Orders {display} does not exist."
                )));
            }
        }
        let elements = self
            .repo
            .list_roles(&filters)
            .await
            .map_err(|_| ApiError::internal())?;
        let total = elements.len() as i64;
        Ok(RoleListView {
            total,
            elements,
            filters_json,
        })
    }

    /// GET /api/v3/roles/:id. Mirrors RolesAPI show.
    pub async fn role_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<RoleView, ApiError> {
        self.authorize_roles_access(viewer).await?;
        self.repo
            .find_role(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)
    }

    /// GET /api/v3/categories/:id. Mirrors CategoriesAPI show (authorize_in_project view_project, else 404).
    pub async fn category_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<CategoryView, ApiError> {
        let record = self
            .repo
            .find_category(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let permissions = self
            .repo
            .project_permissions(viewer, record.project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        if !permissions
            .iter()
            .any(|permission| permission == "view_project")
        {
            return Err(ApiError::not_found());
        }
        let default_assignee = match record.assigned_to_id {
            Some(user_id) => {
                let settings = self
                    .repo
                    .instance_settings()
                    .await
                    .map_err(|_| ApiError::internal())?;
                match self
                    .repo
                    .user_profile(user_id)
                    .await
                    .map_err(|_| ApiError::internal())?
                {
                    Some(profile) => Some((
                        user_id,
                        Self::format_user_name(&profile, &settings.user_format),
                    )),
                    None => None,
                }
            }
            None => None,
        };
        Ok(CategoryView {
            id: record.id,
            name: record.name,
            project_id: record.project_id,
            project_name: record.project_name,
            default_assignee,
        })
    }

    /// GET /api/v3/versions. Mirrors VersionsAPI index (UnpaginatedCollection + VersionQuery).
    pub async fn versions_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<VersionListView, ApiError> {
        let (filters, orders, filters_json, sort_json) = parse_version_collection_query(
            params.filters.as_deref(),
            params.sort_by.as_deref(),
            params.group_by.as_deref(),
        )?;
        let records = self
            .repo
            .list_versions(viewer, &filters, &orders)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for record in records {
            let permissions = self
                .repo
                .project_permissions(viewer, record.project_id)
                .await
                .map_err(|_| ApiError::internal())?;
            let can_manage_versions = viewer.active_admin()
                || permissions
                    .iter()
                    .any(|permission| permission == "manage_versions");
            elements.push(VersionView {
                id: record.id,
                name: record.name,
                description: record.description,
                start_date: record.start_date,
                end_date: record.end_date,
                status: record.status,
                sharing: record.sharing,
                created_at: record.created_at,
                updated_at: record.updated_at,
                project_id: record.project_id,
                project_name: record.project_name,
                can_manage_versions,
                defining_project: None,
            });
        }
        let total = elements.len() as i64;
        let can_create = self
            .repo
            .user_can_manage_versions_in_any_project(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(VersionListView {
            total,
            elements,
            filters_json,
            sort_json,
            can_create,
        })
    }

    /// GET /api/v3/versions/:id. Mirrors VersionsAPI show (Version.visible.find + VersionRepresenter).
    pub async fn version_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<VersionView, ApiError> {
        let record = self
            .repo
            .find_visible_version(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let permissions = self
            .repo
            .project_permissions(viewer, record.project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let can_manage_versions = viewer.active_admin()
            || permissions
                .iter()
                .any(|permission| permission == "manage_versions");
        let defining_project = match self
            .repo
            .visible_project_detail_record(viewer, &record.project_id.to_string())
            .await
            .map_err(|_| ApiError::internal())?
        {
            Some(project_record) => Some(self.build_project_detail(viewer, project_record).await?),
            None => None,
        };
        Ok(VersionView {
            id: record.id,
            name: record.name,
            description: record.description,
            start_date: record.start_date,
            end_date: record.end_date,
            status: record.status,
            sharing: record.sharing,
            created_at: record.created_at,
            updated_at: record.updated_at,
            project_id: record.project_id,
            project_name: record.project_name,
            can_manage_versions,
            defining_project,
        })
    }

    /// GET /api/v3/wiki_pages/:id. Mirrors WikiPagesAPI + WikiPageRepresenter (embed_links: true).
    pub async fn wiki_page_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<WikiPageView, ApiError> {
        let record = self
            .repo
            .find_visible_wiki_page(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let permissions = self
            .repo
            .project_permissions(viewer, record.project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let can_add_attachment = viewer.active_admin()
            || permissions
                .iter()
                .any(|permission| permission == "edit_wiki_pages");
        let attachments_total = self
            .repo
            .count_attachments_for("WikiPage", record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let project = match self
            .repo
            .visible_project_detail_record(viewer, &record.project_id.to_string())
            .await
            .map_err(|_| ApiError::internal())?
        {
            Some(project_record) => Some(self.build_project_detail(viewer, project_record).await?),
            None => None,
        };
        Ok(WikiPageView {
            id: record.id,
            title: record.title,
            project,
            attachments_total,
            can_add_attachment,
        })
    }

    /// GET /api/v3/news. Mirrors NewsAPI index (OffsetPaginatedCollection + NewsQuery).
    pub async fn news_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<NewsListView, ApiError> {
        let (filters, filters_json) = parse_news_filters(params.filters.as_deref())?;
        let (orders, sort_json) = parse_news_orders(params.sort_by.as_deref())?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let (total, records) = self
            .repo
            .list_news_page(viewer, &filters, &orders, limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for record in records {
            let permissions = self
                .repo
                .project_permissions(viewer, record.project_id)
                .await
                .map_err(|_| ApiError::internal())?;
            let can_manage_news = viewer.active_admin()
                || permissions
                    .iter()
                    .any(|permission| permission == "manage_news");
            let author_name = self
                .news_author_name(record.author_id, &settings.user_format)
                .await?;
            let description = Self::format_plain_markdown(&record.description);
            elements.push(NewsView {
                id: record.id,
                title: record.title,
                summary: record.summary,
                description,
                created_at: record.created_at,
                updated_at: record.updated_at,
                project_id: record.project_id,
                project_name: record.project_name,
                author_id: record.author_id,
                author_name,
                can_manage_news,
                embedded_project: None,
                embedded_author: None,
            });
        }
        Ok(NewsListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/news/:id. Mirrors NewsAPI show (News.visible.find + NewsRepresenter).
    pub async fn news_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<NewsView, ApiError> {
        let record = self
            .repo
            .find_visible_news(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let permissions = self
            .repo
            .project_permissions(viewer, record.project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let can_manage_news = viewer.active_admin()
            || permissions
                .iter()
                .any(|permission| permission == "manage_news");
        let author_profile = self
            .repo
            .user_profile(record.author_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let author_name = match &author_profile {
            Some(profile) => Self::format_user_name(profile, &settings.user_format),
            None => String::new(),
        };
        let embedded_author = match author_profile {
            Some(profile) => Some(
                self.build_user_view(viewer, profile, &settings.user_format)
                    .await?,
            ),
            None => None,
        };
        let embedded_project = match self
            .repo
            .visible_project_detail_record(viewer, &record.project_id.to_string())
            .await
            .map_err(|_| ApiError::internal())?
        {
            Some(project_record) => Some(self.build_project_detail(viewer, project_record).await?),
            None => None,
        };
        let description = Self::format_plain_markdown(&record.description);
        Ok(NewsView {
            id: record.id,
            title: record.title,
            summary: record.summary,
            description,
            created_at: record.created_at,
            updated_at: record.updated_at,
            project_id: record.project_id,
            project_name: record.project_name,
            author_id: record.author_id,
            author_name,
            can_manage_news,
            embedded_project,
            embedded_author,
        })
    }

    async fn news_author_name(
        &self,
        author_id: i64,
        user_format: &str,
    ) -> Result<String, ApiError> {
        let profile = self
            .repo
            .user_profile(author_id)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(match profile {
            Some(profile) => Self::format_user_name(&profile, user_format),
            None => String::new(),
        })
    }

    /// GET /api/v3/memberships. Mirrors MembershipsAPI index (OffsetPaginatedCollection + MemberQuery).
    pub async fn memberships_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<MembershipListView, ApiError> {
        let actor_ids = self
            .repo
            .project_filter_actor_ids(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let (_, groups) = self
            .repo
            .list_groups_page(10_000, 0)
            .await
            .map_err(|_| ApiError::internal())?;
        let group_ids: Vec<i64> = groups.into_iter().map(|group| group.id).collect();
        let (principal_ids, allow_email) = self
            .repo
            .membership_filter_principals(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        let (mut filters, filters_json) = parse_member_filters(
            params.filters.as_deref(),
            &actor_ids.role_ids,
            &group_ids,
            &principal_ids,
            viewer.id,
        )?;
        filters.user_format = settings.user_format;
        filters.allow_email = allow_email;
        let (orders, sort_json) = parse_member_orders(params.sort_by.as_deref())?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, records) = self
            .repo
            .list_memberships_page(viewer, &filters, &orders, limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for record in records {
            elements.push(self.build_membership_view(viewer, record, false).await?);
        }
        Ok(MembershipListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/memberships/:id. Mirrors MembershipsAPI show (MemberQuery results.find + embed links).
    pub async fn membership_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<MembershipView, ApiError> {
        let record = self
            .repo
            .find_visible_membership(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        self.build_membership_view(viewer, record, true).await
    }

    async fn build_membership_view(
        &self,
        viewer: &UserRecord,
        record: MembershipRecord,
        embed: bool,
    ) -> Result<MembershipView, ApiError> {
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let roles = self
            .repo
            .list_member_roles(record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let can_manage_members = match record.project_id {
            Some(project_id) => {
                let permissions = self
                    .repo
                    .project_permissions(viewer, project_id)
                    .await
                    .map_err(|_| ApiError::internal())?;
                permissions
                    .iter()
                    .any(|permission| permission == "manage_members")
            }
            None => false,
        };
        let principal_profile = match record.user_id {
            Some(user_id) => self
                .repo
                .user_profile(user_id)
                .await
                .map_err(|_| ApiError::internal())?,
            None => None,
        };
        let principal_name = principal_profile
            .as_ref()
            .map(|profile| Self::format_user_name(profile, &settings.user_format));
        let embedded_principal = if embed {
            match principal_profile {
                Some(profile) => Some(
                    self.build_user_view(viewer, profile, &settings.user_format)
                        .await?,
                ),
                None => None,
            }
        } else {
            None
        };
        let embedded_project = if embed {
            match record.project_id {
                Some(project_id) => match self
                    .repo
                    .visible_project_detail_record(viewer, &project_id.to_string())
                    .await
                    .map_err(|_| ApiError::internal())?
                {
                    Some(project_record) => {
                        Some(self.build_project_detail(viewer, project_record).await?)
                    }
                    None => None,
                },
                None => None,
            }
        } else {
            None
        };
        Ok(MembershipView {
            id: record.id,
            created_at: record.created_at,
            updated_at: record.updated_at,
            project_id: record.project_id,
            project_name: record.project_name,
            principal_id: record.user_id,
            principal_name,
            roles,
            can_manage_members,
            embedded_project,
            embedded_principal,
        })
    }

    /// GET /api/v3/project_phase_definitions. Mirrors ProjectPhaseDefinitionsAPI index.
    pub async fn phase_definitions_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<PhaseDefinitionListView, ApiError> {
        let allowed = self
            .repo
            .user_has_project_permission_in_any_project(
                viewer,
                &["view_project_phases", "select_project_phases"],
            )
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        let raw_filters = parse_api_filter_items(params.filters.as_deref())?;
        let orders = parse_api_order_items(params.sort_by.as_deref())?;
        let filters = resolve_unknown_filters(raw_filters);
        let (filters_json, sort_json) = validate_phase_definition_query(&filters, &orders)?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let all = self
            .repo
            .list_phase_definitions()
            .await
            .map_err(|_| ApiError::internal())?;
        let total = all.len() as i64;
        let elements: Vec<PhaseDefinitionView> = if limit <= 0 {
            Vec::new()
        } else {
            all.into_iter()
                .skip(offset.max(0) as usize)
                .take(limit as usize)
                .collect()
        };
        Ok(PhaseDefinitionListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/project_phase_definitions/:id. Mirrors ProjectPhaseDefinitionsAPI show.
    pub async fn phase_definition_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<PhaseDefinitionView, ApiError> {
        let allowed = self
            .repo
            .user_has_project_permission_in_any_project(
                viewer,
                &["view_project_phases", "select_project_phases"],
            )
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        self.repo
            .find_phase_definition(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)
    }

    /// GET /api/v3/project_phases/:id. Mirrors ProjectPhasesAPI show (Project::Phase.visible.find).
    pub async fn project_phase_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<ProjectPhaseView, ApiError> {
        self.repo
            .find_visible_project_phase(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)
    }

    /// GET /api/v3/oauth_applications/:oauth_application_id. Mirrors OAuthApplicationsAPI (authorize_admin).
    pub async fn oauth_application_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<OAuthApplicationView, ApiError> {
        if !viewer.active_admin() {
            return Err(ApiError::missing_permission());
        }
        let record = self
            .repo
            .find_oauth_application(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let owner = match (
            record.owner_type.as_deref(),
            record.owner_id,
            record.owner_user_type.as_deref(),
        ) {
            (Some("SystemUser"), Some(owner_id), _) => Some((owner_id, "System".to_string())),
            (Some("User"), Some(owner_id), Some("SystemUser")) => {
                Some((owner_id, "System".to_string()))
            }
            (Some("User"), Some(owner_id), _) => {
                let settings = self
                    .repo
                    .instance_settings()
                    .await
                    .map_err(|_| ApiError::internal())?;
                match self
                    .repo
                    .user_profile(owner_id)
                    .await
                    .map_err(|_| ApiError::internal())?
                {
                    Some(profile) => Some((
                        owner_id,
                        Self::format_user_name(&profile, &settings.user_format),
                    )),
                    None => None,
                }
            }
            _ => None,
        };
        let scopes: Vec<String> = record
            .scopes
            .split_whitespace()
            .map(str::to_string)
            .collect();
        let redirect_uris: Vec<String> = record
            .redirect_uri
            .split(['\r', '\n'])
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect();
        Ok(OAuthApplicationView {
            id: record.id,
            name: record.name,
            client_id: record.uid,
            confidential: record.confidential,
            created_at: record.created_at,
            updated_at: record.updated_at,
            scopes,
            redirect_uris,
            owner,
        })
    }

    /// GET /api/v3/help_texts. Mirrors HelpTextsAPI index (AttributeHelpText.visible + UnpaginatedCollection).
    pub async fn help_texts_list_view(
        &self,
        viewer: &UserRecord,
    ) -> Result<Vec<HelpTextView>, ApiError> {
        let records = self
            .repo
            .list_visible_help_texts(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(records.into_iter().map(help_text_to_view).collect())
    }

    /// GET /api/v3/help_texts/:id. Mirrors HelpTextsAPI show (AttributeHelpText.visible.find).
    pub async fn help_text_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<HelpTextView, ApiError> {
        let record = self
            .repo
            .find_visible_help_text(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        Ok(help_text_to_view(record))
    }

    /// GET /api/v3/relations. Mirrors RelationsAPI index (RelationPaginatedCollectionRepresenter).
    pub async fn relations_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<RelationListView, ApiError> {
        let (filters, filters_json) = parse_relation_filters(params.filters.as_deref())?;
        let (orders, sort_json) = parse_relation_orders(params.sort_by.as_deref())?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, records) = self
            .repo
            .list_relations_page(viewer, &filters, &orders, limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(records.len());
        for record in records {
            let permissions = self
                .repo
                .work_package_permissions(viewer, record.from_project_id, record.from_id)
                .await
                .map_err(|_| ApiError::internal())?;
            let can_manage = permissions
                .iter()
                .any(|permission| permission == "manage_work_package_relations");
            let name = relation_label(&record.relation_type).to_string();
            let reverse_type = relation_reverse_type(&record.relation_type).to_string();
            let show_lag = matches!(record.relation_type.as_str(), "follows" | "precedes");
            elements.push(RelationView {
                id: record.id,
                name,
                relation_type: record.relation_type,
                reverse_type,
                lag: record.lag,
                show_lag,
                description: record.description,
                from_id: record.from_id,
                from_subject: record.from_subject,
                to_id: record.to_id,
                to_subject: record.to_subject,
                can_manage,
            });
        }
        Ok(RelationListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/relations/:id. Mirrors RelationsAPI show (Relation.visible.find + RelationRepresenter embed_links).
    pub async fn relation_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<RelationDetailView, ApiError> {
        let record = self
            .repo
            .find_visible_relation(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let permissions = self
            .repo
            .work_package_permissions(viewer, record.from_project_id, record.from_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let can_manage = permissions
            .iter()
            .any(|permission| permission == "manage_work_package_relations");
        let relation = RelationView {
            id: record.id,
            name: relation_label(&record.relation_type).to_string(),
            relation_type: record.relation_type.clone(),
            reverse_type: relation_reverse_type(&record.relation_type).to_string(),
            lag: record.lag,
            show_lag: matches!(record.relation_type.as_str(), "follows" | "precedes"),
            description: record.description,
            from_id: record.from_id,
            from_subject: record.from_subject,
            to_id: record.to_id,
            to_subject: record.to_subject,
            can_manage,
        };
        let from = self
            .work_package_detail_view(viewer, record.from_id)
            .await?;
        let to = self.work_package_detail_view(viewer, record.to_id).await?;
        Ok(RelationDetailView { relation, from, to })
    }

    /// GET /api/v3/labels. Mirrors LabelsAPI index (OffsetPaginatedCollection + LabelQuery name order).
    pub async fn labels_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<LabelListView, ApiError> {
        if !self
            .repo
            .user_has_view_work_package(viewer)
            .await
            .map_err(|_| ApiError::internal())?
        {
            return Err(ApiError::missing_permission());
        }
        let raw_filters = parse_api_filter_items(params.filters.as_deref())?;
        let orders = parse_api_order_items(params.sort_by.as_deref())?;
        let filters = resolve_label_filters(raw_filters);
        if filters.iter().any(|filter| {
            !matches!(filter.kind, LabelFilterKind::Unknown)
                && matches!(filter.operator, ApiFilterOperator::NonString)
        }) {
            return Err(ApiError::internal());
        }
        let (filters_json, sort_json, name_filter) = validate_label_query(&filters, &orders)?;
        ensure_label_runtime_filters(&filters)?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, elements) = self
            .repo
            .list_labels_page(name_filter.as_ref(), limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(LabelListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/labels/:id. Mirrors LabelsAPI show.
    pub async fn label_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<LabelView, ApiError> {
        if !self
            .repo
            .user_has_view_work_package(viewer)
            .await
            .map_err(|_| ApiError::internal())?
        {
            return Err(ApiError::missing_permission());
        }
        self.repo
            .find_label(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)
    }

    /// GET /api/v3/projects/:id/labels and /api/v3/workspaces/:id/labels.
    /// Mirrors LabelsByWorkspaceAPI index (authorize_in_any_work_package view_work_packages + relevance order).
    pub async fn project_labels_view(
        &self,
        viewer: &UserRecord,
        key: &str,
        params: ListQueryParams,
    ) -> Result<ProjectLabelsView, ApiError> {
        let record = self
            .repo
            .visible_project_detail_record(viewer, key)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let allowed = self
            .repo
            .user_has_work_package_permission_in_project(viewer, record.id, "view_work_packages")
            .await
            .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        let raw_filters = parse_api_filter_items(params.filters.as_deref())?;
        let orders = parse_api_order_items(params.sort_by.as_deref())?;
        let filters = resolve_label_filters(raw_filters);
        if filters.iter().any(|filter| {
            !matches!(filter.kind, LabelFilterKind::Unknown)
                && matches!(filter.operator, ApiFilterOperator::NonString)
        }) {
            return Err(ApiError::internal());
        }
        let (filters_json, sort_json, name_filter) = validate_label_query(&filters, &orders)?;
        ensure_label_runtime_filters(&filters)?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, elements) = self
            .repo
            .list_project_labels_page(record.id, name_filter.as_ref(), limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(ProjectLabelsView {
            project_id: record.id,
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/capabilities. Mirrors CapabilitiesAPI index (SqlIndex over CapabilityQuery).
    pub async fn capabilities_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
        select_raw: Option<&str>,
    ) -> Result<CapabilityListView, ApiError> {
        let raw_filters = parse_api_filter_items(params.filters.as_deref())?;
        let orders = parse_api_order_items(params.sort_by.as_deref())?;
        let entries = resolve_capability_filters(raw_filters);
        let (filters_json, sort_json, filter_set) = validate_capability_query(&entries, &orders)?;
        let select = parse_capability_select(select_raw);
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (query_limit, query_offset) = if matches!(select, CapabilitySelect::Total) {
            (0, 0)
        } else {
            (limit, offset)
        };
        let actions = all_capability_action_definitions();
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let (total, records) = self
            .repo
            .list_capabilities_page(viewer, &filter_set, &actions, query_limit, query_offset)
            .await
            .map_err(|_| ApiError::internal())?;
        let elements = records
            .into_iter()
            .map(|record| build_capability_view(record, &settings.user_format))
            .collect();
        Ok(CapabilityListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
            select,
        })
    }

    /// GET /api/v3/capabilities/:id. Mirrors CapabilitiesAPI wildcard show (SqlShow).
    pub async fn capability_detail_view(
        &self,
        viewer: &UserRecord,
        raw_id: &str,
    ) -> Result<CapabilityView, ApiError> {
        let Some(identifier) = parse_capability_identifier(raw_id) else {
            return Err(ApiError::not_found());
        };
        let filter_set = CapabilityFilterSet {
            conditions: vec![CapabilityFilterCondition::IdIn(vec![identifier])],
        };
        let actions = all_capability_action_definitions();
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let (total, records) = self
            .repo
            .list_capabilities_page(viewer, &filter_set, &actions, 1, 0)
            .await
            .map_err(|_| ApiError::internal())?;
        let Some(record) = records.into_iter().next() else {
            return Err(ApiError::not_found());
        };
        if total <= 0 {
            return Err(ApiError::not_found());
        }
        Ok(build_capability_view(record, &settings.user_format))
    }

    /// GET /api/v3/principals. Mirrors PrincipalsAPI index (Principal.visible.not_builtin + UserRepresenter).
    pub async fn principals_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<PrincipalListView, ApiError> {
        let (filters_json, sort_json, filter_set, list_orders) =
            self.validate_principal_query(viewer, &params, true).await?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let (total, profiles) = self
            .repo
            .list_principals_page(
                viewer,
                &filter_set,
                &list_orders,
                &settings.user_format,
                viewer.active_admin(),
                limit,
                offset,
            )
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(profiles.len());
        for profile in profiles {
            elements.push(
                self.build_user_view(viewer, profile, &settings.user_format)
                    .await?,
            );
        }
        Ok(PrincipalListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/principals/:id. Mirrors PrincipalsAPI show (Principal.visible.find + factory representer).
    pub async fn principal_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<UserView, ApiError> {
        self.user_detail_view(viewer, id).await
    }

    /// GET /api/v3/work_packages/:id. Mirrors WorkPackagesAPI show + WorkPackageRepresenter (embed_links: true).
    pub async fn work_package_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<WorkPackageView, ApiError> {
        let record = self
            .repo
            .find_visible_work_package(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(|| {
                ApiError::not_found_with(
                    "The work package you are looking for cannot be found or has been deleted.",
                )
            })?;
        let type_view = self
            .repo
            .find_type(record.type_id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::internal)?;
        let priority_view = self
            .repo
            .find_priority(record.priority_id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::internal)?;
        let status_view = self
            .repo
            .find_status(record.status_id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::internal)?
            .into_view(self.entitlements);
        let project_record = self
            .repo
            .visible_project_detail_record(viewer, &record.project_id.to_string())
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::internal)?;
        let project_view = self.build_project_detail(viewer, project_record).await?;
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let author_profile = self
            .repo
            .user_profile(record.author_id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::internal)?;
        let author_view = self
            .build_user_view(viewer, author_profile, &settings.user_format)
            .await?;
        let assignee_view = match record.assigned_to_id {
            Some(user_id) => match self
                .repo
                .user_profile(user_id)
                .await
                .map_err(|_| ApiError::internal())?
            {
                Some(profile) => Some(
                    self.build_user_view(viewer, profile, &settings.user_format)
                        .await?,
                ),
                None => None,
            },
            None => None,
        };
        let responsible_view = match record.responsible_id {
            Some(user_id) => match self
                .repo
                .user_profile(user_id)
                .await
                .map_err(|_| ApiError::internal())?
            {
                Some(profile) => Some(
                    self.build_user_view(viewer, profile, &settings.user_format)
                        .await?,
                ),
                None => None,
            },
            None => None,
        };
        let permissions = self
            .repo
            .project_permissions(viewer, record.project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let wp_permissions = self
            .repo
            .work_package_permissions(viewer, record.project_id, record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let project_has = |name: &str| permissions.iter().any(|permission| permission == name);
        let wp_has = |name: &str| wp_permissions.iter().any(|permission| permission == name);
        let can_manage_project_versions = project_has("manage_versions");
        let can_view_project_phases = project_has("view_project_phases");
        let can_update = wp_has("edit_work_packages")
            || project_has("assign_versions")
            || project_has("change_work_package_status")
            || project_has("manage_subtasks")
            || project_has("move_work_packages");
        let can_delete = project_has("delete_work_packages");
        let can_move = project_has("move_work_packages");
        let can_copy = project_has("add_work_packages");
        let can_export = wp_has("export_work_packages");
        let can_configure_form = viewer.active_admin();
        let can_add_attachment =
            wp_has("edit_work_packages") || wp_has("add_work_package_attachments");
        let can_view_watchers = project_has("view_work_package_watchers");
        let can_add_watchers = project_has("add_work_package_watchers");
        let can_delete_watchers = project_has("delete_work_package_watchers");
        let can_manage_relations = wp_has("manage_work_package_relations");
        let can_manage_subtasks = project_has("manage_subtasks");
        let can_add_comment = wp_has("add_work_package_comments");
        let can_view_file_links = project_has("view_file_links");
        let can_manage_file_links = project_has("manage_file_links");
        let can_view_meetings = self
            .repo
            .user_has_view_meetings_in_any_project(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        let target_versions = self
            .repo
            .list_work_package_versions(record.id, "target")
            .await
            .map_err(|_| ApiError::internal())?
            .into_iter()
            .map(|record| version_view_from_record(record, can_manage_project_versions))
            .collect();
        let observed_versions = self
            .repo
            .list_work_package_versions(record.id, "observed_in")
            .await
            .map_err(|_| ApiError::internal())?
            .into_iter()
            .map(|record| version_view_from_record(record, can_manage_project_versions))
            .collect();
        let labels = self
            .repo
            .list_work_package_labels(record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let relation_records = self
            .repo
            .list_relations_for_work_package(viewer, record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let mut relations = Vec::with_capacity(relation_records.len());
        for rel in relation_records {
            let rel_permissions = self
                .repo
                .work_package_permissions(viewer, rel.from_project_id, rel.from_id)
                .await
                .map_err(|_| ApiError::internal())?;
            let can_manage = viewer.active_admin()
                || rel_permissions
                    .iter()
                    .any(|permission| permission == "manage_work_package_relations");
            relations.push(RelationView {
                id: rel.id,
                name: relation_label(&rel.relation_type).to_string(),
                relation_type: rel.relation_type.clone(),
                reverse_type: relation_reverse_type(&rel.relation_type).to_string(),
                lag: rel.lag,
                show_lag: matches!(rel.relation_type.as_str(), "follows" | "precedes"),
                description: rel.description,
                from_id: rel.from_id,
                from_subject: rel.from_subject,
                to_id: rel.to_id,
                to_subject: rel.to_subject,
                can_manage,
            });
        }
        let attachments_total = self
            .repo
            .count_attachments_for("WorkPackage", record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let config_settings = self
            .repo
            .configuration_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let enabled_modules = self
            .repo
            .project_enabled_modules(record.project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let any_phase_active = self
            .repo
            .project_has_active_phase(record.project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let description =
            Self::format_plain_markdown(record.description.as_deref().unwrap_or_default());
        let children = self
            .repo
            .list_visible_work_package_children(viewer, record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let ancestors = self
            .repo
            .list_visible_work_package_ancestors(viewer, record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let parent = record
            .parent_id
            .and_then(|parent_id| ancestors.iter().find(|item| item.id == parent_id).cloned());
        let is_milestone = type_view.is_milestone;
        Ok(WorkPackageView {
            record,
            description,
            is_milestone,
            type_name: type_view.name.clone(),
            type_view,
            priority_view,
            project_view,
            status_view,
            author_view,
            assignee_view,
            responsible_view,
            target_versions,
            observed_versions,
            labels,
            relations,
            attachments_total,
            enabled_modules,
            any_phase_active,
            can_view_project_phases,
            can_manage_project_versions,
            can_update,
            can_delete,
            can_move,
            can_copy,
            can_export,
            can_configure_form,
            can_add_attachment,
            can_view_watchers,
            can_add_watchers,
            can_delete_watchers,
            can_manage_relations,
            can_manage_subtasks,
            can_add_comment,
            can_view_file_links,
            can_manage_file_links,
            can_view_meetings,
            children,
            parent,
            ancestors,
            viewer_id: viewer.id,
            viewer_is_admin: viewer.active_admin(),
            hours_per_day: config_settings.hours_per_day,
        })
    }

    /// Shared visibility check for activity sub-resources (Journal.visible? && !meeting_cause?).
    pub async fn activity_subresource_visible(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<(), ApiError> {
        let journal = self
            .repo
            .find_work_package_activity_journal(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        if journal_is_meeting_cause(&journal.cause) {
            return Err(ApiError::not_found());
        }
        let wp = self
            .repo
            .find_visible_work_package(viewer, journal.work_package_id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        if journal.restricted {
            let permissions = self
                .repo
                .project_permissions(viewer, wp.project_id)
                .await
                .map_err(|_| ApiError::internal())?;
            let allowed = viewer.active_admin()
                || permissions
                    .iter()
                    .any(|permission| permission == "view_internal_comments");
            if !allowed {
                return Err(ApiError::not_found());
            }
        }
        Ok(())
    }

    /// GET /api/v3/activities/:id. Mirrors ActivitiesAPI show (Journal.visible? && !meeting_cause?).
    pub async fn activity_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
        url_root: &str,
    ) -> Result<ActivityShowView, ApiError> {
        let Some(journal) = self
            .repo
            .find_work_package_activity_journal(id)
            .await
            .map_err(|_| ApiError::internal())?
        else {
            if let Some(target) = self
                .repo
                .find_non_work_package_activity_journal(id)
                .await
                .map_err(|_| ApiError::internal())?
            {
                if let Some(project_id) = target.project_id {
                    if self
                        .repo
                        .visible_project_detail_record(viewer, &project_id.to_string())
                        .await
                        .map_err(|_| ApiError::internal())?
                        .is_some()
                    {
                        return Err(ApiError::internal());
                    }
                }
            }
            return Err(ApiError::not_found());
        };
        if journal_is_meeting_cause(&journal.cause) {
            return Err(ApiError::not_found());
        }
        let wp_id = journal.work_package_id;
        if self
            .repo
            .find_visible_work_package(viewer, wp_id)
            .await
            .map_err(|_| ApiError::internal())?
            .is_none()
        {
            return Err(ApiError::not_found());
        }
        let activities = self
            .work_package_activities_view(viewer, wp_id, url_root)
            .await?;
        let activity = activities
            .elements
            .into_iter()
            .find(|element| element.id == id)
            .ok_or_else(ApiError::not_found)?;
        let work_package = self.work_package_detail_view(viewer, wp_id).await?;
        Ok(ActivityShowView {
            activity,
            work_package,
        })
    }

    /// GET /api/v3/work_packages/:id/activities. Mirrors ActivitiesByWorkPackageAPI index.
    pub async fn work_package_activities_view(
        &self,
        viewer: &UserRecord,
        id: i64,
        url_root: &str,
    ) -> Result<WorkPackageActivitiesView, ApiError> {
        let wp = self
            .repo
            .find_visible_work_package(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(|| {
                ApiError::not_found_with(
                    "The work package you are looking for cannot be found or has been deleted.",
                )
            })?;
        let journals = self
            .repo
            .list_work_package_journals(id)
            .await
            .map_err(|_| ApiError::internal())?;
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let permissions = self
            .repo
            .project_permissions(viewer, wp.project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        let wp_permissions = self
            .repo
            .work_package_permissions(viewer, wp.project_id, wp.id)
            .await
            .map_err(|_| ApiError::internal())?;
        let can_see_internal = viewer.active_admin()
            || permissions
                .iter()
                .any(|permission| permission == "view_internal_comments");
        let can_edit_all = permissions
            .iter()
            .any(|permission| permission == "edit_work_package_comments");
        let can_edit_own = wp_permissions
            .iter()
            .any(|permission| permission == "edit_own_work_package_comments")
            || permissions
                .iter()
                .any(|permission| permission == "edit_own_work_package_comments");
        let mut elements = Vec::new();
        let mut previous: Option<JournalWorkPackageData> = None;
        let mut previous_labels: Vec<String> = Vec::new();
        for journal in journals {
            let labels = self
                .repo
                .list_journal_label_names(journal.id)
                .await
                .map_err(|_| ApiError::internal())?;
            if journal.restricted && !can_see_internal {
                previous = journal.data.clone();
                previous_labels = labels;
                continue;
            }
            let mut details: Vec<ActivityDetailView> = Vec::new();
            if let Some(cause) = &journal.cause {
                if cause.get("type").and_then(|value| value.as_str())
                    == Some("meeting_agenda_item_added")
                {
                    if let Some(meeting_id) =
                        cause.get("meeting_id").and_then(|value| value.as_i64())
                    {
                        if let Some(info) = self
                            .repo
                            .find_meeting_cause_info(meeting_id, wp.id)
                            .await
                            .map_err(|_| ApiError::internal())?
                        {
                            let label = format!(
                                "{} – {}",
                                info.title,
                                info.formatted_start_time.unwrap_or_default()
                            );
                            let raw = format!("Added to meeting {label}");
                            let mut href = format!("{url_root}/meetings/{meeting_id}");
                            if let Some(agenda_id) = info.agenda_item_id {
                                href.push_str(&format!("#meeting-agenda-item-{agenda_id}"));
                            }
                            let html = format!(
                                "<strong>Added to meeting</strong> <a href=\"{}\">{}</a>",
                                html_escape(&href),
                                html_escape(&label)
                            );
                            details.push(ActivityDetailView {
                                format: "custom",
                                raw,
                                html,
                            });
                        }
                    }
                }
            }
            if let Some(data) = &journal.data {
                let prev = previous.as_ref();
                let old_i64 = |f: fn(&JournalWorkPackageData) -> Option<i64>| prev.and_then(f);
                let old_bool = |f: fn(&JournalWorkPackageData) -> Option<bool>| prev.and_then(f);
                let old_i32 = |f: fn(&JournalWorkPackageData) -> Option<i32>| prev.and_then(f);
                let old_f64 = |f: fn(&JournalWorkPackageData) -> Option<f64>| prev.and_then(f);
                let prev_subject = prev.and_then(|data| data.subject.as_deref());
                let prev_description = prev.and_then(|data| data.description.as_deref());
                let prev_due_date = prev.and_then(|data| data.due_date.as_deref());
                let prev_start_date = prev.and_then(|data| data.start_date.as_deref());
                if data.type_id.is_some() && data.type_id != old_i64(|d| d.type_id) {
                    let name = match data.type_id {
                        Some(type_id) => self
                            .repo
                            .find_type(type_id)
                            .await
                            .map_err(|_| ApiError::internal())?
                            .map(|view| view.name)
                            .unwrap_or_default(),
                        None => String::new(),
                    };
                    details.push(set_to_detail("Type", &name, true));
                }
                if data.project_id.is_some() && data.project_id != old_i64(|d| d.project_id) {
                    let name = match data.project_id {
                        Some(project_id) => self
                            .repo
                            .visible_project_detail_record(viewer, &project_id.to_string())
                            .await
                            .map_err(|_| ApiError::internal())?
                            .and_then(|project| project.name)
                            .unwrap_or_else(|| "a non-visible project".to_string()),
                        None => String::new(),
                    };
                    details.push(set_to_detail("Project", &name, true));
                }
                if let Some(subject) = data.subject.as_deref() {
                    if Some(subject) != prev_subject {
                        details.push(set_to_detail("Subject", subject, true));
                    }
                }
                let description = data.description.as_deref().unwrap_or("").trim();
                if !description.is_empty() && Some(description) != prev_description {
                    details.push(description_detail(journal.id, wp.id, url_root));
                }
                if let Some(due_date) = data.due_date.as_deref() {
                    if Some(due_date) != prev_due_date {
                        details.push(set_to_detail(
                            "Finish date",
                            &format_date_us(due_date),
                            true,
                        ));
                    }
                }
                if data.status_id.is_some() && data.status_id != old_i64(|d| d.status_id) {
                    let name = match data.status_id {
                        Some(status_id) => self
                            .repo
                            .find_status(status_id)
                            .await
                            .map_err(|_| ApiError::internal())?
                            .map(|status| status.name)
                            .unwrap_or_default(),
                        None => String::new(),
                    };
                    details.push(set_to_detail("Status", &name, true));
                }
                if data.assigned_to_id.is_some()
                    && data.assigned_to_id != old_i64(|d| d.assigned_to_id)
                {
                    if let Some(user_id) = data.assigned_to_id {
                        let name = self
                            .activity_user_name(user_id, &settings.user_format)
                            .await?;
                        details.push(set_to_detail("Assignee", &name, true));
                    }
                }
                if data.priority_id.is_some() && data.priority_id != old_i64(|d| d.priority_id) {
                    let name = match data.priority_id {
                        Some(priority_id) => self
                            .repo
                            .find_priority(priority_id)
                            .await
                            .map_err(|_| ApiError::internal())?
                            .map(|priority| priority.name)
                            .unwrap_or_default(),
                        None => String::new(),
                    };
                    details.push(set_to_detail("Priority", &name, true));
                }
                if data.author_id.is_some() && data.author_id != old_i64(|d| d.author_id) {
                    if let Some(user_id) = data.author_id {
                        let name = self
                            .activity_user_name(user_id, &settings.user_format)
                            .await?;
                        details.push(set_to_detail("Author", &name, true));
                    }
                }
                if data.done_ratio.is_some() && data.done_ratio != old_i32(|d| d.done_ratio) {
                    if let Some(done_ratio) = data.done_ratio {
                        details.push(set_to_detail("% Complete", &format!("{done_ratio}%"), true));
                    }
                }
                if data.estimated_hours.is_some()
                    && data.estimated_hours != old_f64(|d| d.estimated_hours)
                {
                    if let Some(hours) = data.estimated_hours {
                        details.push(set_to_detail("Work", &format_hours_chronic(hours), true));
                    }
                }
                if let Some(start_date) = data.start_date.as_deref() {
                    if Some(start_date) != prev_start_date {
                        details.push(set_to_detail(
                            "Start date",
                            &format_date_us(start_date),
                            true,
                        ));
                    }
                }
                if data.parent_id.is_some() && data.parent_id != old_i64(|d| d.parent_id) {
                    if let Some(parent_id) = data.parent_id {
                        let subject = self
                            .repo
                            .find_visible_work_package(viewer, parent_id)
                            .await
                            .map_err(|_| ApiError::internal())?
                            .map(|parent| parent.subject)
                            .unwrap_or_else(|| "a non-visible work package".to_string());
                        details.push(set_to_detail("Parent", &subject, true));
                    }
                }
                if data.schedule_manually.is_some()
                    && data.schedule_manually != old_bool(|d| d.schedule_manually)
                {
                    let value = if data.schedule_manually.unwrap_or(false) {
                        "set to Manual"
                    } else {
                        "set to Automatic"
                    };
                    details.push(ActivityDetailView {
                        format: "custom",
                        raw: format!("Scheduling mode {value}"),
                        html: format!("<strong>Scheduling mode</strong> {value}"),
                    });
                }
                if data.duration.is_some() && data.duration != old_i32(|d| d.duration) {
                    if let Some(duration) = data.duration {
                        details.push(set_to_detail("Duration", &days_label(duration), true));
                    }
                }
                if data.ignore_non_working_days.is_some()
                    && data.ignore_non_working_days != old_bool(|d| d.ignore_non_working_days)
                {
                    let value = if data.ignore_non_working_days.unwrap_or(false) {
                        "include non-working days"
                    } else {
                        "working days only"
                    };
                    details.push(set_to_detail("Working days", value, true));
                }
                if data.remaining_hours.is_some()
                    && data.remaining_hours != old_f64(|d| d.remaining_hours)
                {
                    if let Some(hours) = data.remaining_hours {
                        details.push(set_to_detail(
                            "Remaining work",
                            &format_hours_chronic(hours),
                            true,
                        ));
                    }
                }
                if previous_labels.is_empty() && !labels.is_empty() {
                    details.push(set_to_detail("Labels", &labels.join(", "), true));
                }
            }
            let notes = journal.notes.as_deref().unwrap_or("");
            let activity_type = if notes.is_empty() && !details.is_empty() {
                "Activity"
            } else {
                "Activity::Comment"
            };
            let (comment_raw, comment_html) = if notes.is_empty() {
                (String::new(), String::new())
            } else {
                let formatted = Self::format_plain_markdown(notes);
                (formatted.raw, formatted.html)
            };
            let can_add_attachment = if journal.restricted {
                permissions
                    .iter()
                    .any(|permission| permission == "edit_others_internal_comments")
                    || (permissions
                        .iter()
                        .any(|permission| permission == "edit_own_internal_comments")
                        && journal.user_id == viewer.id)
            } else {
                can_edit_all || (can_edit_own && journal.user_id == viewer.id)
            };
            elements.push(ActivityView {
                id: journal.id,
                activity_type,
                comment_raw,
                comment_html,
                version: journal.version,
                internal: journal.restricted,
                created_at: journal.created_at,
                updated_at: journal.updated_at,
                details,
                work_package_id: wp.id,
                work_package_subject: wp.subject.clone(),
                user_id: journal.user_id,
                can_add_attachment,
            });
            previous = journal.data.clone();
            previous_labels = labels;
        }
        Ok(WorkPackageActivitiesView {
            work_package_id: id,
            elements,
        })
    }

    async fn activity_user_name(
        &self,
        user_id: i64,
        user_format: &str,
    ) -> Result<String, ApiError> {
        let Some(profile) = self
            .repo
            .user_profile(user_id)
            .await
            .map_err(|_| ApiError::internal())?
        else {
            return Ok(String::new());
        };
        Ok(Self::format_user_name(&profile, user_format))
    }

    async fn validate_principal_query(
        &self,
        viewer: &UserRecord,
        params: &ListQueryParams,
        principal_list_mode: bool,
    ) -> Result<(String, Option<String>, PrincipalFilterSet, Vec<ListOrder>), ApiError> {
        let parsed_filters = parse_filter_list(params.filters.as_deref())?;
        let raw_orders = match params.sort_by.as_deref() {
            Some(raw) => parse_sort_pairs(raw)?,
            None => Vec::new(),
        };
        let entries = resolve_principal_filters(parsed_filters);
        let need_visible_principals = entries
            .iter()
            .any(|entry| matches!(entry.kind, PrincipalFilterKind::Id));
        let need_active_projects = entries.iter().any(|entry| {
            matches!(
                entry.kind,
                PrincipalFilterKind::Member
                    | PrincipalFilterKind::AccessToAnythingInProject
                    | PrincipalFilterKind::InvitableToMeetingInProject
            )
        });
        let mut wp_candidates: Vec<i64> = Vec::new();
        let mut message_candidates: Vec<i64> = Vec::new();
        for entry in &entries {
            match entry.kind {
                PrincipalFilterKind::MentionableOnWorkPackage
                | PrincipalFilterKind::InternalMentionableOnWorkPackage => {
                    for value in &entry.values {
                        wp_candidates.push(ruby_to_i(value));
                    }
                }
                PrincipalFilterKind::MentionableOnMessage => {
                    for value in &entry.values {
                        message_candidates.push(ruby_to_i(value));
                    }
                }
                _ => {}
            }
        }
        let visible_principal_ids = if need_visible_principals {
            self.repo
                .visible_principal_ids(viewer)
                .await
                .map_err(|_| ApiError::internal())?
        } else {
            Vec::new()
        };
        let visible_active_project_ids = if need_active_projects {
            let (_, projects) = self
                .repo
                .list_projects_page(
                    viewer,
                    &[ProjectListFilter::ActiveEquals(true)],
                    &[],
                    10_000,
                    0,
                )
                .await
                .map_err(|_| ApiError::internal())?;
            projects.into_iter().map(|project| project.id).collect()
        } else {
            Vec::new()
        };
        let visible_work_package_ids = if wp_candidates.is_empty() {
            Vec::new()
        } else {
            self.repo
                .list_visible_work_package_ids_subset(viewer, &wp_candidates)
                .await
                .map_err(|_| ApiError::internal())?
        };
        let visible_message_ids = if message_candidates.is_empty() {
            Vec::new()
        } else {
            self.repo
                .list_visible_message_ids_subset(viewer, &message_candidates)
                .await
                .map_err(|_| ApiError::internal())?
        };
        validate_principal_query_parts(
            &entries,
            &raw_orders,
            viewer.id,
            &visible_principal_ids,
            &visible_active_project_ids,
            &visible_work_package_ids,
            &visible_message_ids,
            principal_list_mode,
        )
    }

    /// GET /api/v3/work_packages/:id/available_assignees. Mirrors AvailableAssigneesAPI index.
    pub async fn work_package_available_assignees_view(
        &self,
        viewer: &UserRecord,
        id: i64,
        params: ListQueryParams,
    ) -> Result<WorkPackageAvailableAssigneesView, ApiError> {
        let record = self
            .repo
            .find_visible_work_package(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(|| {
                ApiError::not_found_with(
                    "The work package you are looking for cannot be found or has been deleted.",
                )
            })?;
        let permissions = self
            .repo
            .work_package_permissions(viewer, record.project_id, record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        if !permissions
            .iter()
            .any(|permission| permission == "edit_work_packages")
        {
            return Err(ApiError::missing_permission());
        }
        let (filters_json, sort_json, filter_set, list_orders) = self
            .validate_principal_query(viewer, &params, false)
            .await?;
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let profiles = self
            .repo
            .list_possible_assignee_profiles(
                record.id,
                record.project_id,
                &filter_set,
                &list_orders,
                &settings.user_format,
                viewer.active_admin(),
            )
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(profiles.len());
        for profile in profiles {
            elements.push(
                self.build_user_view(viewer, profile, &settings.user_format)
                    .await?,
            );
        }
        Ok(WorkPackageAvailableAssigneesView {
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/workspaces/:id/available_assignees. Mirrors Workspaces::AvailableAssigneesAPI index.
    pub async fn project_available_assignees_view(
        &self,
        viewer: &UserRecord,
        key: &str,
        params: ListQueryParams,
    ) -> Result<ProjectAvailableAssigneesView, ApiError> {
        let project = self
            .repo
            .visible_project_detail_record(viewer, key)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        let permissions = self
            .repo
            .project_permissions(viewer, project.id)
            .await
            .map_err(|_| ApiError::internal())?;
        if !permissions
            .iter()
            .any(|permission| permission == "add_work_packages")
        {
            return Err(ApiError::missing_permission());
        }
        let (filters_json, sort_json, filter_set, list_orders) = self
            .validate_principal_query(viewer, &params, false)
            .await?;
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let profiles = self
            .repo
            .list_possible_assignee_profiles_for_project(
                project.id,
                &filter_set,
                &list_orders,
                &settings.user_format,
                viewer.active_admin(),
            )
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(profiles.len());
        for profile in profiles {
            elements.push(
                self.build_user_view(viewer, profile, &settings.user_format)
                    .await?,
            );
        }
        Ok(ProjectAvailableAssigneesView {
            elements,
            filters_json,
            sort_json,
        })
    }

    /// Shared visibility check for work package sub-resources (404 with work package specific message).
    pub async fn ensure_visible_work_package(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<(), ApiError> {
        let record = self
            .repo
            .find_visible_work_package(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?;
        if record.is_none() {
            return Err(ApiError::not_found_with(
                "The work package you are looking for cannot be found or has been deleted.",
            ));
        }
        Ok(())
    }

    /// GET /api/v3/work_packages/:id/watchers. Mirrors WatchersAPI index.
    pub async fn work_package_watchers_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<WorkPackageWatchersView, ApiError> {
        let record = self
            .repo
            .find_visible_work_package(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(|| {
                ApiError::not_found_with(
                    "The work package you are looking for cannot be found or has been deleted.",
                )
            })?;
        let permissions = self
            .repo
            .project_permissions(viewer, record.project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        if !permissions
            .iter()
            .any(|permission| permission == "view_work_package_watchers")
        {
            return Err(ApiError::missing_permission());
        }
        let profiles = self
            .repo
            .list_work_package_watcher_profiles(id)
            .await
            .map_err(|_| ApiError::internal())?;
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(profiles.len());
        for profile in profiles {
            elements.push(
                self.build_user_view(viewer, profile, &settings.user_format)
                    .await?,
            );
        }
        Ok(WorkPackageWatchersView {
            work_package_id: id,
            elements,
        })
    }

    /// GET /api/v3/work_packages/:id/available_watchers. Mirrors WatchersAPI available_watchers (SqlFallbackedIndex).
    pub async fn work_package_available_watchers_view(
        &self,
        viewer: &UserRecord,
        id: i64,
        params: ListQueryParams,
    ) -> Result<WorkPackageAvailableWatchersView, ApiError> {
        let record = self
            .repo
            .find_visible_work_package(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(|| {
                ApiError::not_found_with(
                    "The work package you are looking for cannot be found or has been deleted.",
                )
            })?;
        let permissions = self
            .repo
            .project_permissions(viewer, record.project_id)
            .await
            .map_err(|_| ApiError::internal())?;
        if !permissions
            .iter()
            .any(|permission| permission == "add_work_package_watchers")
        {
            return Err(ApiError::missing_permission());
        }
        let (_, groups) = self
            .repo
            .list_groups_page(10_000, 0)
            .await
            .map_err(|_| ApiError::internal())?;
        let allowed_group_ids: Vec<i64> = groups.into_iter().map(|group| group.id).collect();
        let (filters, filters_json) =
            parse_user_filters(params.filters.as_deref(), &allowed_group_ids)?;
        let (orders, sort_json) = parse_user_orders(params.sort_by.as_deref())?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let public = self
            .repo
            .visible_project_detail_record(viewer, &record.project_id.to_string())
            .await
            .map_err(|_| ApiError::internal())?
            .map(|project| project.public)
            .unwrap_or(false);
        let settings = self
            .repo
            .instance_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let (total, profiles) = self
            .repo
            .list_available_watcher_profiles(
                record.id,
                record.project_id,
                public,
                &filters,
                &orders,
                &settings.user_format,
                limit,
                offset,
            )
            .await
            .map_err(|_| ApiError::internal())?;
        let mut elements = Vec::with_capacity(profiles.len());
        for profile in profiles {
            elements.push(
                self.build_user_view(viewer, profile, &settings.user_format)
                    .await?,
            );
        }
        Ok(WorkPackageAvailableWatchersView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/work_packages/:id/attachments. Mirrors AttachmentsByWorkPackageAPI read.
    pub async fn work_package_attachments_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<WorkPackageAttachmentsView, ApiError> {
        let record = self
            .repo
            .find_visible_work_package(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(|| {
                ApiError::not_found_with(
                    "The work package you are looking for cannot be found or has been deleted.",
                )
            })?;
        let total = self
            .repo
            .count_attachments_for("WorkPackage", record.id)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(WorkPackageAttachmentsView {
            work_package_id: id,
            total,
        })
    }

    /// GET /api/v3/work_packages/:id/revisions. Mirrors RevisionsByWorkPackageAPI (empty changesets fixture).
    pub async fn work_package_revisions_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<WorkPackageRevisionsView, ApiError> {
        let record = self
            .repo
            .find_visible_work_package(viewer, id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(|| {
                ApiError::not_found_with(
                    "The work package you are looking for cannot be found or has been deleted.",
                )
            })?;
        Ok(WorkPackageRevisionsView {
            work_package_id: record.id,
        })
    }

    /// GET /api/v3/time_entries/schema. Mirrors TimeEntrySchemaAPI authorization.
    pub async fn time_entry_schema_view(&self, viewer: &UserRecord) -> Result<(), ApiError> {
        if !self
            .repo
            .user_can_view_time_entry_schema(viewer)
            .await
            .map_err(|_| ApiError::internal())?
        {
            return Err(ApiError::missing_permission());
        }
        Ok(())
    }

    /// GET /api/v3/time_entries/:id. Fixture has no time entries; only the 404 path is observable.
    pub async fn time_entry_detail_view(
        &self,
        _viewer: &UserRecord,
        _id: &str,
    ) -> Result<(), ApiError> {
        Err(ApiError::not_found())
    }

    /// GET /api/v3/groups. Mirrors GroupsAPI index (SqlFallbackedIndex + GroupQuery).
    pub async fn groups_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<GroupListView, ApiError> {
        self.authorize_groups_access(viewer).await?;
        let raw_filters = parse_api_filter_items(params.filters.as_deref())?;
        let orders = parse_api_order_items(params.sort_by.as_deref())?;
        let filters = resolve_unknown_filters(raw_filters);
        let (filters_json, sort_json) = validate_group_query(&filters, &orders)?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, elements) = self
            .repo
            .list_groups_page(limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(GroupListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/groups/:id. Mirrors GroupsAPI show.
    pub async fn group_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<GroupView, ApiError> {
        self.authorize_groups_access(viewer).await?;
        self.repo
            .find_group(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)
    }

    async fn authorize_groups_access(&self, viewer: &UserRecord) -> Result<(), ApiError> {
        if viewer.active_admin() {
            return Ok(());
        }
        let allowed = self
            .repo
            .user_has_project_permission_in_any_project(viewer, &["view_members", "manage_members"])
            .await
            .map_err(|_| ApiError::internal())?;
        if allowed {
            Ok(())
        } else {
            Err(ApiError::missing_permission())
        }
    }

    /// GET /api/v3/placeholder_users. Mirrors PlaceholderUsersAPI index + PlaceholderUserQuery.
    pub async fn placeholder_users_list_view(
        &self,
        viewer: &UserRecord,
        params: ListQueryParams,
    ) -> Result<PlaceholderUserListView, ApiError> {
        let _ = viewer;
        let raw_filters = parse_api_filter_items(params.filters.as_deref())?;
        let orders = parse_api_order_items(params.sort_by.as_deref())?;
        let filters = resolve_placeholder_filters(raw_filters);
        if filters.iter().any(|filter| {
            !matches!(filter.kind, PlaceholderFilterKind::Unknown)
                && matches!(filter.operator, ApiFilterOperator::NonString)
        }) {
            return Err(ApiError::internal());
        }
        let (filters_json, sort_json) = validate_placeholder_query(&filters, &orders)?;
        ensure_placeholder_runtime_filters(&filters)?;
        let (page, page_size, limit, offset) = self.resolve_list_window(&params).await?;
        let (total, elements) = self
            .repo
            .list_placeholder_users_page(limit, offset)
            .await
            .map_err(|_| ApiError::internal())?;
        Ok(PlaceholderUserListView {
            total,
            page,
            page_size,
            elements,
            filters_json,
            sort_json,
        })
    }

    /// GET /api/v3/placeholder_users/:id. Mirrors PlaceholderUsersAPI show (manage permission first).
    pub async fn placeholder_user_detail_view(
        &self,
        viewer: &UserRecord,
        id: i64,
    ) -> Result<PlaceholderUserView, ApiError> {
        let allowed = viewer.active_admin()
            || self
                .repo
                .user_has_project_permission_in_any_project(viewer, &["manage_members"])
                .await
                .map_err(|_| ApiError::internal())?;
        if !allowed {
            return Err(ApiError::missing_permission());
        }
        self.repo
            .find_placeholder_user(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)
    }

    async fn authorize_roles_access(&self, viewer: &UserRecord) -> Result<(), ApiError> {
        let allowed = self
            .repo
            .user_can_view_members_in_any_project(viewer)
            .await
            .map_err(|_| ApiError::internal())?;
        if allowed {
            Ok(())
        } else {
            Err(ApiError::missing_permission())
        }
    }

    async fn resolve_list_window(
        &self,
        params: &ListQueryParams,
    ) -> Result<(i64, i64, i64, i64), ApiError> {
        let settings = self
            .repo
            .configuration_settings()
            .await
            .map_err(|_| ApiError::internal())?;
        let max_page_size = if settings.maximum_api_v3_page_size > 0 {
            settings.maximum_api_v3_page_size
        } else {
            20
        };
        let default_page_size = settings.per_page_options.first().copied().unwrap_or(20);
        let page_raw = params.offset.as_deref().map(ruby_to_i).unwrap_or(1);
        let page = if page_raw > 0 { page_raw } else { 1 };
        let requested = params
            .page_size
            .as_deref()
            .map(ruby_to_i)
            .unwrap_or(default_page_size);
        let page_size = if requested == -1 || requested > max_page_size {
            max_page_size
        } else {
            requested
        };
        let limit = if page_size > 0 { page_size } else { 0 };
        let offset = if limit == 0 {
            0
        } else {
            (page - 1).saturating_mul(limit)
        };
        Ok((page, page_size, limit, offset))
    }

    pub async fn get_status(&self, user: &UserRecord, id: i64) -> Result<StatusView, ApiError> {
        let can_access = self
            .repo
            .user_has_view_work_package(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !can_access {
            return Err(ApiError::missing_permission());
        }

        let visible_in_any_project = self
            .repo
            .user_has_view_work_packages_in_any_project(user)
            .await
            .map_err(|_| ApiError::internal())?;
        if !visible_in_any_project {
            return Err(ApiError::not_found());
        }

        let row = self
            .repo
            .find_status(id)
            .await
            .map_err(|_| ApiError::internal())?
            .ok_or_else(ApiError::not_found)?;
        Ok(row.into_view(self.entitlements))
    }
}

fn journal_is_meeting_cause(cause: &Option<serde_json::Value>) -> bool {
    matches!(
        cause
            .as_ref()
            .and_then(|value| value.get("type"))
            .and_then(|value| value.as_str()),
        Some(
            "meeting_agenda_item_added"
                | "meeting_agenda_item_removed"
                | "meeting_agenda_item_moved"
                | "meeting_agenda_item_discussed"
                | "meeting_outcome_recorded"
        )
    )
}

fn html_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn format_date_us(raw: &str) -> String {
    let parts: Vec<&str> = raw.split('-').collect();
    if parts.len() == 3 {
        format!("{}/{}/{}", parts[1], parts[2], parts[0])
    } else {
        raw.to_string()
    }
}

fn format_hours_chronic(hours: f64) -> String {
    let total_minutes = (hours * 60.0).round() as i64;
    let whole_hours = total_minutes / 60;
    let minutes = total_minutes % 60;
    if minutes == 0 {
        format!("{whole_hours}h")
    } else {
        format!("{whole_hours}h {minutes}m")
    }
}

fn days_label(days: i32) -> String {
    if days == 1 {
        "1 day".to_string()
    } else {
        format!("{days} days")
    }
}

fn set_to_detail(label: &str, value: &str, italic_html: bool) -> ActivityDetailView {
    let raw = format!("{label} set to {value}");
    let html = if italic_html {
        format!(
            "<strong>{}</strong> set to <i>{}</i>",
            html_escape(label),
            html_escape(value)
        )
    } else {
        format!(
            "<strong>{}</strong> set to {}",
            html_escape(label),
            html_escape(value)
        )
    };
    ActivityDetailView {
        format: "custom",
        raw,
        html,
    }
}

fn description_detail(journal_id: i64, work_package_id: i64, url_root: &str) -> ActivityDetailView {
    let url = format!("{url_root}/journals/{journal_id}/diff/description");
    let html_url = format!("{url}?activity_page=work_packages%2F{work_package_id}");
    ActivityDetailView {
        format: "custom",
        raw: format!("Description set ({url})"),
        html: format!(
            "<strong>Description</strong> set (<a target=\"_top\" class=\"diff-details\" href=\"{}\">Details</a>)",
            html_escape(&html_url)
        ),
    }
}

fn ruby_to_i(raw: &str) -> i64 {
    let trimmed = raw.trim_start();
    let mut chars = trimmed.chars().peekable();
    let mut sign: i64 = 1;
    if let Some(&first) = chars.peek() {
        if first == '-' {
            sign = -1;
            chars.next();
        } else if first == '+' {
            chars.next();
        }
    }
    let mut value: i64 = 0;
    let mut digits = 0usize;
    for ch in chars {
        let Some(digit) = ch.to_digit(10) else {
            break;
        };
        value = value.saturating_mul(10).saturating_add(i64::from(digit));
        digits += 1;
    }
    if digits == 0 {
        0
    } else {
        sign * value
    }
}

fn camel_to_snake(name: &str) -> String {
    let mut out = String::new();
    for (index, ch) in name.chars().enumerate() {
        if ch.is_ascii_uppercase() {
            if index > 0 && !out.ends_with('_') {
                out.push('_');
            }
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn project_phase_dynamic_id(snake: &str) -> Option<i64> {
    let rest = snake
        .strip_prefix("project_phase_")
        .or_else(|| snake.strip_prefix("project_phase"))?;
    if rest.is_empty() || !rest.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    rest.parse::<i64>().ok()
}

fn custom_field_dynamic_id(snake: &str) -> Option<i64> {
    for prefix in ["custom_field_", "custom_field", "cf_"] {
        if let Some(rest) = snake.strip_prefix(prefix) {
            if !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit()) {
                return rest.parse::<i64>().ok();
            }
        }
    }
    None
}

fn humanize_spaced(name: &str) -> String {
    let joined = camel_to_snake(name)
        .split('_')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut chars = joined.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

fn humanize(name: &str) -> String {
    camel_to_snake(name)
        .split('_')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    format!(
                        "{}{}",
                        first.to_ascii_uppercase(),
                        chars.as_str().to_ascii_lowercase()
                    )
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join("")
}

fn humanize_phrase(name: &str) -> String {
    let spaced = camel_to_snake(name).replace('_', " ");
    let mut chars = spaced.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

fn contains_schema_pair_pattern(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index].is_ascii_digit() {
            let mut digits_end = index;
            while digits_end < chars.len() && chars[digits_end].is_ascii_digit() {
                digits_end += 1;
            }
            if digits_end < chars.len() && chars[digits_end] == '-' {
                let next = digits_end + 1;
                if next < chars.len() && chars[next].is_ascii_digit() {
                    return true;
                }
            }
            index = digits_end;
        } else {
            index += 1;
        }
    }
    false
}

fn schema_pair_component(text: &str) -> i64 {
    let mut value: i64 = 0;
    let mut any = false;
    for ch in text.trim_start().chars() {
        let Some(digit) = ch.to_digit(10) else {
            break;
        };
        any = true;
        value = value.saturating_mul(10).saturating_add(i64::from(digit));
    }
    if any {
        value
    } else {
        0
    }
}

fn parse_schema_filter_pairs(raw: &str) -> Result<Vec<(i64, i64)>, ApiError> {
    let malformed =
        || ApiError::invalid_query("The query parameter 'filters' is missing or malformed.");
    let parsed: serde_json::Value = serde_json::from_str(raw).map_err(|_| malformed())?;
    let Some(items) = parsed.as_array() else {
        return Err(ApiError::internal());
    };
    let Some(first) = items.first() else {
        return Err(ApiError::internal());
    };
    let Some(first_obj) = first.as_object() else {
        return Err(ApiError::internal());
    };
    let Some(id_value) = first_obj.get("id") else {
        return Err(malformed());
    };
    let Some(id_obj) = id_value.as_object() else {
        return Err(malformed());
    };
    if id_obj.get("operator").and_then(|value| value.as_str()) != Some("=") {
        return Err(malformed());
    }
    let Some(values) = id_obj.get("values").and_then(|value| value.as_array()) else {
        return Err(ApiError::internal());
    };
    let mut pairs = Vec::with_capacity(values.len());
    for value in values {
        let Some(text) = value.as_str() else {
            return Err(ApiError::internal());
        };
        if !contains_schema_pair_pattern(text) {
            return Err(malformed());
        }
        let mut parts = text.split('-');
        let project_part = parts.next().unwrap_or("");
        let type_part = parts.next().unwrap_or("");
        pairs.push((
            schema_pair_component(project_part),
            schema_pair_component(type_part),
        ));
    }
    Ok(pairs)
}

fn push_project_datetime_from(applied: &mut Vec<ProjectListFilter>, column: u8, value: String) {
    match column {
        0 => applied.push(ProjectListFilter::CreatedAtFrom(value)),
        1 => applied.push(ProjectListFilter::UpdatedAtFrom(value)),
        _ => applied.push(ProjectListFilter::LatestActivityFrom(value)),
    }
}

fn push_project_datetime_to(
    applied: &mut Vec<ProjectListFilter>,
    column: u8,
    value: String,
    end_of_day_upper: bool,
) {
    match column {
        0 => applied.push(ProjectListFilter::CreatedAtTo(value, end_of_day_upper)),
        1 => applied.push(ProjectListFilter::UpdatedAtTo(value, end_of_day_upper)),
        _ => applied.push(ProjectListFilter::LatestActivityTo(value, end_of_day_upper)),
    }
}

fn parse_project_phase_condition(
    label: &str,
    operator: &str,
    values: &[String],
) -> Result<ProjectPhaseCondition, ApiError> {
    parse_project_phase_condition_with(label, operator, values, false)
}

fn parse_project_phase_gate_condition(
    label: &str,
    operator: &str,
    values: &[String],
) -> Result<ProjectPhaseCondition, ApiError> {
    parse_project_phase_condition_with(label, operator, values, true)
}

fn parse_project_phase_condition_with(
    label: &str,
    operator: &str,
    values: &[String],
    on_date_uses_last: bool,
) -> Result<ProjectPhaseCondition, ApiError> {
    let operator_valid = matches!(operator, "t" | "w" | "=d" | "<>d" | "!*");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let requires_value = matches!(operator, "=d" | "<>d");
    let has_present = values.iter().any(|value| !value.trim().is_empty());
    if requires_value && !has_present {
        errors.push("can't be blank.");
    }
    if matches!(operator, "=d" | "<>d") {
        for value in values {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !is_iso_date(trimmed) {
                errors.push("is not a valid date.");
                break;
            }
        }
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters {label} {}",
            errors.join(" and ")
        )));
    }
    match operator {
        "=d" => {
            let raw = if on_date_uses_last {
                values.last()
            } else {
                values.first()
            };
            let date = raw.map(|value| value.trim()).unwrap_or("").to_string();
            Ok(ProjectPhaseCondition::OnDate(date))
        }
        "<>d" => {
            let start = values
                .first()
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            let end = values
                .last()
                .map(|value| value.trim())
                .filter(|value| !value.is_empty())
                .map(str::to_string);
            Ok(ProjectPhaseCondition::Between { start, end })
        }
        "!*" => Ok(ProjectPhaseCondition::None),
        "t" => Ok(ProjectPhaseCondition::Today),
        _ => Ok(ProjectPhaseCondition::ThisWeek),
    }
}

fn project_phase_gate_parts(snake: &str) -> Option<(&'static str, bool, i64)> {
    for (prefix, gate, is_start) in [
        ("project_start_gate_", "start", true),
        ("project_finish_gate_", "finish", false),
        ("project_start_gate", "start", true),
        ("project_finish_gate", "finish", false),
    ] {
        if let Some(rest) = snake.strip_prefix(prefix) {
            if !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit()) {
                if let Ok(id) = rest.parse::<i64>() {
                    return Some((gate, is_start, id));
                }
            }
        }
    }
    None
}

fn resolve_user_action_definitions(values: &[String]) -> Vec<UserActionDefinition> {
    let mut definitions: Vec<UserActionDefinition> = Vec::new();
    let mut seen_values: Vec<&str> = Vec::new();
    for value in values {
        if seen_values.contains(&value.as_str()) {
            continue;
        }
        seen_values.push(value.as_str());
        for row in actions_data::ACTION_ROWS {
            if row.id == value.as_str() {
                definitions.push(UserActionDefinition {
                    id: row.id.to_string(),
                    permission: row.permission.to_string(),
                    global: row.global,
                    module: row.module.map(str::to_string),
                    grant_to_admin: row.grant_to_admin,
                    public: row.public,
                });
            }
        }
    }
    definitions
}

fn parse_project_custom_field_list_filter(
    label: &str,
    filter: &ParsedFilter,
    allowed_ids: &[i64],
    allow_not: bool,
    admin_only_error: bool,
    viewer_is_admin: bool,
) -> Result<(bool, Vec<i64>), ApiError> {
    let operator_valid = if allow_not {
        matches!(filter.operator.as_str(), "=" | "!")
    } else {
        filter.operator == "="
    };
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present: Vec<&str> = filter
        .values
        .iter()
        .map(String::as_str)
        .filter(|value| !value.trim().is_empty())
        .collect();
    if matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
        errors.push("can't be blank.");
    }
    let mut allowed_strings: Vec<String> = allowed_ids.iter().map(i64::to_string).collect();
    allowed_strings.push("-1".to_string());
    let mut unique: Vec<&str> = Vec::new();
    let mut values_valid = true;
    for value in &present {
        if unique.contains(value) {
            values_valid = false;
        }
        unique.push(value);
        if !allowed_strings.iter().any(|allowed| allowed == value) {
            values_valid = false;
        }
    }
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if admin_only_error && !viewer_is_admin {
        errors.push("filter does not exist.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters {label} {}",
            errors.join(" and ")
        )));
    }
    let ids: Vec<i64> = present
        .iter()
        .filter_map(|value| value.parse::<i64>().ok())
        .collect();
    Ok((filter.operator == "!", ids))
}

fn parse_project_type_filter(
    label: &str,
    filter: &ParsedFilter,
    allowed_ids: &[i64],
    column: ProjectTypeColumn,
) -> Result<ProjectListFilter, ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=" | "!");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present: Vec<&str> = filter
        .values
        .iter()
        .map(String::as_str)
        .filter(|value| !value.trim().is_empty())
        .collect();
    if matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
        errors.push("can't be blank.");
    }
    let mut allowed_strings: Vec<String> = allowed_ids.iter().map(i64::to_string).collect();
    allowed_strings.push("-1".to_string());
    let mut unique: Vec<&str> = Vec::new();
    let mut values_valid = true;
    for value in &present {
        if unique.contains(value) {
            values_valid = false;
        }
        unique.push(value);
        if !allowed_strings.iter().any(|allowed| allowed == value) {
            values_valid = false;
        }
    }
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters {label} {}",
            errors.join(" and ")
        )));
    }
    let include_null = present.contains(&"-1");
    let ids: Vec<i64> = present
        .iter()
        .filter(|value| **value != "-1")
        .filter_map(|value| value.parse::<i64>().ok())
        .collect();
    Ok(ProjectListFilter::ProjectTypeFilter {
        column,
        negated: filter.operator == "!",
        ids,
        include_null,
    })
}

fn is_iso_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    for (index, byte) in bytes.iter().enumerate() {
        if index == 4 || index == 7 {
            continue;
        }
        if !byte.is_ascii_digit() {
            return false;
        }
    }
    let month: u32 = value[5..7].parse().unwrap_or(0);
    let day: u32 = value[8..10].parse().unwrap_or(0);
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

fn validate_date_value(label: &str, value: &str, is_date: bool) -> Result<String, ApiError> {
    if is_iso_date(value) {
        Ok(value.to_string())
    } else {
        let kind = if is_date { "date" } else { "datetime" };
        Err(ApiError::invalid_query(format!(
            "{label} is not a valid {kind}."
        )))
    }
}

fn parse_date_filter_condition(
    label: &str,
    operator: &str,
    values: &[String],
    is_date: bool,
) -> Result<(Option<String>, Option<String>, bool, bool), ApiError> {
    let invalid_operator = || {
        ApiError::invalid_query(format!(
            "{label} Operator is not set to one of the allowed values."
        ))
    };
    let first_value = values.first().map(|value| value.as_str()).unwrap_or("");
    match operator {
        "=d" => {
            let value = validate_date_value(label, first_value, is_date)?;
            Ok((Some(value.clone()), Some(value), !is_date, false))
        }
        ">d" => {
            if first_value.is_empty() {
                return Ok((None, None, false, false));
            }
            let value = validate_date_value(label, first_value, is_date)?;
            Ok((Some(value), None, false, false))
        }
        "<d" => {
            if first_value.is_empty() {
                return Ok((None, None, false, false));
            }
            let value = validate_date_value(label, first_value, is_date)?;
            Ok((None, Some(value), false, false))
        }
        "<>d" => {
            let from = values
                .first()
                .map(|value| value.as_str())
                .filter(|value| !value.is_empty())
                .map(|value| validate_date_value(label, value, is_date))
                .transpose()?;
            let to = values
                .get(1)
                .map(|value| value.as_str())
                .filter(|value| !value.is_empty())
                .map(|value| validate_date_value(label, value, is_date))
                .transpose()?;
            Ok((from, to, false, false))
        }
        "!*" if is_date => Ok((None, None, false, true)),
        _ => Err(invalid_operator()),
    }
}

enum CollectionListFilterMode {
    In(Vec<i64>, bool),
    NotIn(Vec<i64>),
    Any,
    None,
}

fn parse_list_filter_condition(
    label: &str,
    filter: &CollectionFilterSpec,
    allowed_ids: &[i64],
    allow_me: bool,
    viewer_id: i64,
) -> Result<CollectionListFilterMode, ApiError> {
    let blank_error = || ApiError::invalid_query(format!("{label} can't be blank."));
    let invalid_values = || ApiError::invalid_query(format!("{label} filter has invalid values."));
    let invalid_operator = || {
        ApiError::invalid_query(format!(
            "{label} Operator is not set to one of the allowed values."
        ))
    };
    match filter.operator.as_str() {
        "*" => Ok(CollectionListFilterMode::Any),
        "!*" => Ok(CollectionListFilterMode::None),
        "=" | "!" => {
            let mut ids: Vec<i64> = Vec::new();
            let mut include_null = false;
            let mut has_value = false;
            let mut seen: Vec<&str> = Vec::new();
            for value in &filter.values {
                let raw = value.trim();
                if raw.is_empty() {
                    continue;
                }
                if seen.contains(&raw) {
                    return Err(invalid_values());
                }
                seen.push(raw);
                has_value = true;
                if raw == "-1" {
                    if filter.operator == "=" {
                        include_null = true;
                    } else {
                        ids.push(-1);
                    }
                    continue;
                }
                if allow_me && raw == "me" {
                    ids.push(viewer_id);
                    continue;
                }
                let id = raw.parse::<i64>().map_err(|_| invalid_values())?;
                if !allowed_ids.contains(&id) {
                    return Err(invalid_values());
                }
                ids.push(id);
            }
            if !has_value {
                return Err(blank_error());
            }
            if filter.operator == "=" {
                Ok(CollectionListFilterMode::In(ids, include_null))
            } else {
                Ok(CollectionListFilterMode::NotIn(ids))
            }
        }
        _ => Err(invalid_operator()),
    }
}

fn parse_list_optional_filter(
    label: &str,
    filter: &CollectionFilterSpec,
    allowed_ids: &[i64],
) -> Result<CollectionListFilterMode, ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("Operator is not set to one of the allowed values.");
    }
    let present: Vec<&str> = filter
        .values
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .collect();
    if operator_valid && matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
        errors.push("can't be blank.");
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut values_valid = true;
    for raw in &present {
        if seen.contains(raw) {
            values_valid = false;
        }
        seen.push(raw);
        if *raw == "-1" {
            continue;
        }
        match raw.parse::<i64>() {
            Ok(id) if allowed_ids.contains(&id) => {}
            _ => values_valid = false,
        }
    }
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "{label} {}",
            errors.join(" and ")
        )));
    }
    if filter.operator == "*" {
        return Ok(CollectionListFilterMode::Any);
    }
    if filter.operator == "!*" {
        return Ok(CollectionListFilterMode::None);
    }
    let mut ids = Vec::new();
    let mut include_null = false;
    for raw in present {
        if raw == "-1" {
            if filter.operator == "=" {
                include_null = true;
            } else {
                ids.push(-1);
            }
            continue;
        }
        let id = raw
            .parse::<i64>()
            .map_err(|_| ApiError::invalid_query(format!("{label} filter has invalid values.")))?;
        ids.push(id);
    }
    if filter.operator == "=" {
        Ok(CollectionListFilterMode::In(ids, include_null))
    } else {
        Ok(CollectionListFilterMode::NotIn(ids))
    }
}

fn validate_optional_list_values(
    label: &str,
    filter: &CollectionFilterSpec,
    allowed_ids: &[i64],
) -> Result<(), ApiError> {
    let invalid_values = || ApiError::invalid_query(format!("{label} filter has invalid values."));
    let mut seen: Vec<&str> = Vec::new();
    for value in &filter.values {
        let raw = value.trim();
        if raw.is_empty() {
            continue;
        }
        if seen.contains(&raw) {
            return Err(invalid_values());
        }
        seen.push(raw);
        if raw == "-1" {
            continue;
        }
        let id = raw.parse::<i64>().map_err(|_| invalid_values())?;
        if !allowed_ids.contains(&id) {
            return Err(invalid_values());
        }
    }
    Ok(())
}

fn parse_huge_list_filter(
    label: &str,
    filter: &CollectionFilterSpec,
    visible_ids: &[i64],
) -> Result<(bool, Vec<i64>), ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=" | "!");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("Operator is not set to one of the allowed values.");
    }
    let request_present = filter.values.iter().any(|value| !value.trim().is_empty());
    if operator_valid && !request_present {
        errors.push("can't be blank.");
    }
    let visible_strings: Vec<String> = visible_ids.iter().map(|id| id.to_string()).collect();
    let mut unique_values: Vec<&str> = Vec::new();
    for value in &filter.values {
        let raw = value.as_str();
        if !unique_values.contains(&raw) {
            unique_values.push(raw);
        }
    }
    let values_valid = unique_values.iter().all(|value| {
        *value == "{id}" || *value == "templated" || visible_strings.iter().any(|id| id == value)
    });
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "{label} {}",
            errors.join(" and ")
        )));
    }
    let negated = filter.operator == "!";
    let mut ids = Vec::new();
    for value in unique_values {
        if value == "{id}" || value == "templated" {
            continue;
        }
        let id = value
            .parse::<i64>()
            .map_err(|_| ApiError::invalid_query(format!("{label} filter has invalid values.")))?;
        ids.push(id);
    }
    Ok((negated, ids))
}

fn parse_version_filter_ids(
    label: &str,
    filter: &CollectionFilterSpec,
    allowed_ids: &[i64],
) -> Result<Vec<i64>, ApiError> {
    let blank_error = || ApiError::invalid_query(format!("{label} can't be blank."));
    let invalid_values = || ApiError::invalid_query(format!("{label} filter has invalid values."));
    if filter.values.is_empty() {
        return Err(blank_error());
    }
    let present: Vec<&str> = filter
        .values
        .iter()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .collect();
    if present.is_empty() {
        return Err(blank_error());
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut ids = Vec::with_capacity(present.len());
    for raw in present {
        if seen.contains(&raw) {
            return Err(invalid_values());
        }
        seen.push(raw);
        if raw == "-1" {
            ids.push(-1);
            continue;
        }
        let id = raw.parse::<i64>().map_err(|_| invalid_values())?;
        if !allowed_ids.contains(&id) {
            return Err(invalid_values());
        }
        ids.push(id);
    }
    Ok(ids)
}

fn parse_numeric_filter_condition(
    label: &str,
    filter: &CollectionFilterSpec,
) -> Result<NumericFilterCondition, ApiError> {
    let invalid_operator = || {
        ApiError::invalid_query(format!(
            "{label} Operator is not set to one of the allowed values."
        ))
    };
    let blank_error = || ApiError::invalid_query(format!("{label} can't be blank."));
    let not_integer = || ApiError::invalid_query(format!("{label} is not an integer."));
    let blank_and_not_integer =
        || ApiError::invalid_query(format!("{label} can't be blank. and is not an integer."));
    match filter.operator.as_str() {
        "*" => Ok(NumericFilterCondition::Any),
        "!*" => Ok(NumericFilterCondition::None),
        "=" | "!" | ">=" | "<=" => {
            if filter.values.is_empty() {
                return Err(blank_error());
            }
            let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
            if !has_present {
                return Err(blank_and_not_integer());
            }
            let mut parsed = Vec::with_capacity(filter.values.len());
            for value in &filter.values {
                let parsed_value = value.trim().parse::<i64>().map_err(|_| not_integer())?;
                parsed.push(parsed_value);
            }
            match filter.operator.as_str() {
                "=" => Ok(NumericFilterCondition::In(parsed)),
                "!" => Ok(NumericFilterCondition::NotIn(parsed)),
                ">=" => Ok(NumericFilterCondition::GreaterOrEqual(parsed[0])),
                "<=" => Ok(NumericFilterCondition::LessOrEqual(parsed[0])),
                _ => Err(invalid_operator()),
            }
        }
        _ => Err(invalid_operator()),
    }
}

fn parse_boolean_filter_condition(
    label: &str,
    filter: &CollectionFilterSpec,
) -> Result<bool, ApiError> {
    let invalid_operator = || {
        ApiError::invalid_query(format!(
            "{label} Operator is not set to one of the allowed values."
        ))
    };
    match filter.operator.as_str() {
        "=" | "!" => {
            let present: Vec<&str> = filter
                .values
                .iter()
                .map(|value| value.as_str().trim())
                .filter(|value| !value.is_empty())
                .collect();
            if present.is_empty() {
                return Err(ApiError::invalid_query(format!("{label} can't be blank.")));
            }
            if present.iter().any(|value| *value != "t" && *value != "f") {
                return Err(ApiError::invalid_query(format!(
                    "{label} filter has invalid values."
                )));
            }
            if present.len() > 1 {
                return Err(ApiError::invalid_query(format!(
                    "{label} only one value allowed"
                )));
            }
            Ok((filter.operator == "=" && present[0] == "t")
                || (filter.operator == "!" && present[0] == "f"))
        }
        _ => Err(invalid_operator()),
    }
}

struct ParsedFilter {
    key: String,
    operator: String,
    values: Vec<String>,
}

fn ruby_json_parse_error(raw: &str, error: &serde_json::Error) -> String {
    let bytes = raw.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() && bytes[index].is_ascii_whitespace() {
        index += 1;
    }
    if index < bytes.len() && bytes[index].is_ascii_alphabetic() {
        let start = index;
        while index < bytes.len() && (bytes[index].is_ascii_alphanumeric() || bytes[index] == b'_')
        {
            index += 1;
        }
        let token = &raw[start..index];
        if !matches!(token, "true" | "false" | "null") {
            let prefix = &raw[..start];
            let line = prefix.matches('\n').count() + 1;
            let column = prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
            return format!("unexpected token '{token}' at line {line} column {column}");
        }
    }
    error.to_string()
}

fn parse_filter_list(raw: Option<&str>) -> Result<Vec<ParsedFilter>, ApiError> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let malformed =
        || ApiError::invalid_query("The query parameter 'filters' is missing or malformed.");
    let value: serde_json::Value = serde_json::from_str(raw).map_err(|_| malformed())?;
    let items = value.as_array().ok_or_else(malformed)?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let obj = item.as_object().ok_or_else(malformed)?;
        if obj.len() != 1 {
            return Err(malformed());
        }
        let Some((key, spec)) = obj.iter().next() else {
            return Err(malformed());
        };
        let spec = spec.as_object().ok_or_else(malformed)?;
        let operator = spec
            .get("operator")
            .and_then(|value| value.as_str())
            .ok_or_else(malformed)?
            .to_string();
        let values_value = spec.get("values").ok_or_else(malformed)?;
        let values_array = values_value.as_array().ok_or_else(malformed)?;
        let mut values = Vec::with_capacity(values_array.len());
        for value in values_array {
            let Some(text) = value.as_str() else {
                return Err(malformed());
            };
            values.push(text.to_string());
        }
        out.push(ParsedFilter {
            key: key.clone(),
            operator,
            values,
        });
    }
    Ok(out)
}

fn normalized_filters_json(entries: &[(String, String, Vec<String>)]) -> String {
    let items: Vec<serde_json::Value> = entries
        .iter()
        .map(|(key, operator, values)| {
            let mut spec = serde_json::Map::new();
            spec.insert(
                "operator".to_string(),
                serde_json::Value::String(operator.clone()),
            );
            spec.insert(
                "values".to_string(),
                serde_json::Value::Array(
                    values
                        .iter()
                        .cloned()
                        .map(serde_json::Value::String)
                        .collect(),
                ),
            );
            let mut item = serde_json::Map::new();
            item.insert(key.clone(), serde_json::Value::Object(spec));
            serde_json::Value::Object(item)
        })
        .collect();
    serde_json::to_string(&serde_json::Value::Array(items)).unwrap_or_else(|_| "[]".into())
}

fn parse_user_filters(
    raw: Option<&str>,
    allowed_group_ids: &[i64],
) -> Result<(Vec<UserListFilter>, String), ApiError> {
    let parsed = parse_filter_list(raw)?;
    let mut applied: Vec<UserListFilter> = Vec::new();
    let mut normalized: Vec<(String, String, Vec<String>)> = Vec::new();
    for filter in parsed {
        let snake = camel_to_snake(&filter.key);
        match snake.as_str() {
            "status" => {
                let operator_valid = matches!(filter.operator.as_str(), "=" | "!");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let present: Vec<&str> = filter
                    .values
                    .iter()
                    .map(String::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .collect();
                if matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
                    errors.push("can't be blank.");
                }
                let mut unique: Vec<&str> = Vec::new();
                let mut values_valid = true;
                for value in &present {
                    if unique.contains(value) {
                        values_valid = false;
                    }
                    unique.push(value);
                    if !matches!(
                        *value,
                        "active" | "registered" | "locked" | "invited" | "deleted"
                    ) {
                        values_valid = false;
                    }
                }
                if !values_valid {
                    errors.push("filter has invalid values.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters Status {}",
                        errors.join(" and ")
                    )));
                }
                let ids: Vec<i32> = present
                    .iter()
                    .map(|value| match *value {
                        "active" => 1,
                        "registered" => 2,
                        "locked" => 3,
                        "invited" => 4,
                        _ => 5,
                    })
                    .collect();
                if filter.operator == "=" {
                    applied.push(UserListFilter::StatusIn(ids));
                } else {
                    applied.push(UserListFilter::StatusNotIn(ids));
                }
                normalized.retain(|(key, _, _)| key != "status");
                normalized.push(("status".into(), filter.operator.clone(), filter.values));
            }
            "login" => {
                if !matches!(filter.operator.as_str(), "=" | "!" | "~" | "!~") {
                    return Err(ApiError::invalid_query(
                        "Filters Username is not set to one of the allowed values.",
                    ));
                }
                if filter.values.iter().all(|value| value.trim().is_empty()) {
                    return Err(ApiError::invalid_query("Filters Username can't be blank."));
                }
                let mapped = match filter.operator.as_str() {
                    "=" => UserListFilter::LoginEquals(filter.values.clone()),
                    "!" => UserListFilter::LoginNotEquals(filter.values.clone()),
                    "~" => UserListFilter::LoginContains(filter.values.clone()),
                    _ => UserListFilter::LoginNotContains(filter.values.clone()),
                };
                applied.push(mapped);
                normalized.retain(|(key, _, _)| key != "login");
                normalized.push(("login".into(), filter.operator, filter.values));
            }
            "name" => {
                let blank = || ApiError::invalid_query("Filters Name can't be blank.");
                let invalid_op = || {
                    ApiError::invalid_query("Filters Name is not set to one of the allowed values.")
                };
                let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                match filter.operator.as_str() {
                    "=" | "!" => {
                        if !has_present {
                            return Err(blank());
                        }
                        if filter.operator == "=" {
                            applied.push(UserListFilter::NameEquals(filter.values.clone()));
                        } else {
                            applied.push(UserListFilter::NameNotEquals(filter.values.clone()));
                        }
                    }
                    "~" | "!~" => {
                        if !has_present {
                            return Err(blank());
                        }
                        let value = filter.values.first().cloned().unwrap_or_default();
                        if filter.operator == "~" {
                            applied.push(UserListFilter::NameContains(value));
                        } else {
                            applied.push(UserListFilter::NameNotContains(value));
                        }
                    }
                    _ => return Err(invalid_op()),
                }
                normalized.retain(|(key, _, _)| key != "name");
                normalized.push(("name".into(), filter.operator, filter.values));
            }
            "any_name_attribute" => {
                let blank = || ApiError::invalid_query("Filters Name attributes can't be blank.");
                let invalid_op = || {
                    ApiError::invalid_query(
                        "Filters Name attributes is not set to one of the allowed values.",
                    )
                };
                let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                match filter.operator.as_str() {
                    "~" | "**" | "!~" => {
                        if !has_present {
                            return Err(blank());
                        }
                        let value = filter.values.first().cloned().unwrap_or_default();
                        if filter.operator == "!~" {
                            applied.push(UserListFilter::AnyNameNotContains(value));
                        } else {
                            applied.push(UserListFilter::AnyNameContains(value));
                        }
                    }
                    _ => return Err(invalid_op()),
                }
                normalized.retain(|(key, _, _)| key != "anyNameAttribute");
                normalized.push(("anyNameAttribute".into(), filter.operator, filter.values));
            }
            "member" | "membership" => {
                let blank = || ApiError::invalid_query("Filters Member of project can't be blank.");
                let not_integer =
                    || ApiError::invalid_query("Filters Member of project is not an integer.");
                let blank_and_not_integer = || {
                    ApiError::invalid_query(
                        "Filters Member of project can't be blank. and is not an integer.",
                    )
                };
                let invalid_op = || {
                    ApiError::invalid_query(
                        "Filters Member of project is not set to one of the allowed values.",
                    )
                };
                match filter.operator.as_str() {
                    "*" => applied.push(UserListFilter::MemberAny),
                    "!*" => applied.push(UserListFilter::MemberNone),
                    "=" | "!" => {
                        if filter.values.is_empty() {
                            return Err(blank());
                        }
                        let has_present =
                            filter.values.iter().any(|value| !value.trim().is_empty());
                        if !has_present {
                            return Err(blank_and_not_integer());
                        }
                        let mut ids = Vec::with_capacity(filter.values.len());
                        for value in &filter.values {
                            let id = value.trim().parse::<i64>().map_err(|_| not_integer())?;
                            ids.push(id);
                        }
                        if filter.operator == "=" {
                            applied.push(UserListFilter::MemberIn(ids));
                        } else {
                            applied.push(UserListFilter::MemberNotIn(ids));
                        }
                    }
                    _ => return Err(invalid_op()),
                }
                normalized.retain(|(key, _, _)| key != "membership");
                normalized.push(("membership".into(), filter.operator, filter.values));
            }
            "group" => {
                let blank = || ApiError::invalid_query("Filters Group can't be blank.");
                let invalid_values =
                    || ApiError::invalid_query("Filters Group filter has invalid values.");
                let invalid_op = || {
                    ApiError::invalid_query(
                        "Filters Group is not set to one of the allowed values.",
                    )
                };
                match filter.operator.as_str() {
                    "*" => applied.push(UserListFilter::GroupAny),
                    "!*" => applied.push(UserListFilter::GroupNone),
                    "=" | "!" => {
                        if filter.values.is_empty() {
                            return Err(blank());
                        }
                        let present: Vec<&str> = filter
                            .values
                            .iter()
                            .map(|value| value.trim())
                            .filter(|value| !value.is_empty())
                            .collect();
                        if present.is_empty() {
                            return Err(blank());
                        }
                        let mut seen: Vec<&str> = Vec::new();
                        let mut ids = Vec::with_capacity(present.len());
                        for raw in present {
                            if seen.contains(&raw) {
                                return Err(invalid_values());
                            }
                            seen.push(raw);
                            if raw == "-1" {
                                ids.push(-1);
                                continue;
                            }
                            let id = raw.parse::<i64>().map_err(|_| invalid_values())?;
                            if !allowed_group_ids.contains(&id) {
                                return Err(invalid_values());
                            }
                            ids.push(id);
                        }
                        if filter.operator == "=" {
                            applied.push(UserListFilter::GroupIn(ids));
                        } else {
                            applied.push(UserListFilter::GroupNotIn(ids));
                        }
                    }
                    _ => return Err(invalid_op()),
                }
                normalized.retain(|(key, _, _)| key != "group");
                normalized.push(("group".into(), filter.operator, filter.values));
            }
            "blocked" => {
                let blank = || ApiError::invalid_query("Filters Blocked can't be blank.");
                let invalid_values =
                    || ApiError::invalid_query("Filters Blocked filter has invalid values.");
                let invalid_op = || {
                    ApiError::invalid_query(
                        "Filters Blocked is not set to one of the allowed values.",
                    )
                };
                match filter.operator.as_str() {
                    "=" | "!" => {
                        if filter.values.is_empty() {
                            return Err(blank());
                        }
                        let present: Vec<&str> = filter
                            .values
                            .iter()
                            .map(|value| value.as_str().trim())
                            .filter(|value| !value.is_empty())
                            .collect();
                        if present.is_empty() {
                            return Err(blank());
                        }
                        if present.len() > 1 || present.iter().any(|value| *value != "blocked") {
                            return Err(invalid_values());
                        }
                        applied.push(UserListFilter::BlockedEquals(filter.operator == "="));
                    }
                    _ => return Err(invalid_op()),
                }
                normalized.retain(|(key, _, _)| key != "blocked");
                normalized.push(("blocked".into(), filter.operator, filter.values));
            }
            "consented_at" => {
                let invalid_op = || {
                    ApiError::invalid_query(
                        "Filters Consented at is not set to one of the allowed values.",
                    )
                };
                let blank = || ApiError::invalid_query("Filters Consented at can't be blank.");
                let invalid_date =
                    || ApiError::invalid_query("Filters Consented at is not a valid date time.");
                let validate_date = |value: &str| -> Result<String, ApiError> {
                    let trimmed = value.trim();
                    if trimmed.is_empty() {
                        return Err(blank());
                    }
                    if !is_iso_date(trimmed) {
                        return Err(invalid_date());
                    }
                    Ok(trimmed.to_string())
                };
                match filter.operator.as_str() {
                    "=d" => {
                        let value =
                            validate_date(filter.values.first().map(|v| v.as_str()).unwrap_or(""))?;
                        applied.push(UserListFilter::ConsentedAtFrom(value.clone()));
                        applied.push(UserListFilter::ConsentedAtTo(value, true));
                    }
                    ">d" => {
                        let value =
                            validate_date(filter.values.first().map(|v| v.as_str()).unwrap_or(""))?;
                        applied.push(UserListFilter::ConsentedAtFrom(value));
                    }
                    "<d" => {
                        let value =
                            validate_date(filter.values.first().map(|v| v.as_str()).unwrap_or(""))?;
                        applied.push(UserListFilter::ConsentedAtTo(value, false));
                    }
                    "<>d" => {
                        let from_raw = filter.values.first().map(|v| v.trim()).unwrap_or("");
                        let to_raw = filter.values.get(1).map(|v| v.trim()).unwrap_or("");
                        if from_raw.is_empty() && to_raw.is_empty() {
                            return Err(blank());
                        }
                        if !from_raw.is_empty() {
                            if !is_iso_date(from_raw) {
                                return Err(invalid_date());
                            }
                            applied.push(UserListFilter::ConsentedAtFrom(from_raw.to_string()));
                        }
                        if !to_raw.is_empty() {
                            if !is_iso_date(to_raw) {
                                return Err(invalid_date());
                            }
                            applied.push(UserListFilter::ConsentedAtTo(to_raw.to_string(), false));
                        }
                    }
                    _ => return Err(invalid_op()),
                }
                normalized.retain(|(key, _, _)| key != "consentedAt");
                normalized.push(("consentedAt".into(), filter.operator, filter.values));
            }
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Filters {} filter does not exist.",
                    humanize_phrase(&filter.key)
                )))
            }
        }
    }
    Ok((applied, normalized_filters_json(&normalized)))
}

fn format_iso_duration_hours(hours: f64) -> String {
    let total_minutes = (hours * 60.0).round() as i64;
    let whole_hours = total_minutes / 60;
    let minutes = total_minutes % 60;
    let mut out = String::from("PT");
    if whole_hours != 0 {
        out.push_str(&format!("{whole_hours}H"));
    }
    if minutes != 0 {
        out.push_str(&format!("{minutes}M"));
    }
    if whole_hours == 0 && minutes == 0 {
        out.push_str("0S");
    }
    out
}

fn query_filter_instance_operator_title(operator: &str) -> &'static str {
    match operator {
        "=" => "is (OR)",
        "!" => "is not",
        "o" => "open (to-do + in progress)",
        "ow" => "open (to-do + in progress)",
        _ => "",
    }
}

fn collection_column_ar_name(raw: &str) -> String {
    let replaced: Vec<char> = raw
        .chars()
        .map(|ch| if ch == '-' { '_' } else { ch })
        .collect();
    let mut separated = String::with_capacity(replaced.len() + 4);
    for (index, &ch) in replaced.iter().enumerate() {
        if index > 0 {
            let prev = replaced[index - 1];
            let next = replaced.get(index + 1).copied();
            let acronym_boundary = prev.is_ascii_uppercase()
                && ch.is_ascii_uppercase()
                && next.is_some_and(|value| value.is_ascii_lowercase());
            let camel_boundary =
                (prev.is_ascii_lowercase() || prev.is_ascii_digit()) && ch.is_ascii_uppercase();
            if acronym_boundary || camel_boundary {
                separated.push('_');
            }
        }
        separated.push(ch);
    }
    let lowered = separated.to_ascii_lowercase();
    let lowered_chars: Vec<char> = lowered.chars().collect();
    let mut out = String::with_capacity(lowered.len() + 2);
    for (index, &ch) in lowered_chars.iter().enumerate() {
        if index > 0 && ch.is_ascii_digit() && lowered_chars[index - 1].is_ascii_lowercase() {
            out.push('_');
        }
        out.push(ch);
    }
    out
}

fn collection_column_canonical_from_ar(ar: &str, relation_type_ids: &[i64]) -> Option<String> {
    if let Some(rest) = ar.strip_prefix("relations_to_type_") {
        let type_id = rest.parse::<i64>().ok()?;
        if relation_type_ids.contains(&type_id) {
            return Some(format!("relationsToType{type_id}"));
        }
        return None;
    }
    let special = match ar {
        "assigned_to" => Some("assignee"),
        "estimated_hours" => Some("estimatedTime"),
        "remaining_hours" => Some("remainingTime"),
        "spent_hours" => Some("spentTime"),
        "done_ratio" => Some("percentageDone"),
        "created_on" => Some("createdAt"),
        "updated_on" => Some("updatedAt"),
        _ => None,
    };
    if let Some(canonical) = special {
        return Some(canonical.to_string());
    }
    const NON_COLUMN_SELECTS: &[&str] = &[
        "manualSorting",
        "typeahead",
        "exactMatch",
        "semanticSimilarity",
    ];
    for &(column_id, _) in query_metadata_data::QUERY_PROPERTY_COLUMNS {
        if NON_COLUMN_SELECTS.contains(&column_id) {
            continue;
        }
        if collection_column_ar_name(column_id) == ar {
            return Some(column_id.to_string());
        }
    }
    for &(column_id, _, _) in query_metadata_data::QUERY_RELATION_OF_TYPE_COLUMNS {
        if collection_column_ar_name(column_id) == ar {
            return Some(column_id.to_string());
        }
    }
    for &(column_id, _) in query_metadata_data::QUERY_RELATION_CHILD_COLUMNS {
        if collection_column_ar_name(column_id) == ar {
            return Some(column_id.to_string());
        }
    }
    None
}

fn collapse_custom_field_ar_name(ar_name: &str) -> String {
    if let Some(rest) = ar_name.strip_prefix("custom_field_") {
        if !rest.is_empty() && rest.chars().all(|character| character.is_ascii_digit()) {
            return format!("cf_{rest}");
        }
    }
    ar_name.to_string()
}

fn ruby_capitalize(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => format!(
            "{}{}",
            first.to_ascii_uppercase(),
            chars.as_str().to_ascii_lowercase()
        ),
        None => String::new(),
    }
}

fn query_group_by_key(raw: &str) -> Option<(&'static str, &'static str, &'static str)> {
    match raw {
        "status" | "status_id" => Some(("status", "status", "Status")),
        "assignee" | "assignedTo" | "assigned_to" | "assigned_to_id" => {
            Some(("assigned_to", "assignee", "Assignee"))
        }
        "priority" | "priority_id" => Some(("priority", "priority", "Priority")),
        "type" | "type_id" => Some(("type", "type", "Type")),
        "project" | "project_id" => Some(("project", "project", "Project")),
        "author" | "author_id" => Some(("author", "author", "Author")),
        "responsible" | "responsible_id" => Some(("responsible", "responsible", "Accountable")),
        "category" | "category_id" => Some(("category", "category", "Category")),
        "targetVersions" | "target_versions" => {
            Some(("target_versions", "targetVersions", "Target versions"))
        }
        "observedInVersions" | "observed_in_versions" => Some((
            "observed_in_versions",
            "observedInVersions",
            "Observed in versions",
        )),
        "percentageDone" | "done_ratio" | "doneRatio" => {
            Some(("done_ratio", "percentageDone", "% Complete"))
        }
        "labels" => Some(("labels", "labels", "Labels")),
        _ => None,
    }
}

fn query_column_from_ar(name: &str) -> Option<(&'static str, &'static str)> {
    match name {
        "id" => Some(("id", "ID")),
        "type" => Some(("type", "Type")),
        "subject" => Some(("subject", "Subject")),
        "status" => Some(("status", "Status")),
        "assigned_to" => Some(("assignee", "Assignee")),
        "priority" => Some(("priority", "Priority")),
        "start_date" => Some(("startDate", "Start date")),
        "due_date" => Some(("dueDate", "Finish date")),
        "duration" => Some(("duration", "Duration")),
        "story_points" => Some(("storyPoints", "Story Points")),
        "sprint" => Some(("sprint", "Sprint")),
        "position" => Some(("position", "Position")),
        "done_ratio" => Some(("percentageDone", "% Complete")),
        "manual_sorting" => Some(("manualSorting", "Manual sort order")),
        "project" => Some(("project", "Project")),
        "author" => Some(("author", "Author")),
        "responsible" => Some(("responsible", "Accountable")),
        "category" => Some(("category", "Category")),
        "target_versions" => Some(("targetVersions", "Target versions")),
        "observed_in_versions" => Some(("observedInVersions", "Observed in versions")),
        "labels" => Some(("labels", "Labels")),
        "created_at" => Some(("createdAt", "Created on")),
        "updated_at" => Some(("updatedAt", "Updated on")),
        "estimated_hours" => Some(("estimatedTime", "Work")),
        "remaining_hours" => Some(("remainingTime", "Remaining work")),
        _ => None,
    }
}

fn query_metadata_for_v3_column(column_id: &str) -> QueryMetadataItemView {
    let (id, name) = match column_id {
        "id" => ("id", "ID"),
        "subject" => ("subject", "Subject"),
        "type" => ("type", "Type"),
        "status" => ("status", "Status"),
        "assignee" => ("assignee", "Assignee"),
        "priority" => ("priority", "Priority"),
        "project" => ("project", "Project"),
        "startDate" => ("startDate", "Start date"),
        "dueDate" => ("dueDate", "Finish date"),
        "duration" => ("duration", "Duration"),
        "storyPoints" => ("storyPoints", "Story Points"),
        "sprint" => ("sprint", "Sprint"),
        "position" => ("position", "Position"),
        "percentageDone" => ("percentageDone", "% Complete"),
        "manualSorting" => ("manualSorting", "Manual sort order"),
        "author" => ("author", "Author"),
        "responsible" => ("responsible", "Accountable"),
        "category" => ("category", "Category"),
        "targetVersions" => ("targetVersions", "Target versions"),
        "observedInVersions" => ("observedInVersions", "Observed in versions"),
        "labels" => ("labels", "Labels"),
        "createdAt" => ("createdAt", "Created on"),
        "updatedAt" => ("updatedAt", "Updated on"),
        "estimatedTime" => ("estimatedTime", "Work"),
        "remainingTime" => ("remainingTime", "Remaining work"),
        other => (other, other),
    };
    QueryMetadataItemView {
        id: id.to_string(),
        name: name.to_string(),
    }
}

fn query_metadata_for_group_by(group_id: &str) -> QueryMetadataItemView {
    let (id, name) = match group_id {
        "status" => ("status", "Status"),
        "assigned_to" | "assignee" => ("assignee", "Assignee"),
        "priority" => ("priority", "Priority"),
        "type" => ("type", "Type"),
        "project" => ("project", "Project"),
        "author" => ("author", "Author"),
        "responsible" => ("responsible", "Accountable"),
        "category" => ("category", "Category"),
        "target_versions" => ("targetVersions", "Target versions"),
        "observed_in_versions" => ("observedInVersions", "Observed in versions"),
        "done_ratio" => ("percentageDone", "% Complete"),
        "labels" => ("labels", "Labels"),
        other => (other, other),
    };
    QueryMetadataItemView {
        id: id.to_string(),
        name: name.to_string(),
    }
}

fn yaml_scalar(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() >= 2 {
        let bytes = trimmed.as_bytes();
        if (bytes[0] == b'"' && bytes[trimmed.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[trimmed.len() - 1] == b'\'')
        {
            return trimmed[1..trimmed.len() - 1].to_string();
        }
    }
    trimmed.to_string()
}

fn parse_query_list_yaml(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("- ") {
            let value = yaml_scalar(rest);
            if !value.is_empty() && value != "---" {
                out.push(value);
            }
        }
    }
    out
}

fn parse_query_sort_yaml(raw: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed == "---" || trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("- - ") {
            out.push((yaml_scalar(rest), String::new()));
        } else if let Some(rest) = trimmed.strip_prefix("- ") {
            if let Some(last) = out.last_mut() {
                if last.1.is_empty() {
                    last.1 = yaml_scalar(rest);
                }
            }
        }
    }
    out.into_iter()
        .filter(|(column, direction)| !column.is_empty() && !direction.is_empty())
        .collect()
}

fn parse_query_filter_yaml(raw: &str) -> Vec<(String, String, Vec<String>)> {
    let mut out = Vec::new();
    let mut key: Option<String> = None;
    let mut operator = String::new();
    let mut values: Vec<String> = Vec::new();
    let mut in_values = false;
    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "---" {
            continue;
        }
        if !line.starts_with(' ') && trimmed.ends_with(':') {
            if let Some(previous) = key.take() {
                out.push((
                    previous,
                    std::mem::take(&mut operator),
                    std::mem::take(&mut values),
                ));
            }
            key = Some(trimmed.trim_end_matches(':').to_string());
            in_values = false;
        } else if key.is_some() {
            if let Some(rest) = trimmed.strip_prefix(":operator:") {
                operator = yaml_scalar(rest);
                in_values = false;
            } else if let Some(rest) = trimmed.strip_prefix(":values:") {
                let rest = rest.trim();
                if rest.starts_with('[') {
                    values.clear();
                }
                in_values = true;
            } else if in_values {
                if let Some(rest) = trimmed.strip_prefix("- ") {
                    values.push(yaml_scalar(rest));
                }
            }
        }
    }
    if let Some(previous) = key {
        out.push((previous, operator, values));
    }
    out
}

fn query_json_gem_parse_error(raw: &str, error: &serde_json::Error) -> String {
    let trimmed = raw.trim_start();
    if let Some(first) = trimmed.chars().next() {
        if first.is_ascii_alphabetic() {
            let token: String = trimmed
                .chars()
                .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
                .collect();
            if !matches!(token.as_str(), "true" | "false" | "null") {
                let prefix_len = raw.len() - trimmed.len();
                let prefix = &raw[..prefix_len];
                let line = prefix.matches('\n').count() + 1;
                let column = prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
                return format!("unexpected character: '{token}' at line {line} column {column}");
            }
        }
    }
    error.to_string()
}

fn query_v3_column_to_ar(name: &str) -> Option<&'static str> {
    match name {
        "id" => Some("id"),
        "type" => Some("type"),
        "subject" => Some("subject"),
        "status" | "status_id" => Some("status"),
        "assignee" | "assignedTo" | "assigned_to" | "assigned_to_id" => Some("assigned_to"),
        "priority" => Some("priority"),
        "project" => Some("project"),
        "responsible" | "responsible_id" => Some("responsible"),
        "category" => Some("category"),
        "startDate" | "start_date" => Some("start_date"),
        "dueDate" | "due_date" => Some("due_date"),
        "duration" => Some("duration"),
        "storyPoints" | "story_points" => Some("story_points"),
        "sprint" => Some("sprint"),
        "position" => Some("position"),
        "percentageDone" | "doneRatio" | "done_ratio" => Some("done_ratio"),
        "manualSorting" | "manualSort" | "manual_sorting" | "manual_sort" => Some("manual_sorting"),
        "author" | "author_id" => Some("author"),
        "targetVersions" | "target_versions" => Some("target_versions"),
        "observedInVersions" | "observed_in_versions" => Some("observed_in_versions"),
        "labels" => Some("labels"),
        "createdAt" | "created_at" => Some("created_at"),
        "updatedAt" | "updated_at" => Some("updated_at"),
        "estimatedTime" | "estimated_time" | "estimatedHours" | "estimated_hours" => {
            Some("estimated_hours")
        }
        "remainingTime" | "remaining_time" | "remainingHours" | "remaining_hours" => {
            Some("remaining_hours")
        }
        _ => None,
    }
}

fn query_v3_filter_key_to_ar(key: &str) -> Option<&'static str> {
    match key {
        "status" | "status_id" => Some("status_id"),
        "type" | "type_id" => Some("type_id"),
        "assignee" | "assigned_to" | "assigned_to_id" => Some("assigned_to_id"),
        "targetVersion" | "version" | "target_version_id" | "version_id" => {
            Some("target_version_id")
        }
        "parent" | "parent_id" => Some("parent"),
        "manualSort" | "manual_sort" => Some("manual_sort"),
        _ => None,
    }
}

fn serialize_query_filters_yaml(entries: &[(String, String, Vec<String>)]) -> String {
    let mut out = String::from("---\n");
    for (key, operator, values) in entries {
        out.push_str(&format!("{key}:\n  :operator: \"{operator}\"\n"));
        if values.is_empty() {
            out.push_str("  :values: []\n");
        } else {
            out.push_str("  :values:\n");
            for value in values {
                out.push_str(&format!("  - '{value}'\n"));
            }
        }
    }
    out
}

fn serialize_query_sort_yaml(pairs: &[(String, String)]) -> String {
    let mut out = String::from("---\n");
    for (column, direction) in pairs {
        out.push_str(&format!("- - {column}\n  - {direction}\n"));
    }
    out
}

fn serialize_query_list_yaml(values: &[String]) -> String {
    let mut out = String::from("---\n");
    for value in values {
        out.push_str(&format!("- :{value}\n"));
    }
    out
}

fn parse_grape_boolean_param(raw: Option<&str>) -> Result<Option<bool>, ApiError> {
    let Some(value) = raw else {
        return Ok(None);
    };
    match value.trim().to_ascii_lowercase().as_str() {
        "" => Ok(None),
        "true" | "1" | "yes" => Ok(Some(true)),
        "false" | "0" | "no" => Ok(Some(false)),
        _ => Err(ApiError::bad_request(
            "Bad request: valid_subset is invalid",
        )),
    }
}

fn apply_query_detail_params(
    record: &mut QueryRecord,
    params: &QueryDetailParams,
    has_backlogs: bool,
) -> Result<bool, ApiError> {
    let valid_subset = parse_grape_boolean_param(params.valid_subset.as_deref())? == Some(true);
    let mut omit_results_highlighted = false;
    if let Some(raw) = params.filters.as_deref() {
        let parsed: serde_json::Value = serde_json::from_str(raw)
            .map_err(|error| ApiError::invalid_query(query_json_gem_parse_error(raw, &error)))?;
        let entries = parsed
            .as_array()
            .ok_or_else(|| ApiError::invalid_query("Filter must be a JSON object, got String"))?;
        let mut filter_entries: Vec<(String, String, Vec<String>)> = Vec::new();
        for entry in entries {
            let object = entry
                .as_object()
                .ok_or_else(|| ApiError::invalid_query("Filter must be a JSON object."))?;
            let Some((key, spec)) = object.iter().next() else {
                return Err(ApiError::invalid_query("Filter must be a JSON object."));
            };
            let spec_object = spec
                .as_object()
                .ok_or_else(|| ApiError::invalid_query("Filter must be a JSON object."))?;
            let operator = spec_object
                .get("operator")
                .and_then(|value| value.as_str())
                .unwrap_or_default()
                .to_string();
            let values: Vec<String> = match spec_object.get("values") {
                Some(serde_json::Value::Array(items)) => items
                    .iter()
                    .filter_map(|item| match item {
                        serde_json::Value::String(value) => Some(value.clone()),
                        serde_json::Value::Number(value) => Some(value.to_string()),
                        serde_json::Value::Bool(value) => Some(value.to_string()),
                        _ => None,
                    })
                    .collect(),
                Some(serde_json::Value::String(value)) => vec![value.clone()],
                Some(serde_json::Value::Number(value)) => vec![value.to_string()],
                Some(serde_json::Value::Bool(value)) => vec![value.to_string()],
                _ => Vec::new(),
            };
            let Some(ar_key) = query_v3_filter_key_to_ar(key) else {
                if valid_subset {
                    continue;
                }
                return Err(ApiError::invalid_query(format!(
                    "{} filter does not exist.",
                    humanize_phrase(key)
                )));
            };
            filter_entries.push((ar_key.to_string(), operator, values));
        }
        record.filters = serialize_query_filters_yaml(&filter_entries);
    }
    if let Some(raw) = params.sort_by.as_deref() {
        let parsed: serde_json::Value = serde_json::from_str(raw)
            .map_err(|error| ApiError::invalid_query(query_json_gem_parse_error(raw, &error)))?;
        let entries = parsed
            .as_array()
            .ok_or_else(|| ApiError::invalid_query("Sort by must be a JSON array."))?;
        let mut pairs: Vec<(String, String)> = Vec::new();
        for entry in entries {
            let (raw_column, raw_direction) = match entry {
                serde_json::Value::Array(items) => {
                    let column = items
                        .first()
                        .and_then(|value| value.as_str())
                        .unwrap_or_default()
                        .to_string();
                    let direction = items
                        .get(1)
                        .and_then(|value| value.as_str())
                        .unwrap_or("asc")
                        .to_ascii_lowercase();
                    (column, direction)
                }
                serde_json::Value::String(text) => {
                    let (column, direction) = match text.split_once(':') {
                        Some((column, direction)) => (column, direction),
                        None => (text.as_str(), "asc"),
                    };
                    (column.to_string(), direction.to_ascii_lowercase())
                }
                _ => continue,
            };
            let Some(ar) = query_v3_column_to_ar(&raw_column) else {
                if valid_subset {
                    continue;
                }
                return Err(ApiError::invalid_query(format!(
                    "Can't sort by column: {raw_column}"
                )));
            };
            if matches!(ar, "sprint" | "position" | "story_points") && !has_backlogs {
                if valid_subset {
                    continue;
                }
                return Err(ApiError::invalid_query(format!(
                    "Can't sort by column: {ar}"
                )));
            }
            pairs.push((ar.to_string(), raw_direction));
        }
        record.sort_criteria = serialize_query_sort_yaml(&pairs);
    }
    if let Some(columns) = params.columns.as_deref() {
        let mut ar_columns: Vec<String> = Vec::new();
        for raw in columns {
            let value = raw.trim();
            if value.is_empty() {
                continue;
            }
            let Some(ar) = query_v3_column_to_ar(value) else {
                if valid_subset {
                    continue;
                }
                return Err(ApiError::invalid_query(format!(
                    "Invalid query column: {value}"
                )));
            };
            if !ar_columns.iter().any(|existing| existing == ar) {
                ar_columns.push(ar.to_string());
            }
        }
        record.column_names = serialize_query_list_yaml(&ar_columns);
    }
    if let Some(highlighted) = params.highlighted_attributes.as_deref() {
        let mut ar_attrs: Vec<String> = Vec::new();
        let mut invalid: Vec<String> = Vec::new();
        for raw in highlighted {
            let attr = raw.rsplit('/').next().unwrap_or(raw).trim();
            if attr.is_empty() {
                continue;
            }
            match query_v3_column_to_ar(attr) {
                Some("status") | Some("priority") | Some("due_date") => {
                    let ar = query_v3_column_to_ar(attr).unwrap_or(attr);
                    if !ar_attrs.iter().any(|existing| existing == ar) {
                        ar_attrs.push(ar.to_string());
                    }
                }
                Some(other) => {
                    if !valid_subset {
                        invalid.push(ruby_capitalize(other));
                    }
                }
                None => {
                    if !valid_subset {
                        invalid.push(ruby_capitalize(attr));
                    }
                }
            }
        }
        if !invalid.is_empty() {
            return Err(ApiError::invalid_query(format!(
                "Highlighted attributes Attribute(s) not highlightable: {}",
                invalid.join(", ")
            )));
        }
        if valid_subset && ar_attrs.is_empty() {
            omit_results_highlighted = true;
        }
        record.highlighted_attributes = Some(serialize_query_list_yaml(&ar_attrs));
    }
    let apply_bool = |value: &Option<String>, target: &mut bool| {
        if let Some(raw) = value.as_deref() {
            if raw == "true" {
                *target = true;
            } else if raw == "false" {
                *target = false;
            }
        }
    };
    apply_bool(&params.show_sums, &mut record.display_sums);
    apply_bool(&params.show_hierarchies, &mut record.show_hierarchies);
    apply_bool(&params.include_subprojects, &mut record.include_subprojects);
    apply_bool(&params.timeline_visible, &mut record.timeline_visible);
    if let Some(mode) = params.highlighting_mode.as_deref() {
        if !mode.trim().is_empty() {
            record.highlighting_mode = Some(mode.to_string());
        }
    }
    if let Some(zoom) = params.timeline_zoom_level.as_deref() {
        let trimmed = zoom.trim();
        if !trimmed.is_empty() {
            record.timeline_zoom_level = match trimmed {
                "days" => Some(0),
                "weeks" => Some(1),
                "months" => Some(2),
                "quarters" => Some(3),
                "years" => Some(4),
                "auto" => None,
                _ => return Err(ApiError::internal()),
            };
        }
    }
    if let Some(raw) = params.timeline_labels.as_deref() {
        record.timeline_labels = Some(parse_query_timeline_labels(raw)?);
    }
    if let Some(raw) = params.timestamps.as_deref() {
        let values = parse_query_timestamps(raw)?;
        record.timestamps = Some(serialize_query_timestamps_yaml(&values));
    }
    if let Some(raw_group) = params.group_by.as_deref() {
        let trimmed = raw_group.trim();
        if trimmed.is_empty() {
            record.group_by = None;
            if params.show_hierarchies.is_none() {
                record.show_hierarchies = false;
            }
        } else if let Some((internal, _, _)) = query_group_by_key(trimmed) {
            record.group_by = Some(internal.to_string());
            if params.show_hierarchies.is_none() {
                record.show_hierarchies = false;
            }
        } else if valid_subset {
            record.group_by = None;
            if params.show_hierarchies.is_none() {
                record.show_hierarchies = false;
            }
        } else {
            return Err(ApiError::invalid_query(format!(
                "Can't group by: {trimmed}"
            )));
        }
    }
    if let Some(internal) = record
        .group_by
        .as_deref()
        .and_then(|value| query_group_by_key(value).map(|(internal, _, _)| internal))
    {
        if params.group_by.is_some() && params.show_hierarchies.is_some() && record.show_hierarchies
        {
            return Err(ApiError::invalid_query(format!(
                "Display mode is mutually exclusive with group by '{internal}'. You cannot activate both."
            )));
        }
    }
    Ok(omit_results_highlighted)
}

fn json_line_column_at(raw: &str, byte_index: usize) -> (usize, usize) {
    let prefix = &raw[..byte_index.min(raw.len())];
    let line = prefix.matches('\n').count() + 1;
    let column = prefix.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (line, column)
}

fn byte_index_for_line_column(raw: &str, line: usize, column: usize) -> Option<usize> {
    if line == 0 || column == 0 {
        return None;
    }
    let mut line_start = 0usize;
    let mut current_line = 1usize;
    for (index, ch) in raw.char_indices() {
        if current_line == line {
            break;
        }
        if ch == '\n' {
            current_line += 1;
            line_start = index + 1;
        }
    }
    if current_line != line {
        return None;
    }
    raw[line_start..]
        .char_indices()
        .nth(column - 1)
        .map(|(offset, _)| line_start + offset)
}

fn find_trailing_comma_close(raw: &str) -> Option<(usize, char)> {
    let bytes = raw.as_bytes();
    let mut index = 0usize;
    let mut in_string = false;
    let mut escaped = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if in_string {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
            index += 1;
            continue;
        }
        if byte == b'"' {
            in_string = true;
            index += 1;
            continue;
        }
        if byte == b',' {
            let mut next = index + 1;
            while next < bytes.len() && bytes[next].is_ascii_whitespace() {
                next += 1;
            }
            if next < bytes.len() && (bytes[next] == b'}' || bytes[next] == b']') {
                return Some((next, bytes[next] as char));
            }
        }
        index += 1;
    }
    None
}

fn ruby_json_timeline_labels_parse_error(raw: &str, error: &serde_json::Error) -> String {
    let trimmed_start = raw.trim_start();
    let leading = raw.len() - trimmed_start.len();
    if trimmed_start.is_empty() {
        let (line, column) = json_line_column_at(raw, raw.len());
        return format!("unexpected end of input at line {line} column {column}");
    }
    if trimmed_start == "{" {
        let (line, column) = json_line_column_at(raw, raw.len());
        return format!("expected object key, got EOF at line {line} column {column}");
    }
    let first = trimmed_start.chars().next().unwrap_or('\0');
    if first.is_ascii_alphabetic() {
        let token: String = trimmed_start
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
            .collect();
        for literal in ["true", "false", "null"] {
            if token.starts_with(literal) && token.len() > literal.len() {
                let extra = &trimmed_start[literal.len()..];
                let (line, column) = json_line_column_at(raw, leading + literal.len());
                return format!(
                    "unexpected token at end of stream '{extra}' at line {line} column {column}"
                );
            }
        }
        let (line, column) = json_line_column_at(raw, leading);
        if matches!(first, 't' | 'f' | 'n' | 'N' | 'I') {
            return format!("unexpected token '{token}' at line {line} column {column}");
        }
        return format!("unexpected character: '{token}' at line {line} column {column}");
    }
    if let Some((close_index, close_char)) = find_trailing_comma_close(raw) {
        let (line, column) = json_line_column_at(raw, close_index);
        if close_char == '}' {
            return format!(
                "expected object key, got: '{close_char}' at line {line} column {column}"
            );
        }
        return format!("unexpected character: '{close_char}' at line {line} column {column}");
    }
    if let Some(after_brace) = trimmed_start.strip_prefix('{') {
        let rest = after_brace.trim_start();
        if !rest.is_empty() && !rest.starts_with('"') && !rest.starts_with('}') {
            let index = raw.len() - rest.len();
            let (line, column) = json_line_column_at(raw, index);
            let rest = rest.trim_end_matches('\n').trim_end_matches('\r');
            return format!("expected object key, got '{rest}' at line {line} column {column}");
        }
    }
    let serde_message = error.to_string();
    if serde_message.starts_with("expected value") || serde_message.starts_with("expected ident") {
        if let Some(index) = byte_index_for_line_column(raw, error.line(), error.column()) {
            if let Some(ch) = raw[index..].chars().next() {
                if matches!(ch, '}' | ']' | ',' | ':') {
                    let (line, column) = json_line_column_at(raw, index);
                    return format!("unexpected character: '{ch}' at line {line} column {column}");
                }
            }
        }
    }
    query_json_gem_parse_error(raw, error)
}

fn split_json_object_members(raw: &str) -> Option<Vec<(String, String)>> {
    let trimmed = raw.trim();
    if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
        return None;
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    let bytes = inner.as_bytes();
    let mut index = 0usize;
    let mut members: Vec<(String, String)> = Vec::new();
    while index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() {
            break;
        }
        if bytes[index] == b',' {
            index += 1;
            continue;
        }
        if bytes[index] != b'"' {
            return None;
        }
        let key_start = index;
        index += 1;
        while index < bytes.len() {
            if bytes[index] == b'\\' {
                index += 2;
                continue;
            }
            if bytes[index] == b'"' {
                index += 1;
                break;
            }
            index += 1;
        }
        if index > bytes.len() {
            return None;
        }
        let key_raw = &inner[key_start..index];
        let key: String = serde_json::from_str(key_raw).ok()?;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if index >= bytes.len() || bytes[index] != b':' {
            return None;
        }
        index += 1;
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        let value_start = index;
        let mut depth = 0i32;
        let mut in_string = false;
        let mut escaped = false;
        while index < bytes.len() {
            let byte = bytes[index];
            if in_string {
                if escaped {
                    escaped = false;
                } else if byte == b'\\' {
                    escaped = true;
                } else if byte == b'"' {
                    in_string = false;
                }
                index += 1;
                continue;
            }
            match byte {
                b'"' => {
                    in_string = true;
                    index += 1;
                }
                b'{' | b'[' => {
                    depth += 1;
                    index += 1;
                }
                b'}' | b']' => {
                    depth -= 1;
                    index += 1;
                }
                b',' if depth == 0 => break,
                _ => index += 1,
            }
        }
        let value_raw = &inner[value_start..index];
        let value: serde_json::Value = serde_json::from_str(value_raw).ok()?;
        members.push((key, serde_json::to_string(&value).ok()?));
        if index < bytes.len() && bytes[index] == b',' {
            index += 1;
        }
    }
    Some(members)
}

fn parse_query_timeline_labels(raw: &str) -> Result<String, ApiError> {
    let parsed: serde_json::Value = serde_json::from_str(raw).map_err(|error| {
        ApiError::invalid_query(ruby_json_timeline_labels_parse_error(raw, &error))
    })?;
    match &parsed {
        serde_json::Value::Null => return Ok("{}".to_string()),
        serde_json::Value::String(value) if value.trim().is_empty() => return Ok("{}".to_string()),
        serde_json::Value::Array(items) if items.is_empty() => return Ok("{}".to_string()),
        serde_json::Value::Object(map) if map.is_empty() => return Ok("{}".to_string()),
        serde_json::Value::Object(_) => {}
        _ => return Err(ApiError::internal()),
    }
    let ordered = split_json_object_members(raw)
        .ok_or_else(|| ApiError::invalid_query("Timeline labels is invalid."))?;
    let mut unique: Vec<(String, String)> = Vec::new();
    for (key, value) in ordered {
        if let Some(existing) = unique.iter_mut().find(|(existing, _)| existing == &key) {
            existing.1 = value;
        } else {
            unique.push((key, value));
        }
    }
    let mut keys: Vec<&str> = unique.iter().map(|(key, _)| key.as_str()).collect();
    keys.sort_unstable();
    if keys != ["farRight", "left", "right"] {
        return Err(ApiError::invalid_query("Timeline labels is invalid."));
    }
    let mut out = String::from("{");
    for (index, (key, value)) in unique.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&serde_json::to_string(key).unwrap_or_default());
        out.push(':');
        out.push_str(value);
    }
    out.push('}');
    Ok(out)
}

fn parse_query_timestamps(raw: &str) -> Result<Vec<String>, ApiError> {
    let mut out = Vec::new();
    for token in raw
        .split(',')
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        if token == "now" {
            out.push("PT0S".to_string());
            continue;
        }
        let body = token
            .strip_prefix('+')
            .or_else(|| token.strip_prefix('-'))
            .unwrap_or(token);
        let looks_like_duration = body.starts_with('P')
            && body.len() > 1
            && body[1..]
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '+'));
        if looks_like_duration {
            out.push(token.to_string());
        } else {
            return Err(ApiError::invalid_query(format!(
                "The string \"{token}\" cannot be parsed to a Timestamp."
            )));
        }
    }
    Ok(out)
}

fn serialize_query_timestamps_yaml(values: &[String]) -> String {
    if values.is_empty() {
        return String::new();
    }
    let mut out = String::from("---\n");
    for value in values {
        out.push_str(&format!("- {value}\n"));
    }
    out
}

fn query_filter_caption(id: &str) -> Option<&'static str> {
    query_metadata_data::QUERY_FILTERS
        .iter()
        .find(|(filter_id, _)| *filter_id == id)
        .map(|(_, name)| *name)
}

fn query_column_caption(id: &str) -> Option<&'static str> {
    query_metadata_data::QUERY_PROPERTY_COLUMNS
        .iter()
        .find(|(column_id, _)| *column_id == id)
        .map(|(_, name)| *name)
}

fn query_group_by_caption(id: &str) -> Option<&'static str> {
    query_metadata_data::QUERY_GROUP_BYS
        .iter()
        .find(|(group_by_id, _)| *group_by_id == id)
        .map(|(_, name)| *name)
}

fn query_operator_name(id: &str) -> Option<&'static str> {
    query_metadata_data::QUERY_OPERATORS
        .iter()
        .find(|(operator_id, _)| *operator_id == id)
        .map(|(_, name)| *name)
}

fn weekday_name(day: i64) -> &'static str {
    match day {
        1 => "Monday",
        2 => "Tuesday",
        3 => "Wednesday",
        4 => "Thursday",
        5 => "Friday",
        6 => "Saturday",
        7 => "Sunday",
        _ => "",
    }
}

fn is_valid_iso_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return false;
    }
    let year = value[0..4].parse::<i32>();
    let month = value[5..7].parse::<u32>();
    let day = value[8..10].parse::<u32>();
    let (Ok(year), Ok(month), Ok(day)) = (year, month, day) else {
        return false;
    };
    if !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => 0,
    };
    day <= max_day
}

fn precheck_project_query_syntax(
    filters_raw: Option<&str>,
    sort_raw: Option<&str>,
) -> Result<(), ApiError> {
    parse_filter_list(filters_raw)?;
    if let Some(raw) = sort_raw {
        parse_sort_pairs(raw)?;
    }
    Ok(())
}

fn parse_project_filters(
    raw: Option<&str>,
    actor_ids: &ProjectFilterActorIds,
) -> Result<(Vec<ProjectListFilter>, String), ApiError> {
    let parsed = parse_filter_list(raw)?;
    let mut applied: Vec<ProjectListFilter> = Vec::new();
    let mut normalized: Vec<(String, String, Vec<String>)> = Vec::new();
    for filter in parsed {
        let snake = camel_to_snake(&filter.key);
        match snake.as_str() {
            "active" => {
                if filter.operator != "=" && filter.operator != "!" {
                    return Err(ApiError::invalid_query(
                        "Filters Active is not set to one of the allowed values.",
                    ));
                }
                for value in &filter.values {
                    if value != "t" && value != "f" {
                        return Err(ApiError::invalid_query(
                            "Filters Active filter has invalid values.",
                        ));
                    }
                }
                let is_true = filter.values.iter().any(|value| value == "t");
                let result = if filter.operator == "=" {
                    is_true
                } else {
                    !is_true
                };
                applied.push(ProjectListFilter::ActiveEquals(result));
                normalized.retain(|(key, _, _)| key != "active");
                normalized.push(("active".into(), filter.operator, filter.values));
            }
            "name_and_identifier" => {
                let mapped = match filter.operator.as_str() {
                    "=" => ProjectListFilter::NameIdentifierEquals(filter.values.clone()),
                    "!" => ProjectListFilter::NameIdentifierNotEquals(filter.values.clone()),
                    "~" | "**" => ProjectListFilter::NameIdentifierContains(filter.values.clone()),
                    "!~" => ProjectListFilter::NameIdentifierNotContains(filter.values.clone()),
                    _ => {
                        return Err(ApiError::invalid_query(
                            "Filters Name or identifier is not set to one of the allowed values.",
                        ))
                    }
                };
                applied.push(mapped);
                normalized.retain(|(key, _, _)| key != "nameAndIdentifier");
                normalized.push(("nameAndIdentifier".into(), filter.operator, filter.values));
            }
            "public" | "templated" | "favorited" | "favored" => {
                let label = match snake.as_str() {
                    "public" => "Public",
                    "templated" => "Template project",
                    _ => "Favorite",
                };
                let mut errors: Vec<&str> = Vec::new();
                if filter.operator != "=" && filter.operator != "!" {
                    errors.push("is not set to one of the allowed values.");
                } else {
                    let present: Vec<&str> = filter
                        .values
                        .iter()
                        .map(|value| value.trim())
                        .filter(|value| !value.is_empty())
                        .collect();
                    if present.is_empty() {
                        errors.push("can't be blank.");
                    }
                    let mut unique_present: Vec<&str> = Vec::new();
                    for value in &present {
                        if !unique_present.contains(value) {
                            unique_present.push(value);
                        }
                    }
                    let values_valid = present.iter().all(|value| *value == "t" || *value == "f")
                        && unique_present.len() == present.len();
                    if !values_valid {
                        errors.push("filter has invalid values.");
                    }
                    if present.len() > 1 {
                        errors.push("only one value allowed");
                    }
                    if errors.is_empty() {
                        let filtering_for_true = (filter.operator == "=" && present == ["t"])
                            || (filter.operator == "!" && present == ["f"]);
                        match snake.as_str() {
                            "public" => {
                                applied.push(ProjectListFilter::PublicEquals(filtering_for_true))
                            }
                            "templated" => {
                                applied.push(ProjectListFilter::TemplatedEquals(filtering_for_true))
                            }
                            _ => {
                                applied.push(ProjectListFilter::FavoritedEquals(filtering_for_true))
                            }
                        }
                    }
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters {label} {}",
                        errors.join(" and ")
                    )));
                }
                let canonical = match snake.as_str() {
                    "public" => "public",
                    "templated" => "templated",
                    "favored" => "favored",
                    _ => "favorited",
                };
                normalized.retain(|(key, _, _)| key != canonical);
                normalized.push((canonical.into(), filter.operator, filter.values));
            }
            "name" => {
                let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                if !has_present {
                    return Err(ApiError::invalid_query("Filters Name can't be blank."));
                }
                let mapped = match filter.operator.as_str() {
                    "=" => ProjectListFilter::NameEquals(filter.values.clone()),
                    "!" => ProjectListFilter::NameNotEquals(filter.values.clone()),
                    "~" => ProjectListFilter::NameContains(
                        filter.values.first().cloned().unwrap_or_default(),
                    ),
                    "!~" => ProjectListFilter::NameNotContains(
                        filter.values.first().cloned().unwrap_or_default(),
                    ),
                    _ => {
                        return Err(ApiError::invalid_query(
                            "Filters Name is not set to one of the allowed values.",
                        ))
                    }
                };
                applied.push(mapped);
                normalized.retain(|(key, _, _)| key != "name");
                normalized.push(("name".into(), filter.operator, filter.values));
            }
            "id" => {
                let blank = || ApiError::invalid_query("Filters Project can't be blank.");
                let not_integer = || ApiError::invalid_query("Filters Project is not an integer.");
                let both = || {
                    ApiError::invalid_query(
                        "Filters Project can't be blank. and is not an integer.",
                    )
                };
                match filter.operator.as_str() {
                    "=" | "!" => {
                        if filter.values.is_empty() {
                            return Err(blank());
                        }
                        let has_present =
                            filter.values.iter().any(|value| !value.trim().is_empty());
                        if !has_present {
                            return Err(both());
                        }
                        let mut ids = Vec::with_capacity(filter.values.len());
                        for value in &filter.values {
                            let id = value.trim().parse::<i64>().map_err(|_| not_integer())?;
                            ids.push(id);
                        }
                        if filter.operator == "=" {
                            applied.push(ProjectListFilter::IdIn(ids));
                        } else {
                            applied.push(ProjectListFilter::IdNotIn(ids));
                        }
                    }
                    _ => {
                        return Err(ApiError::invalid_query(
                            "Filters Project is not set to one of the allowed values.",
                        ))
                    }
                }
                normalized.retain(|(key, _, _)| key != "id");
                normalized.push(("id".into(), filter.operator, filter.values));
            }
            "project_status_code" | "project_status" => {
                let blank = || ApiError::invalid_query("Filters Status can't be blank.");
                let invalid_values =
                    || ApiError::invalid_query("Filters Status filter has invalid values.");
                let invalid_op = || {
                    ApiError::invalid_query(
                        "Filters Status is not set to one of the allowed values.",
                    )
                };
                match filter.operator.as_str() {
                    "*" => applied.push(ProjectListFilter::ProjectStatusAny),
                    "!*" => applied.push(ProjectListFilter::ProjectStatusNone),
                    "=" | "!" => {
                        if filter.values.is_empty() {
                            return Err(blank());
                        }
                        let present: Vec<&str> = filter
                            .values
                            .iter()
                            .map(|value| value.trim())
                            .filter(|value| !value.is_empty())
                            .collect();
                        if present.is_empty() {
                            return Err(blank());
                        }
                        let mut seen: Vec<&str> = Vec::new();
                        let mut ids = Vec::new();
                        let mut include_null = false;
                        for raw in present {
                            if seen.contains(&raw) {
                                return Err(invalid_values());
                            }
                            seen.push(raw);
                            if raw == "-1" {
                                if filter.operator == "=" {
                                    include_null = true;
                                } else {
                                    ids.push(-1);
                                }
                                continue;
                            }
                            let id = raw.parse::<i64>().map_err(|_| invalid_values())?;
                            if !(0..=5).contains(&id) {
                                return Err(invalid_values());
                            }
                            ids.push(id);
                        }
                        if filter.operator == "=" {
                            applied.push(ProjectListFilter::ProjectStatusIn(ids, include_null));
                        } else {
                            applied.push(ProjectListFilter::ProjectStatusNotIn(ids));
                        }
                    }
                    _ => return Err(invalid_op()),
                }
                normalized.retain(|(key, _, _)| key != "projectStatusCode");
                normalized.push(("projectStatusCode".into(), filter.operator, filter.values));
            }
            "created_at" | "updated_at" | "latest_activity_at" => {
                let (label, key_name, column) = match snake.as_str() {
                    "created_at" => ("Created on", "createdAt", 0u8),
                    "updated_at" => ("Updated on", "updatedAt", 1u8),
                    _ => ("Latest activity at", "latestActivityAt", 2u8),
                };
                let operator_valid = matches!(filter.operator.as_str(), "=d" | "<>d" | ">d" | "<d");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                } else if filter.values.iter().all(|value| value.trim().is_empty()) {
                    errors.push("can't be blank.");
                } else {
                    for value in &filter.values {
                        let trimmed = value.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if !is_iso_date(trimmed) {
                            errors.push("is not a valid date time.");
                            break;
                        }
                    }
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters {label} {}",
                        errors.join(" and ")
                    )));
                }
                let from_value = filter
                    .values
                    .first()
                    .map(|value| value.trim())
                    .filter(|value| !value.is_empty())
                    .map(str::to_string);
                let to_value = filter
                    .values
                    .get(1)
                    .map(|value| value.trim())
                    .filter(|value| !value.is_empty())
                    .map(str::to_string);
                match filter.operator.as_str() {
                    "=d" => {
                        let value = from_value.unwrap_or_default();
                        push_project_datetime_from(&mut applied, column, value.clone());
                        push_project_datetime_to(&mut applied, column, value, true);
                    }
                    ">d" => {
                        if let Some(value) = from_value {
                            push_project_datetime_from(&mut applied, column, value);
                        }
                    }
                    "<d" => {
                        if let Some(value) = from_value {
                            push_project_datetime_to(&mut applied, column, value, false);
                        }
                    }
                    "<>d" => {
                        if let Some(value) = from_value {
                            push_project_datetime_from(&mut applied, column, value);
                        }
                        if let Some(value) = to_value {
                            push_project_datetime_to(&mut applied, column, value, false);
                        }
                    }
                    _ => {}
                }
                normalized.retain(|(key, _, _)| key != key_name);
                normalized.push((key_name.into(), filter.operator, filter.values));
            }
            "parent" | "parent_id" => {
                let label = "Subproject of";
                let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let present: Vec<&str> = filter
                    .values
                    .iter()
                    .map(String::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .collect();
                if matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
                    errors.push("can't be blank.");
                }
                let mut allowed_strings: Vec<String> = actor_ids
                    .visible_project_ids
                    .iter()
                    .map(i64::to_string)
                    .collect();
                allowed_strings.push("-1".to_string());
                let mut unique: Vec<&str> = Vec::new();
                let mut values_valid = true;
                for value in &present {
                    if unique.contains(value) {
                        values_valid = false;
                    }
                    unique.push(value);
                    if !allowed_strings.iter().any(|allowed| allowed == value) {
                        values_valid = false;
                    }
                }
                if !values_valid {
                    errors.push("filter has invalid values.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters {label} {}",
                        errors.join(" and ")
                    )));
                }
                let include_null = present.contains(&"-1");
                let ids: Vec<i64> = present
                    .iter()
                    .filter(|value| **value != "-1")
                    .filter_map(|value| value.parse::<i64>().ok())
                    .collect();
                match filter.operator.as_str() {
                    "=" => applied.push(ProjectListFilter::ParentIn(ids, include_null)),
                    "!" => applied.push(ProjectListFilter::ParentNotIn(ids)),
                    "*" => applied.push(ProjectListFilter::ParentAny),
                    "!*" => applied.push(ProjectListFilter::ParentNone),
                    _ => {}
                }
                normalized.retain(|(key, _, _)| key != "parent");
                normalized.push(("parent".into(), filter.operator, filter.values));
            }
            "ancestor" | "ancestor_id" => {
                let label = "Ancestor";
                let operator_valid = matches!(filter.operator.as_str(), "=" | "!");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let present: Vec<&str> = filter
                    .values
                    .iter()
                    .map(String::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .collect();
                if operator_valid && present.is_empty() {
                    errors.push("can't be blank.");
                }
                if operator_valid
                    && filter
                        .values
                        .iter()
                        .any(|value| value.trim().parse::<i64>().is_err())
                {
                    errors.push("is not an integer.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters {label} {}",
                        errors.join(" and ")
                    )));
                }
                let ids: Vec<i64> = filter
                    .values
                    .iter()
                    .map(|value| value.trim().parse::<i64>().unwrap_or(0))
                    .collect();
                match filter.operator.as_str() {
                    "=" => applied.push(ProjectListFilter::AncestorIn(ids)),
                    "!" => applied.push(ProjectListFilter::AncestorNotIn(ids)),
                    _ => {}
                }
                normalized.retain(|(key, _, _)| key != "ancestor");
                normalized.push(("ancestor".into(), filter.operator, filter.values));
            }
            "member_of" | "member_of_id" => {
                let label = "I am member";
                let operator_valid = filter.operator == "=";
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let present: Vec<&str> = filter
                    .values
                    .iter()
                    .map(String::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .collect();
                if matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
                    errors.push("can't be blank.");
                }
                let mut unique: Vec<&str> = Vec::new();
                let mut values_valid = true;
                for value in &present {
                    if unique.contains(value) {
                        values_valid = false;
                    }
                    unique.push(value);
                    if *value != "t" && *value != "f" {
                        values_valid = false;
                    }
                }
                if !values_valid {
                    errors.push("filter has invalid values.");
                }
                if present.len() > 1 {
                    errors.push("only one value allowed");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters {label} {}",
                        errors.join(" and ")
                    )));
                }
                applied.push(ProjectListFilter::MemberOf(present.as_slice() == ["t"]));
                normalized.retain(|(key, _, _)| key != "memberOf");
                normalized.push(("memberOf".into(), filter.operator, filter.values));
            }
            "principal" => {
                let label = "User or group";
                let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let present: Vec<&str> = filter
                    .values
                    .iter()
                    .map(String::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .collect();
                if matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
                    errors.push("can't be blank.");
                }
                let mut allowed_strings: Vec<String> =
                    actor_ids.principal_ids.iter().map(i64::to_string).collect();
                allowed_strings.push("-1".to_string());
                let mut unique: Vec<&str> = Vec::new();
                let mut values_valid = true;
                for value in &present {
                    if unique.contains(value) {
                        values_valid = false;
                    }
                    unique.push(value);
                    if !allowed_strings.iter().any(|allowed| allowed == value) {
                        values_valid = false;
                    }
                }
                if !values_valid {
                    errors.push("filter has invalid values.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters {label} {}",
                        errors.join(" and ")
                    )));
                }
                let ids: Vec<i64> = present
                    .iter()
                    .filter_map(|value| value.parse::<i64>().ok())
                    .collect();
                match filter.operator.as_str() {
                    "=" => applied.push(ProjectListFilter::PrincipalIn(ids)),
                    "!" => applied.push(ProjectListFilter::PrincipalNotIn(ids)),
                    "*" => applied.push(ProjectListFilter::PrincipalAny),
                    "!*" => applied.push(ProjectListFilter::PrincipalNone),
                    _ => {}
                }
                normalized.retain(|(key, _, _)| key != "principal");
                normalized.push(("principal".into(), filter.operator, filter.values));
            }
            "visible" => {
                let label = "Visible";
                let operator_valid = filter.operator == "=";
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let present: Vec<&str> = filter
                    .values
                    .iter()
                    .map(String::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .collect();
                if matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
                    errors.push("can't be blank.");
                }
                let mut allowed_strings: Vec<String> = actor_ids
                    .visible_user_ids
                    .iter()
                    .map(i64::to_string)
                    .collect();
                allowed_strings.push("-1".to_string());
                let mut unique: Vec<&str> = Vec::new();
                let mut values_valid = true;
                for value in &present {
                    if unique.contains(value) {
                        values_valid = false;
                    }
                    unique.push(value);
                    if !allowed_strings.iter().any(|allowed| allowed == value) {
                        values_valid = false;
                    }
                }
                if !values_valid {
                    errors.push("filter has invalid values.");
                }
                if filter.values.len() != 1 {
                    errors.push("is invalid.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters {label} {}",
                        errors.join(" and ")
                    )));
                }
                let user_id = present[0].parse::<i64>().map_err(|_| {
                    ApiError::invalid_query("Filters Visible filter has invalid values.")
                })?;
                applied.push(ProjectListFilter::VisibleToUser(user_id));
                normalized.retain(|(key, _, _)| key != "visible");
                normalized.push(("visible".into(), filter.operator, filter.values));
            }
            "typeahead" => {
                let label = "Search";
                let operator_valid = filter.operator == "**";
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                if operator_valid && !filter.values.iter().any(|value| !value.trim().is_empty()) {
                    errors.push("can't be blank.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters {label} {}",
                        errors.join(" and ")
                    )));
                }
                let first = filter.values.first().cloned().unwrap_or_default();
                let terms: Vec<String> = first
                    .to_lowercase()
                    .split_whitespace()
                    .map(str::to_string)
                    .collect();
                if terms.len() >= 2 {
                    applied.push(ProjectListFilter::TypeaheadAllTerms(terms));
                } else {
                    applied.push(ProjectListFilter::TypeaheadContains(filter.values.clone()));
                }
                normalized.retain(|(key, _, _)| key != "typeahead");
                normalized.push(("typeahead".into(), filter.operator, filter.values));
            }
            "user_action" => {
                let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "&=");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let present: Vec<&str> = filter
                    .values
                    .iter()
                    .map(String::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .collect();
                if operator_valid && present.is_empty() {
                    errors.push("can't be blank.");
                }
                let mut unique: Vec<&str> = Vec::new();
                let mut values_valid = true;
                for value in &present {
                    if unique.contains(value) {
                        values_valid = false;
                    }
                    unique.push(value);
                    if *value != "-1"
                        && !actions_data::ACTION_ROWS.iter().any(|row| row.id == *value)
                    {
                        values_valid = false;
                    }
                }
                if !values_valid {
                    errors.push("filter has invalid values.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters User action {}",
                        errors.join(" and ")
                    )));
                }
                let operator = match filter.operator.as_str() {
                    "=" => ProjectUserActionOperator::Equals,
                    "!" => ProjectUserActionOperator::NotEquals,
                    _ => ProjectUserActionOperator::EqualsAll,
                };
                let actions = resolve_user_action_definitions(&filter.values);
                applied.push(ProjectListFilter::UserAction {
                    operator,
                    values: filter.values.clone(),
                    actions,
                });
                normalized.retain(|(key, _, _)| key != "userAction");
                normalized.push(("userAction".into(), filter.operator, filter.values));
            }
            "available_project_attributes" => {
                let (negated, ids) = parse_project_custom_field_list_filter(
                    "Available project attributes",
                    &filter,
                    &actor_ids.available_project_attribute_ids,
                    true,
                    false,
                    actor_ids.viewer_is_admin,
                )?;
                applied.push(ProjectListFilter::AvailableProjectAttributes { negated, ids });
                normalized.retain(|(key, _, _)| key != "availableProjectAttributes");
                normalized.push((
                    "availableProjectAttributes".into(),
                    filter.operator,
                    filter.values,
                ));
            }
            "available_custom_fields_projects" => {
                let (negated, ids) = parse_project_custom_field_list_filter(
                    "Available custom fields projects",
                    &filter,
                    &actor_ids.work_package_custom_field_ids,
                    true,
                    false,
                    actor_ids.viewer_is_admin,
                )?;
                applied.push(ProjectListFilter::AvailableCustomFieldsProjects { negated, ids });
                normalized.retain(|(key, _, _)| key != "availableCustomFieldsProjects");
                normalized.push((
                    "availableCustomFieldsProjects".into(),
                    filter.operator,
                    filter.values,
                ));
            }
            "project_specific_values" => {
                let (_, ids) = parse_project_custom_field_list_filter(
                    "Project-specific values",
                    &filter,
                    &actor_ids.project_specific_value_custom_field_ids,
                    false,
                    true,
                    actor_ids.viewer_is_admin,
                )?;
                applied.push(ProjectListFilter::ProjectSpecificValues { ids });
                normalized.retain(|(key, _, _)| key != "projectSpecificValues");
                normalized.push((
                    "projectSpecificValues".into(),
                    filter.operator,
                    filter.values,
                ));
            }
            "portfolio" | "program" => {
                let (label, workspace_type) = if snake == "portfolio" {
                    ("Part of portfolio", "portfolio")
                } else {
                    ("Part of program", "program")
                };
                let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let requires_value = matches!(filter.operator.as_str(), "=" | "!");
                let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                if operator_valid && requires_value && !has_present {
                    errors.push("can't be blank.");
                }
                if operator_valid
                    && requires_value
                    && filter
                        .values
                        .iter()
                        .any(|value| value.trim().parse::<i64>().is_err())
                {
                    errors.push("is not an integer.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters {label} {}",
                        errors.join(" and ")
                    )));
                }
                let ids: Vec<i64> = filter
                    .values
                    .iter()
                    .filter_map(|value| value.trim().parse::<i64>().ok())
                    .collect();
                let operator = match filter.operator.as_str() {
                    "=" => WorkspaceAncestorOperator::Equals,
                    "!" => WorkspaceAncestorOperator::NotEquals,
                    "*" => WorkspaceAncestorOperator::Any,
                    _ => WorkspaceAncestorOperator::None,
                };
                applied.push(ProjectListFilter::WorkspaceAncestorFilter {
                    workspace_type,
                    operator,
                    ids,
                });
                normalized.retain(|(key, _, _)| key != workspace_type);
                normalized.push((workspace_type.to_string(), filter.operator, filter.values));
            }
            "type" | "type_id" => {
                let parsed = parse_project_type_filter(
                    "Type",
                    &filter,
                    &actor_ids.type_ids,
                    ProjectTypeColumn::Type,
                )?;
                applied.push(parsed);
                normalized.retain(|(key, _, _)| key != "type");
                normalized.push(("type".into(), filter.operator, filter.values));
            }
            "type_variant" | "type_variant_id" => {
                let parsed = parse_project_type_filter(
                    "Work package type variant",
                    &filter,
                    &actor_ids.type_variant_ids,
                    ProjectTypeColumn::Variant,
                )?;
                applied.push(parsed);
                normalized.retain(|(key, _, _)| key != "typeVariant");
                normalized.push(("typeVariant".into(), filter.operator, filter.values));
            }
            "project_phase_any" => {
                let condition = parse_project_phase_condition(
                    "Project phase: any",
                    &filter.operator,
                    &filter.values,
                )?;
                applied.push(ProjectListFilter::ProjectPhase {
                    definition_id: None,
                    condition,
                });
                normalized.retain(|(key, _, _)| key != "projectPhaseAny");
                normalized.push(("projectPhaseAny".into(), filter.operator, filter.values));
            }
            _ => {
                if let Some((gate, is_start, id)) = project_phase_gate_parts(&snake) {
                    let gate_name = if is_start {
                        actor_ids
                            .phase_start_gates
                            .iter()
                            .find(|(definition_id, _)| *definition_id == id)
                            .map(|(_, name)| name.clone())
                    } else {
                        actor_ids
                            .phase_finish_gates
                            .iter()
                            .find(|(definition_id, _)| *definition_id == id)
                            .map(|(_, name)| name.clone())
                    };
                    let Some(gate_name) = gate_name else {
                        return Err(ApiError::invalid_query(format!(
                            "Filters Project {gate} gate {id} filter does not exist."
                        )));
                    };
                    let label = format!("Project phase gate: {}", gate_name.to_lowercase());
                    let condition = parse_project_phase_gate_condition(
                        &label,
                        &filter.operator,
                        &filter.values,
                    )?;
                    applied.push(ProjectListFilter::ProjectPhaseGate {
                        definition_id: id,
                        gate,
                        condition,
                    });
                    let canonical = if is_start {
                        format!("projectStartGate{id}")
                    } else {
                        format!("projectFinishGate{id}")
                    };
                    normalized.retain(|(key, _, _)| *key != canonical);
                    normalized.push((canonical, filter.operator, filter.values));
                    continue;
                }
                let phase_id = if let Some(rest) = snake.strip_prefix("project_phase_") {
                    if !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit()) {
                        rest.parse::<i64>().ok()
                    } else {
                        None
                    }
                } else if let Some(rest) = snake.strip_prefix("project_phase") {
                    if !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit()) {
                        rest.parse::<i64>().ok()
                    } else {
                        None
                    }
                } else {
                    None
                };
                if let Some(id) = phase_id {
                    let definition = actor_ids
                        .phase_definitions
                        .iter()
                        .find(|(definition_id, _)| *definition_id == id)
                        .map(|(_, name)| name.clone());
                    let Some(name) = definition else {
                        return Err(ApiError::invalid_query(format!(
                            "Filters Project phase {id} filter does not exist."
                        )));
                    };
                    let label = format!("Project phase: {}", name.to_lowercase());
                    let condition =
                        parse_project_phase_condition(&label, &filter.operator, &filter.values)?;
                    applied.push(ProjectListFilter::ProjectPhase {
                        definition_id: Some(id),
                        condition,
                    });
                    let canonical = format!("projectPhase{id}");
                    normalized.retain(|(key, _, _)| *key != canonical);
                    normalized.push((canonical, filter.operator, filter.values));
                } else {
                    let cf_id = if let Some(rest) = snake.strip_prefix("custom_field_") {
                        if !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit()) {
                            rest.parse::<i64>().ok()
                        } else {
                            None
                        }
                    } else if let Some(rest) = snake.strip_prefix("custom_field") {
                        if !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit()) {
                            rest.parse::<i64>().ok()
                        } else {
                            None
                        }
                    } else if let Some(rest) = snake.strip_prefix("cf_") {
                        if !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit()) {
                            rest.parse::<i64>().ok()
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(id) = cf_id {
                        return Err(ApiError::invalid_query(format!(
                            "Filters Cf {id} filter does not exist."
                        )));
                    }
                    return Err(ApiError::invalid_query(format!(
                        "Filters {} filter does not exist.",
                        humanize(&filter.key)
                    )));
                }
            }
        }
    }
    Ok((applied, normalized_filters_json(&normalized)))
}

fn parse_sort_pairs(raw: &str) -> Result<Vec<(String, String)>, ApiError> {
    let malformed =
        || ApiError::invalid_query("The query parameter 'sortBy' is missing or malformed.");
    let value: serde_json::Value = serde_json::from_str(raw).map_err(|_| malformed())?;
    let mut pairs: Vec<(String, String)> = Vec::new();
    match value {
        serde_json::Value::Object(map) => {
            for (key, direction) in map {
                let Some(direction) = direction.as_str() else {
                    return Err(malformed());
                };
                pairs.push((key, direction.to_string()));
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                let Some(pair) = item.as_array() else {
                    return Err(malformed());
                };
                if pair.len() != 2 {
                    return Err(malformed());
                }
                let (Some(key), Some(direction)) = (pair[0].as_str(), pair[1].as_str()) else {
                    return Err(malformed());
                };
                pairs.push((key.to_string(), direction.to_string()));
            }
        }
        _ => return Err(malformed()),
    }
    Ok(pairs)
}

fn normalized_sort_json(entries: &[(String, String)]) -> String {
    let items: Vec<serde_json::Value> = entries
        .iter()
        .map(|(key, direction)| {
            serde_json::Value::Array(vec![
                serde_json::Value::String(key.clone()),
                serde_json::Value::String(direction.clone()),
            ])
        })
        .collect();
    serde_json::to_string(&serde_json::Value::Array(items)).unwrap_or_else(|_| "[]".into())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrincipalFilterKind {
    Name,
    AnyNameAttribute,
    Typeahead,
    Id,
    Type,
    Status,
    Member,
    AccessToAnythingInProject,
    InvitableToMeetingInProject,
    MentionableOnWorkPackage,
    InternalMentionableOnWorkPackage,
    MentionableOnMessage,
    Unknown,
}

struct PrincipalFilterEntry {
    resolved: String,
    kind: PrincipalFilterKind,
    canonical_v3: &'static str,
    label: String,
    operator: String,
    values: Vec<String>,
}

fn principal_filter_meta(kind: PrincipalFilterKind) -> (&'static str, &'static str) {
    match kind {
        PrincipalFilterKind::Name => ("name", "Name"),
        PrincipalFilterKind::AnyNameAttribute => ("anyNameAttribute", "Name attributes"),
        PrincipalFilterKind::Typeahead => ("typeahead", "Search"),
        PrincipalFilterKind::Id => ("id", "Id"),
        PrincipalFilterKind::Type => ("type", "Type"),
        PrincipalFilterKind::Status => ("status", "Status"),
        PrincipalFilterKind::Member => ("membership", "Member"),
        PrincipalFilterKind::AccessToAnythingInProject => {
            ("accessToAnythingInProject", "Access to anything in project")
        }
        PrincipalFilterKind::InvitableToMeetingInProject => {
            ("invitableToMeetingInProject", "Invitable to meeting")
        }
        PrincipalFilterKind::MentionableOnWorkPackage => {
            ("mentionableOnWorkPackage", "Mentionable")
        }
        PrincipalFilterKind::InternalMentionableOnWorkPackage => {
            ("internalMentionableOnWorkPackage", "Internal mentionable")
        }
        PrincipalFilterKind::MentionableOnMessage => ("mentionableOnMessage", "Mentionable"),
        PrincipalFilterKind::Unknown => ("", ""),
    }
}

fn resolve_principal_filters(parsed: Vec<ParsedFilter>) -> Vec<PrincipalFilterEntry> {
    let mut filters: Vec<PrincipalFilterEntry> = Vec::new();
    for filter in parsed {
        let snake = camel_to_snake(&filter.key);
        let kind = match snake.as_str() {
            "name" => PrincipalFilterKind::Name,
            "any_name_attribute" => PrincipalFilterKind::AnyNameAttribute,
            "typeahead" => PrincipalFilterKind::Typeahead,
            "id" => PrincipalFilterKind::Id,
            "type" => PrincipalFilterKind::Type,
            "status" => PrincipalFilterKind::Status,
            "member" | "membership" => PrincipalFilterKind::Member,
            "access_to_anything_in_project" => PrincipalFilterKind::AccessToAnythingInProject,
            "invitable_to_meeting_in_project" => PrincipalFilterKind::InvitableToMeetingInProject,
            "mentionable_on_work_package" => PrincipalFilterKind::MentionableOnWorkPackage,
            "internal_mentionable_on_work_package" => {
                PrincipalFilterKind::InternalMentionableOnWorkPackage
            }
            "mentionable_on_message" => PrincipalFilterKind::MentionableOnMessage,
            _ => PrincipalFilterKind::Unknown,
        };
        let (canonical_v3, label) = if matches!(kind, PrincipalFilterKind::Unknown) {
            let label = if let Some(id) = custom_field_dynamic_id(&snake) {
                format!("Cf {id}")
            } else {
                humanize_spaced(&snake)
            };
            ("", label)
        } else {
            let (canonical, label) = principal_filter_meta(kind);
            (canonical, label.to_string())
        };
        let resolved = if matches!(kind, PrincipalFilterKind::Member) {
            "member".to_string()
        } else {
            snake
        };
        let entry = PrincipalFilterEntry {
            resolved: resolved.clone(),
            kind,
            canonical_v3,
            label,
            operator: filter.operator,
            values: filter.values,
        };
        filters.retain(|existing| existing.resolved != resolved);
        filters.push(entry);
    }
    filters
}

fn principal_list_values_invalid(values: &[String], allowed: &[String]) -> bool {
    let mut seen: Vec<&str> = Vec::new();
    let mut invalid = false;
    for value in values {
        if notification_value_blank(value) {
            continue;
        }
        let text = value.as_str();
        if seen.contains(&text) {
            invalid = true;
        }
        seen.push(text);
        if !allowed.iter().any(|allowed_value| allowed_value == text) {
            invalid = true;
        }
    }
    invalid
}

fn principal_order_display(snake: &str) -> String {
    match snake {
        "id" => "ID".to_string(),
        "created_at" => "Created on".to_string(),
        "updated_at" => "Updated on".to_string(),
        "mail" | "email" => "Email".to_string(),
        "first_name" => "First name".to_string(),
        "last_name" => "Last name".to_string(),
        "login" => "Login".to_string(),
        "admin" => "Admin".to_string(),
        _ => humanize_spaced(snake),
    }
}

#[allow(clippy::too_many_arguments)]
fn validate_principal_query_parts(
    entries: &[PrincipalFilterEntry],
    raw_orders: &[(String, String)],
    viewer_id: i64,
    visible_principal_ids: &[i64],
    visible_active_project_ids: &[i64],
    visible_work_package_ids: &[i64],
    visible_message_ids: &[i64],
    principal_list_mode: bool,
) -> Result<(String, Option<String>, PrincipalFilterSet, Vec<ListOrder>), ApiError> {
    let mut errors: Vec<String> = Vec::new();
    let mut set = PrincipalFilterSet::default();
    let mut normalized: Vec<(String, String, Vec<String>)> = Vec::new();
    let allowed_project_values: Vec<String> = visible_active_project_ids
        .iter()
        .map(|id| id.to_string())
        .chain(std::iter::once("-1".to_string()))
        .collect();
    let allowed_status_values: Vec<String> = ["1", "2", "3", "4", "5", "-1"]
        .iter()
        .map(|value| value.to_string())
        .collect();
    let allowed_type_values: Vec<String> = ["User", "Group", "PlaceholderUser", "-1"]
        .iter()
        .map(|value| value.to_string())
        .collect();
    for filter in entries {
        if matches!(filter.kind, PrincipalFilterKind::Unknown) {
            errors.push(format!("Filters {} filter does not exist.", filter.label));
            continue;
        }
        let op = filter.operator.as_str();
        let has_present = filter
            .values
            .iter()
            .any(|value| !notification_value_blank(value));
        let mut messages: Vec<&str> = Vec::new();
        match filter.kind {
            PrincipalFilterKind::Name => {
                let operator_valid = matches!(op, "=" | "!" | "~" | "!~");
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if operator_valid && !has_present {
                    messages.push("can't be blank.");
                }
                if messages.is_empty() {
                    match op {
                        "=" => set
                            .conditions
                            .push(PrincipalFilterCondition::NameEquals(filter.values.clone())),
                        "!" => set.conditions.push(PrincipalFilterCondition::NameNotEquals(
                            filter.values.clone(),
                        )),
                        "~" => set.conditions.push(PrincipalFilterCondition::NameContains(
                            filter.values.first().cloned().unwrap_or_default(),
                        )),
                        _ => set
                            .conditions
                            .push(PrincipalFilterCondition::NameNotContains(
                                filter.values.first().cloned().unwrap_or_default(),
                            )),
                    }
                }
            }
            PrincipalFilterKind::AnyNameAttribute => {
                let operator_valid = matches!(op, "~" | "**" | "!~");
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if matches!(op, "~" | "!~") && !has_present {
                    messages.push("can't be blank.");
                }
                if messages.is_empty() {
                    if filter.values.is_empty() {
                        set.runtime_error = true;
                    } else {
                        let first = filter.values.first().cloned().unwrap_or_default();
                        if op == "!~" {
                            set.conditions
                                .push(PrincipalFilterCondition::AnyNameNotContains(first));
                        } else {
                            set.conditions
                                .push(PrincipalFilterCondition::AnyNameContains(first));
                        }
                    }
                }
            }
            PrincipalFilterKind::Typeahead => {
                let operator_valid = matches!(op, "~" | "**" | "!~");
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if messages.is_empty() {
                    if filter.values.is_empty() {
                        set.runtime_error = true;
                    } else {
                        let first = filter.values.first().cloned().unwrap_or_default();
                        if op == "!~" {
                            set.conditions
                                .push(PrincipalFilterCondition::AnyNameNotContains(first));
                        } else {
                            set.conditions
                                .push(PrincipalFilterCondition::AnyNameContains(first));
                        }
                    }
                }
            }
            PrincipalFilterKind::Id => {
                let operator_valid = matches!(op, "=" | "!");
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if operator_valid && !has_present {
                    messages.push("can't be blank.");
                }
                let mut unique: Vec<&str> = Vec::new();
                for value in &filter.values {
                    if !unique.contains(&value.as_str()) {
                        unique.push(value.as_str());
                    }
                }
                let mut allowed: Vec<String> = visible_principal_ids
                    .iter()
                    .map(|id| id.to_string())
                    .collect();
                allowed.push("me".to_string());
                if unique
                    .iter()
                    .any(|value| !allowed.iter().any(|allowed_value| allowed_value == value))
                {
                    messages.push("filter has invalid values.");
                }
                if messages.is_empty() {
                    let ids: Vec<i64> = filter
                        .values
                        .iter()
                        .map(|value| {
                            if value == "me" {
                                viewer_id
                            } else {
                                value.parse::<i64>().unwrap_or(0)
                            }
                        })
                        .collect();
                    if op == "=" {
                        set.conditions.push(PrincipalFilterCondition::IdIn(ids));
                    } else {
                        set.conditions.push(PrincipalFilterCondition::IdNotIn(ids));
                    }
                }
            }
            PrincipalFilterKind::Type => {
                let operator_valid = matches!(op, "=" | "!");
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if operator_valid && !has_present {
                    messages.push("can't be blank.");
                }
                if principal_list_values_invalid(&filter.values, &allowed_type_values) {
                    messages.push("filter has invalid values.");
                }
                if messages.is_empty() {
                    if op == "=" {
                        set.conditions
                            .push(PrincipalFilterCondition::TypeIn(filter.values.clone()));
                    } else {
                        set.conditions
                            .push(PrincipalFilterCondition::TypeNotIn(filter.values.clone()));
                    }
                }
            }
            PrincipalFilterKind::Status => {
                let operator_valid = matches!(op, "=" | "!");
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if operator_valid && !has_present {
                    messages.push("can't be blank.");
                }
                if principal_list_values_invalid(&filter.values, &allowed_status_values) {
                    messages.push("filter has invalid values.");
                }
                if messages.is_empty() {
                    if filter
                        .values
                        .iter()
                        .any(|value| notification_value_blank(value))
                    {
                        set.runtime_error = true;
                    }
                    let ids: Vec<i64> = filter
                        .values
                        .iter()
                        .filter_map(|value| value.parse::<i64>().ok())
                        .collect();
                    if op == "=" {
                        set.conditions.push(PrincipalFilterCondition::StatusIn(ids));
                    } else {
                        set.conditions
                            .push(PrincipalFilterCondition::StatusNotIn(ids));
                    }
                }
            }
            PrincipalFilterKind::Member => {
                let operator_valid = matches!(op, "=" | "!" | "*" | "!*");
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if matches!(op, "=" | "!") && !has_present {
                    messages.push("can't be blank.");
                }
                if matches!(op, "=" | "!")
                    && filter.values.iter().any(|value| !ruby_integer_valid(value))
                {
                    messages.push("is not an integer.");
                }
                if messages.is_empty() {
                    match op {
                        "*" => set.conditions.push(PrincipalFilterCondition::MemberAny),
                        "!*" => set.runtime_error = true,
                        _ if principal_list_mode => {
                            let ids: Vec<i64> = filter
                                .values
                                .iter()
                                .map(|value| ruby_to_i(value))
                                .filter(|value| visible_active_project_ids.contains(value))
                                .collect();
                            if op == "=" {
                                set.conditions.push(PrincipalFilterCondition::MemberIn(ids));
                            } else {
                                set.conditions
                                    .push(PrincipalFilterCondition::MemberNotIn(ids));
                            }
                        }
                        _ => {}
                    }
                }
            }
            PrincipalFilterKind::AccessToAnythingInProject
            | PrincipalFilterKind::InvitableToMeetingInProject => {
                let operator_valid = matches!(op, "=" | "!" | "*" | "!*");
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if matches!(op, "=" | "!") && !has_present {
                    messages.push("can't be blank.");
                }
                if principal_list_values_invalid(&filter.values, &allowed_project_values) {
                    messages.push("filter has invalid values.");
                }
                if messages.is_empty() {
                    if matches!(filter.kind, PrincipalFilterKind::AccessToAnythingInProject) {
                        match op {
                            "*" => set.conditions.push(PrincipalFilterCondition::AccessAny),
                            "!*" => set.runtime_error = true,
                            _ if principal_list_mode => {
                                let ids: Vec<i64> =
                                    filter.values.iter().map(|value| ruby_to_i(value)).collect();
                                if op == "=" {
                                    set.conditions.push(PrincipalFilterCondition::AccessIn(ids));
                                } else {
                                    set.conditions
                                        .push(PrincipalFilterCondition::AccessNotIn(ids));
                                }
                            }
                            _ => {}
                        }
                    } else if matches!(op, "*" | "!*") {
                        set.runtime_error = true;
                    } else if principal_list_mode {
                        let ids: Vec<i64> =
                            filter.values.iter().map(|value| ruby_to_i(value)).collect();
                        if op == "=" {
                            set.conditions
                                .push(PrincipalFilterCondition::InvitableIn(ids));
                        } else {
                            set.conditions
                                .push(PrincipalFilterCondition::InvitableNotIn(ids));
                        }
                    }
                }
            }
            PrincipalFilterKind::MentionableOnWorkPackage
            | PrincipalFilterKind::InternalMentionableOnWorkPackage => {
                let operator_valid = matches!(op, "=" | "!");
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if operator_valid && !has_present {
                    messages.push("can't be blank.");
                }
                let exists = filter
                    .values
                    .iter()
                    .any(|value| visible_work_package_ids.contains(&ruby_to_i(value)));
                if !exists {
                    messages.push("filter has invalid values.");
                }
                if matches!(
                    filter.kind,
                    PrincipalFilterKind::InternalMentionableOnWorkPackage
                ) && filter.values.len() > 1
                {
                    messages.push("must be a single work package");
                }
                if messages.is_empty() && principal_list_mode {
                    let ids: Vec<i64> =
                        filter.values.iter().map(|value| ruby_to_i(value)).collect();
                    if matches!(filter.kind, PrincipalFilterKind::MentionableOnWorkPackage) {
                        set.conditions
                            .push(PrincipalFilterCondition::MentionableWorkPackageIn(
                                ids,
                                op == "!",
                            ));
                    } else {
                        set.conditions
                            .push(PrincipalFilterCondition::InternalMentionableIn(
                                ids.first().copied().unwrap_or_default(),
                                op == "!",
                            ));
                    }
                }
            }
            PrincipalFilterKind::MentionableOnMessage => {
                let operator_valid = matches!(op, "=" | "!");
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if operator_valid && !has_present {
                    messages.push("can't be blank.");
                }
                let exists = filter
                    .values
                    .iter()
                    .any(|value| visible_message_ids.contains(&ruby_to_i(value)));
                if !exists {
                    messages.push("filter has invalid values.");
                }
            }
            PrincipalFilterKind::Unknown => {}
        }
        if !messages.is_empty() {
            errors.push(format!(
                "Filters {} {}",
                filter.label,
                messages.join(" and ")
            ));
            continue;
        }
        normalized.push((
            filter.canonical_v3.to_string(),
            filter.operator.clone(),
            filter.values.clone(),
        ));
    }
    let mut order_entries: Vec<(String, String, String)> = Vec::new();
    for (key, direction) in raw_orders {
        let snake = camel_to_snake(key);
        let dedupe_key = if snake == "email" {
            "mail".to_string()
        } else {
            snake.clone()
        };
        let display = principal_order_display(&snake);
        if let Some(position) = order_entries
            .iter()
            .position(|(existing, _, _)| *existing == dedupe_key)
        {
            order_entries[position] = (dedupe_key, display, direction.clone());
        } else {
            order_entries.push((dedupe_key, display, direction.clone()));
        }
    }
    let mut list_orders: Vec<ListOrder> = Vec::new();
    let mut normalized_orders: Vec<(String, String)> = Vec::new();
    for (snake, display, direction) in &order_entries {
        let direction_lower = direction.to_ascii_lowercase();
        let mut order_messages: Vec<&str> = Vec::new();
        if !matches!(direction_lower.as_str(), "asc" | "desc") {
            order_messages.push("is not set to one of the allowed values.");
        }
        if snake != "name" {
            order_messages.push("does not exist.");
        }
        if !order_messages.is_empty() {
            errors.push(format!(
                "Orders {} {}",
                display,
                order_messages.join(" and ")
            ));
            continue;
        }
        list_orders.push(ListOrder {
            column: "name",
            descending: direction_lower == "desc",
            parameter: None,
        });
        normalized_orders.push(("name".to_string(), direction_lower));
    }
    if errors.len() == 1 {
        return Err(ApiError::invalid_query(errors.remove(0)));
    }
    if errors.len() > 1 {
        return Err(ApiError::multiple_errors(
            errors.into_iter().map(ApiError::invalid_query).collect(),
        ));
    }
    if set.runtime_error {
        return Err(ApiError::internal());
    }
    let filters_json = normalized_filters_json(&normalized);
    let sort_json = if normalized_orders.is_empty() {
        None
    } else {
        Some(normalized_sort_json(&normalized_orders))
    };
    Ok((filters_json, sort_json, set, list_orders))
}

fn parse_user_orders(raw: Option<&str>) -> Result<(Vec<ListOrder>, Option<String>), ApiError> {
    let Some(raw) = raw else {
        return Ok((
            vec![ListOrder {
                column: "id",
                descending: true,
                parameter: None,
            }],
            None,
        ));
    };
    let pairs = parse_sort_pairs(raw)?;
    let mut orders: Vec<ListOrder> = Vec::with_capacity(pairs.len());
    let mut normalized: Vec<(String, String)> = Vec::with_capacity(pairs.len());
    for (key, direction) in pairs {
        let snake = camel_to_snake(&key);
        let column: &'static str = match snake.as_str() {
            "id" => "id",
            "login" => "login",
            "admin" => "admin",
            "mail" | "email" => "mail",
            "firstname" => "firstname",
            "lastname" => "lastname",
            "name" => "name",
            "created_at" => "created_at",
            "last_login_on" => "last_login_on",
            "group" => "group",
            _ => {
                if let Some(id) = custom_field_dynamic_id(&snake) {
                    return Err(ApiError::invalid_query(format!(
                        "Orders Cf {id} does not exist."
                    )));
                }
                return Err(ApiError::invalid_query(format!(
                    "Orders {} does not exist.",
                    humanize_spaced(&key)
                )));
            }
        };
        let direction_lower = direction.to_ascii_lowercase();
        let descending = match direction_lower.as_str() {
            "asc" => false,
            "desc" => true,
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Orders {} is not set to one of the allowed values.",
                    humanize(&key)
                )))
            }
        };
        let order = ListOrder {
            column,
            descending,
            parameter: None,
        };
        let v3_name = match column {
            "created_at" => "createdAt",
            "last_login_on" => "lastLoginOn",
            "firstname" => "firstName",
            "lastname" => "lastName",
            "mail" => "email",
            other => other,
        };
        if let Some(index) = orders.iter().position(|existing| existing.column == column) {
            orders[index] = order;
            normalized[index] = (v3_name.to_string(), direction_lower);
        } else {
            orders.push(order);
            normalized.push((v3_name.to_string(), direction_lower));
        }
    }
    let sort_json = if normalized.is_empty() {
        None
    } else {
        Some(normalized_sort_json(&normalized))
    };
    Ok((orders, sort_json))
}

fn parse_project_orders(
    raw: Option<&str>,
    phase_definitions: &[(i64, String)],
) -> Result<(Vec<ListOrder>, Option<String>), ApiError> {
    let Some(raw) = raw else {
        return Ok((
            vec![ListOrder {
                column: "id",
                descending: true,
                parameter: None,
            }],
            None,
        ));
    };
    let pairs = parse_sort_pairs(raw)?;
    let mut orders = Vec::with_capacity(pairs.len());
    let mut normalized: Vec<(String, String)> = Vec::with_capacity(pairs.len());
    for (key, direction) in pairs {
        let snake = camel_to_snake(&key);
        let phase_id = project_phase_dynamic_id(&snake);
        let mut parameter: Option<i64> = None;
        let column: &'static str = if let Some(id) = phase_id {
            if !phase_definitions.iter().any(|(def_id, _)| *def_id == id) {
                return Err(ApiError::invalid_query(format!(
                    "Orders Project phase {id} Translation missing: en.activerecord.errors.messages.does_not_exist"
                )));
            }
            parameter = Some(id);
            "project_phase"
        } else {
            match snake.as_str() {
                "id" => "id",
                "identifier" => "identifier",
                "name" => "name",
                "created_at" => "created_at",
                "updated_at" => "updated_at",
                "project_status" => "status_code",
                "public" => "public",
                "lft" => "lft",
                "typeahead" => "typeahead",
                "latest_activity_at" => "latest_activity_at",
                "required_disk_space" => "required_disk_space",
                _ => {
                    return Err(ApiError::invalid_query(format!(
                        "Orders {} does not exist.",
                        humanize_phrase(&key)
                    )))
                }
            }
        };
        let direction_lower = direction.to_ascii_lowercase();
        let descending = match direction_lower.as_str() {
            "asc" => false,
            "desc" => true,
            _ => {
                let label = if snake == "typeahead" {
                    "Autocomplete".to_string()
                } else if let Some(id) = phase_id {
                    format!("Project phase {id}")
                } else {
                    humanize_phrase(&key)
                };
                return Err(ApiError::invalid_query(format!(
                    "Orders {label} is not set to one of the allowed values."
                )));
            }
        };
        orders.push(ListOrder {
            column,
            descending,
            parameter,
        });
        let v3_name = if let Some(id) = phase_id {
            format!("projectPhase{id}")
        } else {
            match column {
                "created_at" => "createdAt".to_string(),
                "updated_at" => "updatedAt".to_string(),
                "status_code" => "projectStatus".to_string(),
                "latest_activity_at" => "latestActivityAt".to_string(),
                "required_disk_space" => "requiredDiskSpace".to_string(),
                other => other.to_string(),
            }
        };
        normalized.push((v3_name, direction_lower));
    }
    Ok((orders, Some(normalized_sort_json(&normalized))))
}

fn validate_role_list_filter<'a>(
    label: &str,
    filter: &'a ParsedFilter,
    allowed: &[&str],
) -> Result<Vec<&'a str>, ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=" | "!");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present: Vec<&str> = filter
        .values
        .iter()
        .map(String::as_str)
        .filter(|value| !value.trim().is_empty())
        .collect();
    if operator_valid && present.is_empty() {
        errors.push("can't be blank.");
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut values_valid = true;
    for value in &present {
        if seen.contains(value) {
            values_valid = false;
        }
        seen.push(value);
        if *value != "-1" && !allowed.contains(value) {
            values_valid = false;
        }
    }
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters {label} {}",
            errors.join(" and ")
        )));
    }
    Ok(present)
}

fn parse_role_filters(raw: Option<&str>) -> Result<(RoleFilterSet, String), ApiError> {
    let parsed = parse_filter_list(raw)?;
    let mut set = RoleFilterSet::default();
    let mut normalized: Vec<(String, String, Vec<String>)> = Vec::new();
    for filter in parsed {
        let snake = camel_to_snake(&filter.key);
        let key_v3: &str = match snake.as_str() {
            "name" => {
                let operator_valid = matches!(filter.operator.as_str(), "=" | "~" | "!" | "!~");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let present: Vec<&str> = filter
                    .values
                    .iter()
                    .map(String::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .collect();
                if operator_valid && present.is_empty() {
                    errors.push("can't be blank.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters Name {}",
                        errors.join(" and ")
                    )));
                }
                if filter.operator == "!" {
                    return Err(ApiError::internal());
                }
                let mapped = match filter.operator.as_str() {
                    "=" => RoleNameFilter::Equals(filter.values.clone()),
                    "~" => {
                        RoleNameFilter::Contains(filter.values.first().cloned().unwrap_or_default())
                    }
                    _ => RoleNameFilter::NotContains(
                        filter.values.first().cloned().unwrap_or_default(),
                    ),
                };
                set.name = Some(mapped);
                "name"
            }
            "type" => {
                let present = validate_role_list_filter("Type", &filter, &["global", "project"])?;
                let is_global = present.first().copied().unwrap_or("project") == "global";
                let mapped = if filter.operator == "=" {
                    RoleTypeFilter::Equals(is_global)
                } else {
                    RoleTypeFilter::NotEquals(is_global)
                };
                set.type_filter = Some(mapped);
                "type"
            }
            "unit" => {
                let present = validate_role_list_filter("Unit", &filter, &["system", "project"])?;
                let first = present.first().copied().unwrap_or("project");
                let mapped = match (filter.operator.as_str(), first) {
                    ("=", "project") => RoleUnitFilter::Project,
                    ("=", "system") => RoleUnitFilter::System,
                    ("=", _) => RoleUnitFilter::ProjectUnfiltered,
                    ("!", "system") => RoleUnitFilter::NotSystem,
                    _ => RoleUnitFilter::NotProject,
                };
                set.unit = Some(mapped);
                "unit"
            }
            "grantable" => {
                let present = validate_role_list_filter("Grantable role", &filter, &["t", "f"])?;
                let flag = present.first().copied().unwrap_or("f") == "t";
                let mapped = if filter.operator == "=" {
                    RoleGrantableFilter::Equals(flag)
                } else {
                    RoleGrantableFilter::NotEquals(flag)
                };
                set.grantable = Some(mapped);
                "grantable"
            }
            "allows_becoming_assignee" => {
                let operator_valid = matches!(filter.operator.as_str(), "=" | "!");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let present: Vec<&str> = filter
                    .values
                    .iter()
                    .map(|value| value.trim())
                    .filter(|value| !value.is_empty())
                    .collect();
                if operator_valid && present.is_empty() {
                    errors.push("can't be blank.");
                }
                let mut unique_present: Vec<&str> = Vec::new();
                for value in &present {
                    if !unique_present.contains(value) {
                        unique_present.push(value);
                    }
                }
                let values_valid = present.iter().all(|value| *value == "t" || *value == "f")
                    && unique_present.len() == present.len();
                if !values_valid {
                    errors.push("filter has invalid values.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters Allows becoming assignee {}",
                        errors.join(" and ")
                    )));
                }
                let first = present.first().copied().unwrap_or("t");
                let filtering_for_true = (filter.operator == "=" && first == "t")
                    || (filter.operator == "!" && first == "f");
                set.allows_becoming_assignee = Some(filtering_for_true);
                "allowsBecomingAssignee"
            }
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Filters {} filter does not exist.",
                    humanize(&filter.key)
                )))
            }
        };
        normalized.retain(|(key, _, _)| key != key_v3);
        normalized.push((key_v3.to_string(), filter.operator, filter.values));
    }
    Ok((set, normalized_filters_json(&normalized)))
}

struct VersionFilterInput {
    key: String,
    operator: Option<String>,
    values: Vec<String>,
}

fn version_filter_scalar_to_string(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn parse_version_filter_inputs(raw: Option<&str>) -> Result<Vec<VersionFilterInput>, ApiError> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let malformed =
        || ApiError::invalid_query("The query parameter 'filters' is missing or malformed.");
    let value: serde_json::Value = serde_json::from_str(raw).map_err(|_| malformed())?;
    let items = value.as_array().ok_or_else(malformed)?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let obj = item.as_object().ok_or_else(malformed)?;
        let Some((key, spec)) = obj.iter().next() else {
            return Err(malformed());
        };
        let spec = spec.as_object().ok_or_else(malformed)?;
        let operator = spec
            .get("operator")
            .and_then(|value| value.as_str())
            .map(str::to_string);
        let values = match spec.get("values") {
            None | Some(serde_json::Value::Null) => Vec::new(),
            Some(serde_json::Value::Array(items)) => {
                items.iter().map(version_filter_scalar_to_string).collect()
            }
            Some(other) => vec![version_filter_scalar_to_string(other)],
        };
        out.push(VersionFilterInput {
            key: key.clone(),
            operator,
            values,
        });
    }
    Ok(out)
}

fn validate_version_list_filter(
    label: &str,
    operator: Option<&str>,
    values: &[String],
    allowed: &[&str],
) -> Result<VersionListFilter, ApiError> {
    let operator_valid = matches!(operator, Some("=" | "!"));
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present: Vec<&str> = values
        .iter()
        .map(String::as_str)
        .filter(|value| !value.trim().is_empty())
        .collect();
    if operator_valid && present.is_empty() {
        errors.push("can't be blank.");
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut values_valid = true;
    for value in &present {
        if seen.contains(value) {
            values_valid = false;
        }
        seen.push(value);
        if *value != "-1" && !allowed.contains(value) {
            values_valid = false;
        }
    }
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters {label} {}",
            errors.join(" and ")
        )));
    }
    let mapped: Vec<String> = present.iter().map(|value| (*value).to_string()).collect();
    if operator == Some("=") {
        Ok(VersionListFilter::Equals(mapped))
    } else {
        Ok(VersionListFilter::NotEquals(mapped))
    }
}

fn validate_version_name_filter(
    operator: Option<&str>,
    values: &[String],
) -> Result<VersionNameFilter, ApiError> {
    let operator_valid = matches!(operator, Some("=" | "~" | "!" | "!~"));
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let has_value = values.iter().any(|value| !value.trim().is_empty());
    if operator_valid && !has_value {
        errors.push("can't be blank.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters Name {}",
            errors.join(" and ")
        )));
    }
    Ok(match operator.unwrap_or("") {
        "=" => VersionNameFilter::Equals(values.to_vec()),
        "!" => VersionNameFilter::NotEquals(values.to_vec()),
        "~" => VersionNameFilter::Contains(values.first().cloned().unwrap_or_default()),
        _ => VersionNameFilter::NotContains(values.first().cloned().unwrap_or_default()),
    })
}

fn version_query_order_display(key: &str, snake: &str) -> String {
    if snake == "id" {
        "ID".to_string()
    } else if matches!(snake, "created_at" | "created_on") {
        "Created on".to_string()
    } else if matches!(snake, "updated_at" | "updated_on") {
        "Updated on".to_string()
    } else {
        humanize(key)
    }
}

fn parse_version_collection_query(
    filters_raw: Option<&str>,
    sort_raw: Option<&str>,
    group_raw: Option<&str>,
) -> Result<(VersionFilterSet, Vec<ListOrder>, String, Option<String>), ApiError> {
    let parsed_filters = parse_version_filter_inputs(filters_raw)?;
    let sort_pairs = match sort_raw {
        Some(raw) => parse_sort_pairs(raw)?,
        None => Vec::new(),
    };
    let mut ordered_filters: Vec<VersionFilterInput> = Vec::new();
    for filter in parsed_filters {
        let normalized = camel_to_snake(&filter.key);
        ordered_filters.retain(|existing| camel_to_snake(&existing.key) != normalized);
        ordered_filters.push(filter);
    }
    let mut filter_set = VersionFilterSet::default();
    let mut errors: Vec<ApiError> = Vec::new();
    let mut normalized_filters: Vec<(String, String, Vec<String>)> = Vec::new();
    for filter in ordered_filters {
        let snake = camel_to_snake(&filter.key);
        let operator = filter.operator.as_deref();
        let key_v3: &str = match snake.as_str() {
            "status" => match validate_version_list_filter(
                "Status",
                operator,
                &filter.values,
                &["open", "locked", "closed"],
            ) {
                Ok(mapped) => {
                    filter_set.status = Some(mapped);
                    "status"
                }
                Err(error) => {
                    errors.push(error);
                    continue;
                }
            },
            "sharing" => match validate_version_list_filter(
                "Sharing",
                operator,
                &filter.values,
                &["none", "descendants", "hierarchy", "tree", "system"],
            ) {
                Ok(mapped) => {
                    filter_set.sharing = Some(mapped);
                    "sharing"
                }
                Err(error) => {
                    errors.push(error);
                    continue;
                }
            },
            "name" => match validate_version_name_filter(operator, &filter.values) {
                Ok(mapped) => {
                    filter_set.name = Some(mapped);
                    "name"
                }
                Err(error) => {
                    errors.push(error);
                    continue;
                }
            },
            _ => {
                errors.push(ApiError::invalid_query(format!(
                    "Filters {} filter does not exist.",
                    humanize(&filter.key)
                )));
                continue;
            }
        };
        normalized_filters.push((
            key_v3.to_string(),
            filter.operator.clone().unwrap_or_default(),
            filter.values,
        ));
    }
    let mut orders: Vec<ListOrder> = if sort_pairs.is_empty() {
        vec![ListOrder {
            column: "id",
            descending: true,
            parameter: None,
        }]
    } else {
        Vec::with_capacity(sort_pairs.len())
    };
    let mut normalized_sort: Vec<(String, String)> = Vec::new();
    for (key, direction) in sort_pairs {
        let snake = camel_to_snake(&key);
        let display = version_query_order_display(&key, &snake);
        match snake.as_str() {
            "id" | "name" => {
                let lower = direction.to_ascii_lowercase();
                match lower.as_str() {
                    "asc" | "desc" => {
                        let column = if snake == "id" { "id" } else { "name" };
                        orders.push(ListOrder {
                            column,
                            descending: lower == "desc",
                            parameter: None,
                        });
                        normalized_sort.push((column.to_string(), lower));
                    }
                    _ => errors.push(ApiError::invalid_query(format!(
                        "Orders {display} is not set to one of the allowed values."
                    ))),
                }
            }
            _ => {
                if let Some(id) = custom_field_dynamic_id(&snake) {
                    errors.push(ApiError::invalid_query(format!(
                        "Orders Cf {id} does not exist."
                    )));
                } else {
                    errors.push(ApiError::invalid_query(format!(
                        "Orders {display} does not exist."
                    )));
                }
            }
        }
    }
    let sort_json = if normalized_sort.is_empty() {
        None
    } else {
        Some(normalized_sort_json(&normalized_sort))
    };
    if let Some(group_by) = group_raw {
        let snake = camel_to_snake(group_by);
        let display = version_query_order_display(group_by, &snake);
        errors.push(ApiError::invalid_query(format!(
            "Group bys {display} does not exist."
        )));
    }
    if !errors.is_empty() {
        return Err(ApiError::multiple_errors(errors));
    }
    Ok((
        filter_set,
        orders,
        normalized_filters_json(&normalized_filters),
        sort_json,
    ))
}

fn parse_news_filters(raw: Option<&str>) -> Result<(NewsFilterSet, String), ApiError> {
    let parsed = parse_filter_list(raw)?;
    let mut set = NewsFilterSet::default();
    let mut normalized: Vec<(String, String, Vec<String>)> = Vec::new();
    for filter in parsed {
        let snake = camel_to_snake(&filter.key);
        let key_v3: &str = match snake.as_str() {
            "project" | "project_id" => {
                let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                if operator_valid && matches!(filter.operator.as_str(), "=" | "!") && !has_present {
                    errors.push("can't be blank.");
                }
                if operator_valid
                    && matches!(filter.operator.as_str(), "=" | "!")
                    && filter
                        .values
                        .iter()
                        .any(|value| value.parse::<i64>().is_err())
                {
                    errors.push("is not an integer.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters Project {}",
                        errors.join(" and ")
                    )));
                }
                let ids: Vec<i64> = filter
                    .values
                    .iter()
                    .filter_map(|value| value.parse::<i64>().ok())
                    .collect();
                let op = match filter.operator.as_str() {
                    "=" => MemberListOp::In,
                    "!" => MemberListOp::NotIn,
                    "*" => MemberListOp::Any,
                    _ => MemberListOp::None,
                };
                set.project = Some(MemberListFilter { op, ids });
                "project"
            }
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Filters {} filter does not exist.",
                    humanize(&filter.key)
                )))
            }
        };
        normalized.retain(|(key, _, _)| key != key_v3);
        normalized.push((key_v3.to_string(), filter.operator, filter.values));
    }
    Ok((set, normalized_filters_json(&normalized)))
}

fn parse_news_orders(raw: Option<&str>) -> Result<(Vec<ListOrder>, Option<String>), ApiError> {
    let default_orders = vec![ListOrder {
        column: "id",
        descending: true,
        parameter: None,
    }];
    let Some(raw) = raw else {
        return Ok((default_orders, None));
    };
    let pairs = parse_sort_pairs(raw)?;
    if pairs.is_empty() {
        return Ok((default_orders, None));
    }
    let mut orders = Vec::with_capacity(pairs.len());
    let mut normalized: Vec<(String, String)> = Vec::with_capacity(pairs.len());
    for (key, direction) in pairs {
        let snake = camel_to_snake(&key);
        let display = if snake == "id" {
            "ID".to_string()
        } else if matches!(snake.as_str(), "created_at" | "created_on") {
            "Created on".to_string()
        } else if matches!(snake.as_str(), "updated_at" | "updated_on") {
            "Updated on".to_string()
        } else {
            humanize(&key)
        };
        let column: &'static str = match snake.as_str() {
            "id" => "id",
            "created_at" => "created_at",
            "updated_at" => "updated_at",
            _ => {
                if let Some(id) = custom_field_dynamic_id(&snake) {
                    return Err(ApiError::invalid_query(format!(
                        "Orders Cf {id} does not exist."
                    )));
                }
                return Err(ApiError::invalid_query(format!(
                    "Orders {display} does not exist."
                )));
            }
        };
        let direction_lower = direction.to_ascii_lowercase();
        let descending = match direction_lower.as_str() {
            "asc" => false,
            "desc" => true,
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Orders {display} is not set to one of the allowed values."
                )))
            }
        };
        orders.push(ListOrder {
            column,
            descending,
            parameter: None,
        });
        let v3_name = match column {
            "created_at" => "createdAt",
            "updated_at" => "updatedAt",
            other => other,
        };
        normalized.push((v3_name.to_string(), direction_lower));
    }
    Ok((orders, Some(normalized_sort_json(&normalized))))
}

fn parse_query_list_filters(
    raw: Option<&str>,
    allowed_identifiers: &[String],
) -> Result<(QueryListFilters, String), ApiError> {
    let parsed = parse_filter_list(raw)?;
    let mut filters = QueryListFilters::default();
    let mut normalized: Vec<(String, String, Vec<String>)> = Vec::new();
    for filter in parsed {
        let snake = camel_to_snake(&filter.key);
        let key_v3: &str = match snake.as_str() {
            "project" | "project_id" => {
                let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let requires_value = matches!(filter.operator.as_str(), "=" | "!");
                let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                if operator_valid && requires_value && !has_present {
                    errors.push("can't be blank.");
                }
                if operator_valid
                    && requires_value
                    && filter
                        .values
                        .iter()
                        .any(|value| value.trim().parse::<i64>().is_err())
                {
                    errors.push("is not an integer.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters Project {}",
                        errors.join(" and ")
                    )));
                }
                let ids: Vec<i64> = filter
                    .values
                    .iter()
                    .filter_map(|value| value.trim().parse::<i64>().ok())
                    .collect();
                filters.project_id = Some(match filter.operator.as_str() {
                    "=" => QueryIntegerOptionalFilter::In(ids),
                    "!" => QueryIntegerOptionalFilter::NotIn(ids),
                    "*" => QueryIntegerOptionalFilter::Any,
                    _ => QueryIntegerOptionalFilter::None,
                });
                if snake == "project" {
                    "project"
                } else {
                    "project_id"
                }
            }
            "project_identifier" => {
                let operator_valid = matches!(filter.operator.as_str(), "=" | "!");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let present: Vec<&str> = filter
                    .values
                    .iter()
                    .map(String::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .collect();
                if matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
                    errors.push("can't be blank.");
                }
                let mut allowed_strings: Vec<String> = allowed_identifiers.to_vec();
                allowed_strings.push("-1".to_string());
                let mut unique: Vec<&str> = Vec::new();
                let mut values_valid = true;
                for value in &present {
                    if unique.contains(value) {
                        values_valid = false;
                    }
                    unique.push(value);
                    if !allowed_strings.iter().any(|allowed| allowed == value) {
                        values_valid = false;
                    }
                }
                if !values_valid {
                    errors.push("filter has invalid values.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters Project identifier {}",
                        errors.join(" and ")
                    )));
                }
                let values: Vec<String> = present.iter().map(|value| value.to_string()).collect();
                filters.project_identifier = Some(if filter.operator == "=" {
                    QueryIdentifierFilter::In(values)
                } else {
                    QueryIdentifierFilter::NotIn(values)
                });
                "projectIdentifier"
            }
            "updated_at" => {
                let operator_valid = matches!(filter.operator.as_str(), "=d" | "<>d" | ">d" | "<d");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                } else if filter.values.iter().all(|value| value.trim().is_empty()) {
                    errors.push("can't be blank.");
                } else {
                    for value in &filter.values {
                        let trimmed = value.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if !is_iso_date(trimmed) {
                            errors.push("is not a valid date time.");
                            break;
                        }
                    }
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters Updated on {}",
                        errors.join(" and ")
                    )));
                }
                let from_value = filter
                    .values
                    .first()
                    .map(|value| value.trim())
                    .filter(|value| !value.is_empty())
                    .map(str::to_string);
                let to_value = filter
                    .values
                    .get(1)
                    .map(|value| value.trim())
                    .filter(|value| !value.is_empty())
                    .map(str::to_string);
                match filter.operator.as_str() {
                    "=d" => {
                        let value = from_value.unwrap_or_default();
                        filters.updated_at_from = Some(value.clone());
                        filters.updated_at_to = Some(value);
                        filters.updated_at_to_end_of_day = true;
                    }
                    ">d" => filters.updated_at_from = from_value,
                    "<d" => {
                        filters.updated_at_to = from_value;
                        filters.updated_at_to_end_of_day = false;
                    }
                    "<>d" => {
                        filters.updated_at_from = from_value;
                        filters.updated_at_to = to_value;
                        filters.updated_at_to_end_of_day = false;
                    }
                    _ => {}
                }
                "updatedAt"
            }
            "id" => {
                let operator_valid = matches!(
                    filter.operator.as_str(),
                    "=" | "!" | ">=" | "<=" | "*" | "!*"
                );
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let requires_value = matches!(filter.operator.as_str(), "=" | "!" | ">=" | "<=");
                let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                if operator_valid && requires_value && !has_present {
                    errors.push("can't be blank.");
                }
                if operator_valid
                    && requires_value
                    && filter
                        .values
                        .iter()
                        .any(|value| value.trim().parse::<i64>().is_err())
                {
                    errors.push("is not an integer.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters Id {}",
                        errors.join(" and ")
                    )));
                }
                let nums: Vec<i64> = filter
                    .values
                    .iter()
                    .filter_map(|value| value.trim().parse::<i64>().ok())
                    .collect();
                filters.id = Some(match filter.operator.as_str() {
                    "=" => QueryIdFilter::In(nums),
                    "!" => QueryIdFilter::NotIn(nums),
                    ">=" => QueryIdFilter::GreaterOrEqual(*nums.first().unwrap_or(&0)),
                    "<=" => QueryIdFilter::LessOrEqual(*nums.first().unwrap_or(&0)),
                    "*" => QueryIdFilter::Any,
                    _ => QueryIdFilter::None,
                });
                "id"
            }
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Filters {} filter does not exist.",
                    humanize_phrase(&filter.key)
                )))
            }
        };
        normalized.retain(|(key, _, _)| key != key_v3);
        normalized.push((key_v3.to_string(), filter.operator, filter.values));
    }
    Ok((filters, normalized_filters_json(&normalized)))
}

fn member_present_values(values: &[String]) -> Vec<&str> {
    values
        .iter()
        .map(String::as_str)
        .filter(|value| !value.trim().is_empty())
        .collect()
}

fn parse_member_project_filter(filter: &ParsedFilter) -> Result<MemberProjectFilter, ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present = member_present_values(&filter.values);
    if operator_valid && matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
        errors.push("can't be blank.");
    }
    let global = filter.values.iter().any(|value| value == "global");
    if global {
        let all_digits = filter
            .values
            .iter()
            .filter(|value| value.as_str() != "global")
            .all(|value| {
                !value.is_empty() && value.chars().all(|character| character.is_ascii_digit())
            });
        if !all_digits {
            errors.push("is invalid.");
        }
    } else if operator_valid
        && matches!(filter.operator.as_str(), "=" | "!")
        && filter
            .values
            .iter()
            .any(|value| value.parse::<i64>().is_err())
    {
        errors.push("is not an integer.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters Project {}",
            errors.join(" and ")
        )));
    }
    let ids: Vec<i64> = filter
        .values
        .iter()
        .filter(|value| value.as_str() != "global")
        .filter_map(|value| value.parse::<i64>().ok())
        .collect();
    let op = match filter.operator.as_str() {
        "=" => MemberListOp::In,
        "!" => MemberListOp::NotIn,
        "*" => MemberListOp::Any,
        _ => MemberListOp::None,
    };
    Ok(MemberProjectFilter { op, ids, global })
}

fn parse_member_name_filter(filter: &ParsedFilter) -> Result<MemberNameFilter, ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "~" | "!~");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present = member_present_values(&filter.values);
    if operator_valid && present.is_empty() {
        errors.push("can't be blank.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters Name {}",
            errors.join(" and ")
        )));
    }
    let first = filter.values.first().cloned().unwrap_or_default();
    Ok(match filter.operator.as_str() {
        "=" => MemberNameFilter::Equals(filter.values.clone()),
        "!" => MemberNameFilter::NotEquals(filter.values.clone()),
        "~" => MemberNameFilter::Contains(first),
        _ => MemberNameFilter::NotContains(first),
    })
}

fn parse_member_any_name_filter(filter: &ParsedFilter) -> Result<MemberNameFilter, ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "~" | "**" | "!~");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present = member_present_values(&filter.values);
    if matches!(filter.operator.as_str(), "=" | "!" | "~" | "!~") && present.is_empty() {
        errors.push("can't be blank.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters Name attributes {}",
            errors.join(" and ")
        )));
    }
    let first = filter.values.first().cloned().unwrap_or_default();
    Ok(if filter.operator == "!~" {
        MemberNameFilter::NotContains(first)
    } else {
        MemberNameFilter::Contains(first)
    })
}

fn parse_member_status_filter(filter: &ParsedFilter) -> Result<MemberStatusFilter, ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=" | "!");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present = member_present_values(&filter.values);
    if operator_valid && present.is_empty() {
        errors.push("can't be blank.");
    }
    let allowed = ["active", "registered", "locked", "invited", "deleted", "-1"];
    let mut seen: Vec<&str> = Vec::new();
    let mut values_valid = true;
    for value in &present {
        if seen.contains(value) {
            values_valid = false;
        }
        seen.push(value);
        if !allowed.contains(value) {
            values_valid = false;
        }
    }
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters Status {}",
            errors.join(" and ")
        )));
    }
    let mut ids: Vec<i32> = Vec::new();
    let mut has_null = false;
    for value in &present {
        match *value {
            "active" => ids.push(1),
            "registered" => ids.push(2),
            "locked" => ids.push(3),
            "invited" => ids.push(4),
            "deleted" => ids.push(5),
            _ => has_null = true,
        }
    }
    Ok(MemberStatusFilter {
        negated: filter.operator == "!",
        ids,
        has_null,
    })
}

fn parse_member_blocked_filter(filter: &ParsedFilter) -> Result<bool, ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=" | "!");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present = member_present_values(&filter.values);
    if operator_valid && present.is_empty() {
        errors.push("can't be blank.");
    }
    let allowed = ["blocked", "-1"];
    let mut seen: Vec<&str> = Vec::new();
    let mut values_valid = true;
    for value in &present {
        if seen.contains(value) {
            values_valid = false;
        }
        seen.push(value);
        if !allowed.contains(value) {
            values_valid = false;
        }
    }
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters Blocked {}",
            errors.join(" and ")
        )));
    }
    Ok(filter.operator == "=")
}

fn parse_member_group_filter(
    label: &str,
    filter: &ParsedFilter,
    allowed_group_ids: &[i64],
) -> Result<MemberListFilter, ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present = member_present_values(&filter.values);
    if operator_valid && matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
        errors.push("can't be blank.");
    }
    let mut allowed_strings: Vec<String> = allowed_group_ids.iter().map(i64::to_string).collect();
    allowed_strings.push("-1".to_string());
    let mut seen: Vec<&str> = Vec::new();
    let mut values_valid = true;
    for value in &present {
        if seen.contains(value) {
            values_valid = false;
        }
        seen.push(value);
        if !allowed_strings.iter().any(|allowed| allowed == value) {
            values_valid = false;
        }
    }
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters {label} {}",
            errors.join(" and ")
        )));
    }
    let ids: Vec<i64> = present
        .iter()
        .filter_map(|value| value.parse::<i64>().ok())
        .collect();
    let op = match filter.operator.as_str() {
        "=" => MemberListOp::In,
        "!" => MemberListOp::NotIn,
        "*" => MemberListOp::Any,
        _ => MemberListOp::None,
    };
    Ok(MemberListFilter { op, ids })
}

fn parse_member_principal_filter(
    label: &str,
    filter: &ParsedFilter,
    allowed_principal_ids: &[i64],
    viewer_id: i64,
) -> Result<MemberListFilter, ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present = member_present_values(&filter.values);
    if operator_valid && matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
        errors.push("can't be blank.");
    }
    let mut allowed_strings: Vec<String> =
        allowed_principal_ids.iter().map(i64::to_string).collect();
    allowed_strings.push("me".to_string());
    allowed_strings.push("-1".to_string());
    let mut seen: Vec<&str> = Vec::new();
    let mut values_valid = true;
    for value in &present {
        if seen.contains(value) {
            values_valid = false;
        }
        seen.push(value);
        if !allowed_strings.iter().any(|allowed| allowed == value) {
            values_valid = false;
        }
    }
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters {label} {}",
            errors.join(" and ")
        )));
    }
    let ids: Vec<i64> = present
        .iter()
        .filter_map(|value| {
            let replaced = if *value == "me" {
                viewer_id.to_string()
            } else {
                (*value).to_string()
            };
            replaced.parse::<i64>().ok()
        })
        .collect();
    let op = match filter.operator.as_str() {
        "=" => MemberListOp::In,
        "!" => MemberListOp::NotIn,
        "*" => MemberListOp::Any,
        _ => MemberListOp::None,
    };
    Ok(MemberListFilter { op, ids })
}

fn parse_member_bool_filter(label: &str, filter: &ParsedFilter) -> Result<bool, ApiError> {
    let operator_valid = filter.operator == "=";
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present: Vec<&str> = filter
        .values
        .iter()
        .map(String::as_str)
        .filter(|value| !value.trim().is_empty())
        .collect();
    if matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
        errors.push("can't be blank.");
    }
    let mut unique: Vec<&str> = Vec::new();
    let mut values_valid = true;
    for value in &present {
        if unique.contains(value) {
            values_valid = false;
        }
        unique.push(value);
        if *value != "t" && *value != "f" {
            values_valid = false;
        }
    }
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if present.len() > 1 {
        errors.push("only one value allowed");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters {label} {}",
            errors.join(" and ")
        )));
    }
    Ok(present.as_slice() == ["t"])
}

fn parse_member_date_filter(
    label: &str,
    filter: &ParsedFilter,
) -> Result<(Option<String>, Option<String>, bool), ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=d" | "<>d" | ">d" | "<d");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    } else if filter.values.iter().all(|value| value.trim().is_empty()) {
        errors.push("can't be blank.");
    } else {
        for value in &filter.values {
            let trimmed = value.trim();
            if trimmed.is_empty() {
                continue;
            }
            if !is_iso_date(trimmed) {
                errors.push("is not a valid date time.");
                break;
            }
        }
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters {label} {}",
            errors.join(" and ")
        )));
    }
    let from_value = filter
        .values
        .first()
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    let to_value = filter
        .values
        .get(1)
        .map(|value| value.trim())
        .filter(|value| !value.is_empty())
        .map(str::to_string);
    match filter.operator.as_str() {
        "=d" => {
            let value = from_value.unwrap_or_default();
            Ok((Some(value.clone()), Some(value), true))
        }
        ">d" => Ok((from_value, None, false)),
        "<d" => Ok((None, from_value, false)),
        "<>d" => Ok((from_value, to_value, false)),
        _ => Ok((None, None, false)),
    }
}

fn parse_member_entity_type_filter(
    filter: &ParsedFilter,
) -> Result<MemberEntityTypeFilter, ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present: Vec<&str> = filter
        .values
        .iter()
        .map(String::as_str)
        .filter(|value| !value.trim().is_empty())
        .collect();
    if matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
        errors.push("can't be blank.");
    }
    let mut allowed: Vec<&str> = vec!["WorkPackage", "ProjectQuery", "-1"];
    let mut unique: Vec<&str> = Vec::new();
    let mut values_valid = true;
    for value in &present {
        if unique.contains(value) {
            values_valid = false;
        }
        unique.push(value);
        if !allowed.contains(value) {
            values_valid = false;
        }
    }
    allowed.clear();
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters Entity {}",
            errors.join(" and ")
        )));
    }
    let values: Vec<String> = present.iter().map(|value| value.to_string()).collect();
    Ok(match filter.operator.as_str() {
        "=" => MemberEntityTypeFilter::In(values),
        "!" => MemberEntityTypeFilter::NotIn(values),
        "*" => MemberEntityTypeFilter::Any,
        _ => MemberEntityTypeFilter::None,
    })
}

fn parse_member_entity_id_filter(filter: &ParsedFilter) -> Result<MemberEntityIdFilter, ApiError> {
    let operator_valid = matches!(
        filter.operator.as_str(),
        "=" | "!" | ">=" | "<=" | "*" | "!*"
    );
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let requires_value = matches!(filter.operator.as_str(), "=" | "!" | ">=" | "<=");
    let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
    if operator_valid && requires_value && !has_present {
        errors.push("can't be blank.");
    }
    if operator_valid
        && requires_value
        && filter
            .values
            .iter()
            .any(|value| value.trim().parse::<i64>().is_err())
    {
        errors.push("is not an integer.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters Entity {}",
            errors.join(" and ")
        )));
    }
    let nums: Vec<i64> = filter
        .values
        .iter()
        .filter_map(|value| value.trim().parse::<i64>().ok())
        .collect();
    Ok(match filter.operator.as_str() {
        "=" => MemberEntityIdFilter::In(nums),
        "!" => MemberEntityIdFilter::NotIn(nums),
        ">=" => MemberEntityIdFilter::GreaterOrEqual(*nums.first().unwrap_or(&0)),
        "<=" => MemberEntityIdFilter::LessOrEqual(*nums.first().unwrap_or(&0)),
        "*" => MemberEntityIdFilter::Any,
        _ => MemberEntityIdFilter::None,
    })
}

fn parse_member_role_filter(
    filter: &ParsedFilter,
    allowed_ids: &[i64],
) -> Result<MemberRoleFilter, ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present: Vec<&str> = filter
        .values
        .iter()
        .map(String::as_str)
        .filter(|value| !value.trim().is_empty())
        .collect();
    if matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
        errors.push("can't be blank.");
    }
    let mut allowed_strings: Vec<String> = allowed_ids.iter().map(i64::to_string).collect();
    allowed_strings.push("-1".to_string());
    let mut unique: Vec<&str> = Vec::new();
    let mut values_valid = true;
    for value in &present {
        if unique.contains(value) {
            values_valid = false;
        }
        unique.push(value);
        if !allowed_strings.iter().any(|allowed| allowed == value) {
            values_valid = false;
        }
    }
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters Role {}",
            errors.join(" and ")
        )));
    }
    let ids: Vec<i64> = present
        .iter()
        .filter_map(|value| value.parse::<i64>().ok())
        .collect();
    Ok(match filter.operator.as_str() {
        "=" => MemberRoleFilter::In(ids),
        "!" => MemberRoleFilter::NotIn(ids),
        "*" => MemberRoleFilter::Any,
        _ => MemberRoleFilter::None,
    })
}

fn parse_member_principal_type_filter(
    filter: &ParsedFilter,
) -> Result<MemberPrincipalTypeFilter, ApiError> {
    let operator_valid = matches!(filter.operator.as_str(), "=" | "!");
    let mut errors: Vec<&str> = Vec::new();
    if !operator_valid {
        errors.push("is not set to one of the allowed values.");
    }
    let present: Vec<&str> = filter
        .values
        .iter()
        .map(String::as_str)
        .filter(|value| !value.trim().is_empty())
        .collect();
    if matches!(filter.operator.as_str(), "=" | "!") && present.is_empty() {
        errors.push("can't be blank.");
    }
    let allowed = ["User", "Group", "PlaceholderUser", "-1"];
    let mut unique: Vec<&str> = Vec::new();
    let mut values_valid = true;
    for value in &present {
        if unique.contains(value) {
            values_valid = false;
        }
        unique.push(value);
        if !allowed.contains(value) {
            values_valid = false;
        }
    }
    if !values_valid {
        errors.push("filter has invalid values.");
    }
    if !errors.is_empty() {
        return Err(ApiError::invalid_query(format!(
            "Filters Member type {}",
            errors.join(" and ")
        )));
    }
    let values: Vec<String> = present.iter().map(|value| value.to_string()).collect();
    Ok(if filter.operator == "=" {
        MemberPrincipalTypeFilter::In(values)
    } else {
        MemberPrincipalTypeFilter::NotIn(values)
    })
}

fn parse_member_filters(
    raw: Option<&str>,
    role_ids: &[i64],
    group_ids: &[i64],
    principal_ids: &[i64],
    viewer_id: i64,
) -> Result<(MemberFilterSet, String), ApiError> {
    let parsed = parse_filter_list(raw)?;
    let mut set = MemberFilterSet::default();
    let mut normalized: Vec<(String, String, Vec<String>)> = Vec::new();
    for filter in parsed {
        let snake = camel_to_snake(&filter.key);
        let key_v3: &str = match snake.as_str() {
            "project" | "project_id" => {
                set.project = Some(parse_member_project_filter(&filter)?);
                "project"
            }
            "principal" | "principal_id" | "user" | "user_id" => {
                set.principal = Some(parse_member_principal_filter(
                    "User or group",
                    &filter,
                    principal_ids,
                    viewer_id,
                )?);
                "principal"
            }
            "name" => {
                set.name = Some(parse_member_name_filter(&filter)?);
                "name"
            }
            "any_name_attribute" => {
                set.any_name_attribute = Some(parse_member_any_name_filter(&filter)?);
                "anyNameAttribute"
            }
            "status" => {
                set.status = Some(parse_member_status_filter(&filter)?);
                "status"
            }
            "blocked" => {
                set.blocked = Some(parse_member_blocked_filter(&filter)?);
                "blocked"
            }
            "group" => {
                set.group = Some(parse_member_group_filter(
                    "Assignee's group",
                    &filter,
                    group_ids,
                )?);
                "group"
            }
            "group_hierarchy" => {
                set.group_hierarchy = Some(parse_member_group_filter(
                    "Assignee's group",
                    &filter,
                    group_ids,
                )?);
                "groupHierarchy"
            }
            "entity_type" => {
                set.entity_type = Some(parse_member_entity_type_filter(&filter)?);
                "entityType"
            }
            "entity" | "entity_id" => {
                set.entity_id = Some(parse_member_entity_id_filter(&filter)?);
                "entity"
            }
            "only_project_member" => {
                set.only_project_member =
                    Some(parse_member_bool_filter("Only project member", &filter)?);
                "onlyProjectMember"
            }
            "also_project_member" => {
                set.also_project_member =
                    Some(parse_member_bool_filter("Also project member", &filter)?);
                "alsoProjectMember"
            }
            "role" | "role_id" => {
                set.role = Some(parse_member_role_filter(&filter, role_ids)?);
                "role"
            }
            "principal_type" => {
                set.principal_type = Some(parse_member_principal_type_filter(&filter)?);
                "principalType"
            }
            "created_at" => {
                let (from, to, end_of_day) = parse_member_date_filter("Created on", &filter)?;
                set.created_at_from = from;
                set.created_at_to = to;
                set.created_at_end_of_day_upper = end_of_day;
                "createdAt"
            }
            "updated_at" => {
                let (from, to, end_of_day) = parse_member_date_filter("Updated on", &filter)?;
                set.updated_at_from = from;
                set.updated_at_to = to;
                set.updated_at_end_of_day_upper = end_of_day;
                "updatedAt"
            }
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Filters {} filter does not exist.",
                    humanize(&filter.key)
                )))
            }
        };
        normalized.retain(|(key, _, _)| key != key_v3);
        normalized.push((key_v3.to_string(), filter.operator, filter.values));
    }
    Ok((set, normalized_filters_json(&normalized)))
}

fn parse_member_orders(raw: Option<&str>) -> Result<(Vec<ListOrder>, Option<String>), ApiError> {
    let default_orders = vec![ListOrder {
        column: "id",
        descending: true,
        parameter: None,
    }];
    let Some(raw) = raw else {
        return Ok((default_orders, None));
    };
    let pairs = parse_sort_pairs(raw)?;
    if pairs.is_empty() {
        return Ok((default_orders, None));
    }
    let mut orders = Vec::with_capacity(pairs.len());
    let mut normalized: Vec<(String, String)> = Vec::with_capacity(pairs.len());
    for (key, direction) in pairs {
        let snake = camel_to_snake(&key);
        let display = if snake == "id" {
            "ID".to_string()
        } else {
            humanize(&key)
        };
        let column: &'static str = match snake.as_str() {
            "id" => "id",
            "created_at" => "created_at",
            "updated_at" => "updated_at",
            "name" => "name",
            "mail" => "mail",
            "status" => "status",
            _ => {
                if let Some(id) = custom_field_dynamic_id(&snake) {
                    return Err(ApiError::invalid_query(format!(
                        "Orders Cf {id} does not exist."
                    )));
                }
                return Err(ApiError::invalid_query(format!(
                    "Orders {display} does not exist."
                )));
            }
        };
        let direction_lower = direction.to_ascii_lowercase();
        let descending = match direction_lower.as_str() {
            "asc" => false,
            "desc" => true,
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Orders {display} is not set to one of the allowed values."
                )))
            }
        };
        orders.push(ListOrder {
            column,
            descending,
            parameter: None,
        });
        let v3_name = match column {
            "created_at" => "createdAt",
            "updated_at" => "updatedAt",
            "mail" => "email",
            other => other,
        };
        normalized.push((v3_name.to_string(), direction_lower));
    }
    Ok((orders, Some(normalized_sort_json(&normalized))))
}

fn parse_recurring_meeting_filters(
    raw: Option<&str>,
) -> Result<(RecurringMeetingFilterSet, String), ApiError> {
    let parsed = parse_filter_list(raw)?;
    let mut set = RecurringMeetingFilterSet::default();
    let mut normalized: Vec<(String, String, Vec<String>)> = Vec::new();
    for filter in parsed {
        let snake = camel_to_snake(&filter.key);
        let key_v3: &str = match snake.as_str() {
            "project" | "project_id" => {
                let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                if operator_valid && matches!(filter.operator.as_str(), "=" | "!") && !has_present {
                    errors.push("can't be blank.");
                }
                if operator_valid
                    && matches!(filter.operator.as_str(), "=" | "!")
                    && filter
                        .values
                        .iter()
                        .any(|value| value.parse::<i64>().is_err())
                {
                    errors.push("is not an integer.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters Project {}",
                        errors.join(" and ")
                    )));
                }
                let ids: Vec<i64> = filter
                    .values
                    .iter()
                    .filter_map(|value| value.parse::<i64>().ok())
                    .collect();
                let op = match filter.operator.as_str() {
                    "=" => MemberListOp::In,
                    "!" => MemberListOp::NotIn,
                    "*" => MemberListOp::Any,
                    _ => MemberListOp::None,
                };
                set.project = Some(MemberListFilter { op, ids });
                "project"
            }
            "author" | "author_id" => {
                let operator_valid = filter.operator == "=";
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                if matches!(filter.operator.as_str(), "=" | "!") && !has_present {
                    errors.push("can't be blank.");
                }
                if matches!(filter.operator.as_str(), "=" | "!")
                    && filter
                        .values
                        .iter()
                        .any(|value| value.parse::<i64>().is_err())
                {
                    errors.push("is not an integer.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters Author {}",
                        errors.join(" and ")
                    )));
                }
                let ids: Vec<i64> = filter
                    .values
                    .iter()
                    .filter_map(|value| value.parse::<i64>().ok())
                    .collect();
                set.author_ids = Some(ids);
                "author"
            }
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Filters {} filter does not exist.",
                    humanize(&filter.key)
                )))
            }
        };
        normalized.retain(|(key, _, _)| key != key_v3);
        normalized.push((key_v3.to_string(), filter.operator, filter.values));
    }
    Ok((set, normalized_filters_json(&normalized)))
}

fn parse_recurring_meeting_orders(
    raw: Option<&str>,
) -> Result<(Vec<ListOrder>, Option<String>), ApiError> {
    let default_orders = vec![
        ListOrder {
            column: "start_time",
            descending: false,
            parameter: None,
        },
        ListOrder {
            column: "id",
            descending: false,
            parameter: None,
        },
    ];
    let Some(raw) = raw else {
        return Ok((default_orders, None));
    };
    let pairs = parse_sort_pairs(raw)?;
    if pairs.is_empty() {
        return Ok((default_orders, None));
    }
    let mut orders = Vec::with_capacity(pairs.len());
    let mut normalized: Vec<(String, String)> = Vec::with_capacity(pairs.len());
    for (key, direction) in pairs {
        let snake = camel_to_snake(&key);
        let display = if snake == "id" {
            "ID".to_string()
        } else if snake == "start_time" {
            "Start time".to_string()
        } else if matches!(snake.as_str(), "created_at" | "created_on") {
            "Created on".to_string()
        } else {
            humanize(&key)
        };
        let column: &'static str = match snake.as_str() {
            "id" => "id",
            "start_time" => "start_time",
            "created_at" => "created_at",
            _ => {
                if let Some(id) = custom_field_dynamic_id(&snake) {
                    return Err(ApiError::invalid_query(format!(
                        "Orders Cf {id} does not exist."
                    )));
                }
                return Err(ApiError::invalid_query(format!(
                    "Orders {display} does not exist."
                )));
            }
        };
        let direction_lower = direction.to_ascii_lowercase();
        let descending = match direction_lower.as_str() {
            "asc" => false,
            "desc" => true,
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Orders {display} is not set to one of the allowed values."
                )))
            }
        };
        orders.push(ListOrder {
            column,
            descending,
            parameter: None,
        });
        let v3_name = match column {
            "start_time" => "startTime",
            "created_at" => "createdAt",
            other => other,
        };
        normalized.push((v3_name.to_string(), direction_lower));
    }
    Ok((orders, Some(normalized_sort_json(&normalized))))
}

fn parse_day_filter_date(raw: &str) -> Option<(i32, u32, u32)> {
    let parts: Vec<&str> = raw.split('-').collect();
    if parts.len() != 3 {
        return None;
    }
    let year: i32 = parts[0].parse().ok()?;
    let month: u32 = parts[1].parse().ok()?;
    let day: u32 = parts[2].parse().ok()?;
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) || day == 0 {
        return None;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return None,
    };
    if day > max_day {
        return None;
    }
    Some((year, month, day))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ApiFilterOperator {
    Missing,
    Text(String),
    NonString,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NotificationFilterKind {
    Id,
    Project,
    Reason,
    ReadIan,
    ResourceId,
    ResourceType,
    Unknown,
}

struct ApiRawFilter {
    key: String,
    operator: ApiFilterOperator,
    values: Vec<String>,
}

struct NotificationFilterEntry {
    resolved: String,
    kind: NotificationFilterKind,
    canonical_v3: &'static str,
    label: String,
    operator: ApiFilterOperator,
    values: Vec<String>,
}

struct ApiOrderEntry {
    attribute: String,
    direction: String,
}

const NOTIFICATION_FILTER_KEYS: [&str; 6] = [
    "id",
    "project_id",
    "reason",
    "read_ian",
    "resource_id",
    "resource_type",
];

const NOTIFICATION_REASON_KEYS: [&str; 13] = [
    "mentioned",
    "assigned",
    "watched",
    "subscribed",
    "commented",
    "created",
    "processed",
    "prioritized",
    "scheduled",
    "responsible",
    "shared",
    "reminder",
    "dateAlert",
];

const NOTIFICATION_REASON_ALLOWED: [&str; 14] = [
    "mentioned",
    "assigned",
    "watched",
    "subscribed",
    "commented",
    "created",
    "processed",
    "prioritized",
    "scheduled",
    "responsible",
    "shared",
    "reminder",
    "dateAlert",
    "-1",
];

fn parse_api_filter_items(raw: Option<&str>) -> Result<Vec<ApiRawFilter>, ApiError> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let malformed =
        || ApiError::invalid_query("The query parameter 'filters' is missing or malformed.");
    let items: Vec<Box<serde_json::value::RawValue>> =
        serde_json::from_str(raw).map_err(|_| malformed())?;
    let mut parsed = Vec::with_capacity(items.len());
    for item in items {
        let text = item.get().trim();
        if !text.starts_with('{') {
            return Err(malformed());
        }
        let Some((key, spec_raw)) = first_json_object_entry(text) else {
            return Err(malformed());
        };
        let spec: serde_json::Value = serde_json::from_str(spec_raw).map_err(|_| malformed())?;
        let Some(spec) = spec.as_object() else {
            return Err(malformed());
        };
        let operator = match spec.get("operator") {
            None | Some(serde_json::Value::Null) => ApiFilterOperator::Missing,
            Some(serde_json::Value::String(text)) => ApiFilterOperator::Text(text.clone()),
            Some(_) => ApiFilterOperator::NonString,
        };
        let values = notification_filter_values(spec.get("values"));
        parsed.push(ApiRawFilter {
            key,
            operator,
            values,
        });
    }
    Ok(parsed)
}

fn skip_json_whitespace(bytes: &[u8], mut index: usize) -> usize {
    while index < bytes.len() && matches!(bytes[index], b' ' | b'\t' | b'\r' | b'\n') {
        index += 1;
    }
    index
}

fn scan_json_string_end(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut index = start + 1;
    let mut escaped = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == b'"' {
            return Some(index + 1);
        }
        index += 1;
    }
    None
}

fn scan_json_value_end(bytes: &[u8], start: usize) -> Option<usize> {
    let first = *bytes.get(start)?;
    match first {
        b'"' => scan_json_string_end(bytes, start),
        b'{' | b'[' => {
            let mut depth = 0_i32;
            let mut index = start;
            while index < bytes.len() {
                match bytes[index] {
                    b'"' => index = scan_json_string_end(bytes, index)?,
                    b'{' | b'[' => {
                        depth += 1;
                        index += 1;
                    }
                    b'}' | b']' => {
                        depth -= 1;
                        index += 1;
                        if depth == 0 {
                            return Some(index);
                        }
                    }
                    _ => index += 1,
                }
            }
            None
        }
        _ => {
            let mut index = start;
            while index < bytes.len()
                && !matches!(
                    bytes[index],
                    b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n'
                )
            {
                index += 1;
            }
            if index == start {
                None
            } else {
                Some(index)
            }
        }
    }
}

fn first_json_object_entry(raw: &str) -> Option<(String, &str)> {
    let bytes = raw.as_bytes();
    let mut index = skip_json_whitespace(bytes, 0);
    if bytes.get(index) != Some(&b'{') {
        return None;
    }
    index = skip_json_whitespace(bytes, index + 1);
    if bytes.get(index) == Some(&b'}') {
        return None;
    }
    let key_start = index;
    let key_end = scan_json_string_end(bytes, key_start)?;
    index = skip_json_whitespace(bytes, key_end);
    if bytes.get(index) != Some(&b':') {
        return None;
    }
    index = skip_json_whitespace(bytes, index + 1);
    let value_start = index;
    let value_end = scan_json_value_end(bytes, value_start)?;
    let key: String = serde_json::from_str(&raw[key_start..key_end]).ok()?;
    Some((key, &raw[value_start..value_end]))
}

fn ruby_json_inspect(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "nil".to_string(),
        serde_json::Value::Bool(value) => value.to_string(),
        serde_json::Value::Number(number) => number.to_string(),
        serde_json::Value::String(text) => {
            serde_json::to_string(text).unwrap_or_else(|_| format!("\"{text}\""))
        }
        serde_json::Value::Array(items) => {
            let inner = items
                .iter()
                .map(ruby_json_inspect)
                .collect::<Vec<_>>()
                .join(", ");
            format!("[{inner}]")
        }
        serde_json::Value::Object(map) => {
            let inner = map
                .iter()
                .map(|(key, value)| {
                    format!(
                        "{} => {}",
                        ruby_json_inspect(&serde_json::Value::String(key.clone())),
                        ruby_json_inspect(value)
                    )
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("{{{inner}}}")
        }
    }
}

fn ruby_json_to_s(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => String::new(),
        serde_json::Value::Bool(value) => value.to_string(),
        serde_json::Value::Number(number) => number.to_string(),
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(_) | serde_json::Value::Object(_) => ruby_json_inspect(value),
    }
}

fn notification_filter_values(value: Option<&serde_json::Value>) -> Vec<String> {
    match value {
        None | Some(serde_json::Value::Null) => Vec::new(),
        Some(serde_json::Value::Array(items)) => items.iter().map(ruby_json_to_s).collect(),
        Some(serde_json::Value::Object(map)) => {
            if map.is_empty() {
                Vec::new()
            } else {
                map.iter()
                    .map(|(key, value)| {
                        let pair = serde_json::Value::Array(vec![
                            serde_json::Value::String(key.clone()),
                            value.clone(),
                        ]);
                        ruby_json_inspect(&pair)
                    })
                    .collect()
            }
        }
        Some(scalar) => vec![ruby_json_to_s(scalar)],
    }
}

fn rails_underscore(name: &str) -> String {
    let replaced = name.replace("::", "/");
    let chars: Vec<char> = replaced.chars().collect();
    let mut pass1 = String::with_capacity(replaced.len() + 4);
    let mut index = 0;
    while index < chars.len() {
        if chars[index].is_ascii_uppercase() {
            let start = index;
            while index < chars.len() && chars[index].is_ascii_uppercase() {
                index += 1;
            }
            let run_len = index - start;
            if run_len >= 2 && index < chars.len() && chars[index].is_ascii_lowercase() {
                for ch in &chars[start..index - 1] {
                    pass1.push(*ch);
                }
                pass1.push('_');
                pass1.push(chars[index - 1]);
            } else {
                for ch in &chars[start..index] {
                    pass1.push(*ch);
                }
            }
        } else {
            pass1.push(chars[index]);
            index += 1;
        }
    }
    let mut pass2 = String::with_capacity(pass1.len() + 4);
    let mut previous: Option<char> = None;
    for ch in pass1.chars() {
        if ch.is_ascii_uppercase() {
            if let Some(prev) = previous {
                if prev.is_ascii_lowercase() || prev.is_ascii_digit() {
                    pass2.push('_');
                }
            }
        }
        pass2.push(ch);
        previous = Some(ch);
    }
    pass2.replace('-', "_").to_ascii_lowercase()
}

fn attribute_underscore(name: &str) -> String {
    let underscored = rails_underscore(name);
    let chars: Vec<char> = underscored.chars().collect();
    let mut with_digits = String::with_capacity(underscored.len() + 2);
    for (index, ch) in chars.iter().enumerate() {
        if ch.is_ascii_digit() && index > 0 && chars[index - 1].is_ascii_lowercase() {
            with_digits.push('_');
        }
        with_digits.push(*ch);
    }
    if let Some(rest) = with_digits.strip_prefix("custom_field_") {
        if !rest.is_empty() && rest.chars().all(|ch| ch.is_ascii_digit()) {
            return format!("cf_{rest}");
        }
    }
    with_digits
}

fn rails_humanize(name: &str) -> String {
    let mut attr = name.to_string();
    if let Some(stripped) = attr.strip_suffix("_id") {
        attr = stripped.to_string();
    }
    let replaced = attr.replace('_', " ");
    let trimmed = replaced.trim_start_matches(|ch: char| !ch.is_alphanumeric());
    let lowered = trimmed.to_ascii_lowercase();
    let mut chars = lowered.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

fn resolve_notification_filter_key(key: &str) -> (String, NotificationFilterKind) {
    let snake = attribute_underscore(key);
    let resolved = if let Some(name) = snake.strip_suffix("_id") {
        if NOTIFICATION_FILTER_KEYS.contains(&snake.as_str()) {
            snake.clone()
        } else {
            let plural = format!("{snake}s");
            if NOTIFICATION_FILTER_KEYS.contains(&plural.as_str()) {
                plural
            } else {
                name.to_string()
            }
        }
    } else {
        let id_name = format!("{snake}_id");
        if NOTIFICATION_FILTER_KEYS.contains(&id_name.as_str()) {
            id_name
        } else {
            let plural = format!("{id_name}s");
            if NOTIFICATION_FILTER_KEYS.contains(&plural.as_str()) {
                plural
            } else {
                snake.clone()
            }
        }
    };
    let kind = match resolved.as_str() {
        "id" => NotificationFilterKind::Id,
        "project_id" => NotificationFilterKind::Project,
        "reason" => NotificationFilterKind::Reason,
        "read_ian" => NotificationFilterKind::ReadIan,
        "resource_id" => NotificationFilterKind::ResourceId,
        "resource_type" => NotificationFilterKind::ResourceType,
        _ => NotificationFilterKind::Unknown,
    };
    (resolved, kind)
}

fn notification_filter_canonical(kind: NotificationFilterKind) -> &'static str {
    match kind {
        NotificationFilterKind::Id => "id",
        NotificationFilterKind::Project => "project",
        NotificationFilterKind::Reason => "reason",
        NotificationFilterKind::ReadIan => "readIan",
        NotificationFilterKind::ResourceId => "resource",
        NotificationFilterKind::ResourceType => "resourceType",
        NotificationFilterKind::Unknown => "",
    }
}

fn notification_filter_label(resolved: &str, kind: NotificationFilterKind) -> String {
    match kind {
        NotificationFilterKind::Id => "Id".to_string(),
        NotificationFilterKind::Project => "Project".to_string(),
        NotificationFilterKind::Reason => "Reason".to_string(),
        NotificationFilterKind::ReadIan => "Read in-app".to_string(),
        NotificationFilterKind::ResourceId => "Resource".to_string(),
        NotificationFilterKind::ResourceType => "Resource type".to_string(),
        NotificationFilterKind::Unknown => rails_humanize(resolved),
    }
}

fn resolve_notification_filters(raw_filters: Vec<ApiRawFilter>) -> Vec<NotificationFilterEntry> {
    let mut filters: Vec<NotificationFilterEntry> = Vec::new();
    for raw in raw_filters {
        let (resolved, kind) = resolve_notification_filter_key(&raw.key);
        let entry = NotificationFilterEntry {
            resolved: resolved.clone(),
            kind,
            canonical_v3: notification_filter_canonical(kind),
            label: notification_filter_label(&resolved, kind),
            operator: raw.operator,
            values: raw.values,
        };
        filters.retain(|existing| existing.resolved != resolved);
        filters.push(entry);
    }
    filters
}

fn parse_api_order_items(raw: Option<&str>) -> Result<Vec<ApiOrderEntry>, ApiError> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let pairs = parse_sort_pairs(raw)?;
    let mut orders: Vec<ApiOrderEntry> = Vec::with_capacity(pairs.len());
    for (key, direction) in pairs {
        let attribute = attribute_underscore(&key);
        let direction_lower = direction.to_ascii_lowercase();
        if let Some(existing) = orders.iter_mut().find(|entry| entry.attribute == attribute) {
            existing.direction = direction_lower;
        } else {
            orders.push(ApiOrderEntry {
                attribute,
                direction: direction_lower,
            });
        }
    }
    Ok(orders)
}

fn notification_order_known(attribute: &str) -> bool {
    matches!(
        attribute,
        "id" | "created_at" | "updated_at" | "project" | "reason" | "read_ian"
    )
}

fn notification_order_canonical(attribute: &str) -> &'static str {
    match attribute {
        "id" => "id",
        "created_at" => "createdAt",
        "updated_at" => "updatedAt",
        "project" => "project",
        "reason" => "reason",
        "read_ian" => "readIan",
        _ => "",
    }
}

fn notification_order_display(attribute: &str) -> String {
    match attribute {
        "id" => "ID".to_string(),
        "created_at" => "Created on".to_string(),
        "updated_at" => "Updated on".to_string(),
        "project" => "Project".to_string(),
        "reason" => "Reason".to_string(),
        "read_ian" => "Read ian".to_string(),
        _ => rails_humanize(attribute),
    }
}

fn notification_value_blank(value: &str) -> bool {
    value.trim().is_empty()
}

fn notification_list_values_invalid(values: &[&str], allowed: &[&str]) -> bool {
    let mut seen: Vec<&str> = Vec::new();
    for value in values {
        if seen.contains(value) || !allowed.contains(value) {
            return true;
        }
        seen.push(value);
    }
    false
}

fn ruby_integer_digits_valid(digits: &str, radix: u32) -> bool {
    if digits.is_empty() {
        return false;
    }
    let mut previous_underscore = true;
    let mut saw_digit = false;
    for ch in digits.chars() {
        if ch == '_' {
            if previous_underscore {
                return false;
            }
            previous_underscore = true;
        } else if ch.is_digit(radix) {
            saw_digit = true;
            previous_underscore = false;
        } else {
            return false;
        }
    }
    saw_digit && !previous_underscore
}

fn ruby_integer_valid(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    let unsigned = match trimmed.as_bytes()[0] {
        b'+' | b'-' => &trimmed[1..],
        _ => trimmed,
    };
    if unsigned.is_empty() {
        return false;
    }
    if let Some(rest) = unsigned
        .strip_prefix("0x")
        .or_else(|| unsigned.strip_prefix("0X"))
    {
        return ruby_integer_digits_valid(rest, 16);
    }
    if let Some(rest) = unsigned
        .strip_prefix("0b")
        .or_else(|| unsigned.strip_prefix("0B"))
    {
        return ruby_integer_digits_valid(rest, 2);
    }
    if let Some(rest) = unsigned
        .strip_prefix("0o")
        .or_else(|| unsigned.strip_prefix("0O"))
    {
        return ruby_integer_digits_valid(rest, 8);
    }
    if let Some(rest) = unsigned
        .strip_prefix("0d")
        .or_else(|| unsigned.strip_prefix("0D"))
    {
        return ruby_integer_digits_valid(rest, 10);
    }
    if unsigned.starts_with('0') && unsigned.len() > 1 {
        return ruby_integer_digits_valid(unsigned, 8);
    }
    ruby_integer_digits_valid(unsigned, 10)
}

fn validate_notification_query(
    filters: &[NotificationFilterEntry],
    orders: &[ApiOrderEntry],
    visible_work_package_ids: &[String],
) -> Result<(String, Option<String>), ApiError> {
    let mut errors: Vec<String> = Vec::new();
    for filter in filters {
        if matches!(filter.kind, NotificationFilterKind::Unknown) {
            errors.push(format!("Filters {} filter does not exist.", filter.label));
            continue;
        }
        let mut messages: Vec<&str> = Vec::new();
        let operator_text = match &filter.operator {
            ApiFilterOperator::Text(text) => Some(text.as_str()),
            ApiFilterOperator::Missing => None,
            ApiFilterOperator::NonString => return Err(ApiError::internal()),
        };
        let allowed_operators: &[&str] = match filter.kind {
            NotificationFilterKind::Project => &["=", "!", "*", "!*"],
            _ => &["=", "!"],
        };
        let operator_valid = operator_text
            .map(|operator| allowed_operators.contains(&operator))
            .unwrap_or(false);
        if !operator_valid {
            messages.push("is not set to one of the allowed values.");
        }
        let requires_value = operator_valid && matches!(operator_text, Some("=") | Some("!"));
        let present_values: Vec<&str> = filter
            .values
            .iter()
            .map(String::as_str)
            .filter(|value| !notification_value_blank(value))
            .collect();
        if requires_value && present_values.is_empty() {
            messages.push("can't be blank.");
        }
        match filter.kind {
            NotificationFilterKind::Project => {
                if requires_value && filter.values.iter().any(|value| !ruby_integer_valid(value)) {
                    messages.push("is not an integer.");
                }
            }
            NotificationFilterKind::ReadIan => {
                if notification_list_values_invalid(&present_values, &["t", "f", "-1"]) {
                    messages.push("filter has invalid values.");
                }
                if present_values.len() > 1 {
                    messages.push("only one value allowed");
                }
            }
            NotificationFilterKind::Id => {
                if notification_list_values_invalid(&present_values, &["-1"]) {
                    messages.push("filter has invalid values.");
                }
            }
            NotificationFilterKind::Reason => {
                if notification_list_values_invalid(&present_values, &NOTIFICATION_REASON_ALLOWED) {
                    messages.push("filter has invalid values.");
                }
            }
            NotificationFilterKind::ResourceType => {
                if notification_list_values_invalid(&present_values, &["WorkPackage", "-1"]) {
                    messages.push("filter has invalid values.");
                }
            }
            NotificationFilterKind::ResourceId => {
                let mut allowed: Vec<&str> = visible_work_package_ids
                    .iter()
                    .map(String::as_str)
                    .collect();
                allowed.push("-1");
                if notification_list_values_invalid(&present_values, &allowed) {
                    messages.push("filter has invalid values.");
                }
            }
            NotificationFilterKind::Unknown => {}
        }
        if !messages.is_empty() {
            errors.push(format!(
                "Filters {} {}",
                filter.label,
                messages.join(" and ")
            ));
        }
    }
    for order in orders {
        let direction_valid = matches!(order.direction.as_str(), "asc" | "desc");
        let known = notification_order_known(&order.attribute);
        let mut messages: Vec<&str> = Vec::new();
        if !direction_valid {
            messages.push("is not set to one of the allowed values.");
        }
        if !known {
            messages.push("does not exist.");
        }
        if !messages.is_empty() {
            errors.push(format!(
                "Orders {} {}",
                notification_order_display(&order.attribute),
                messages.join(" and ")
            ));
        }
    }
    if errors.len() == 1 {
        return Err(ApiError::invalid_query(errors.remove(0)));
    }
    if errors.len() > 1 {
        return Err(ApiError::multiple_errors(
            errors.into_iter().map(ApiError::invalid_query).collect(),
        ));
    }
    let mut normalized_filters: Vec<(String, String, Vec<String>)> =
        Vec::with_capacity(filters.len());
    for filter in filters {
        if let ApiFilterOperator::Text(operator) = &filter.operator {
            normalized_filters.push((
                filter.canonical_v3.to_string(),
                operator.clone(),
                filter.values.clone(),
            ));
        }
    }
    let filters_json = normalized_filters_json(&normalized_filters);
    let sort_json = if orders.is_empty() {
        None
    } else {
        let normalized_orders: Vec<(String, String)> = orders
            .iter()
            .map(|order| {
                (
                    notification_order_canonical(&order.attribute).to_string(),
                    order.direction.clone(),
                )
            })
            .collect();
        Some(normalized_sort_json(&normalized_orders))
    };
    Ok((filters_json, sort_json))
}

fn ensure_notification_runtime_filters(
    filters: &[NotificationFilterEntry],
) -> Result<(), ApiError> {
    for filter in filters {
        let ApiFilterOperator::Text(operator) = &filter.operator else {
            continue;
        };
        match filter.kind {
            NotificationFilterKind::Reason => {
                if filter
                    .values
                    .iter()
                    .any(|value| !NOTIFICATION_REASON_KEYS.contains(&value.as_str()))
                {
                    return Err(ApiError::internal());
                }
            }
            NotificationFilterKind::ReadIan => {
                let valid = match operator.as_str() {
                    "=" => {
                        filter.values.len() == 1 && matches!(filter.values[0].as_str(), "t" | "f")
                    }
                    "!" => filter.values.len() == 1,
                    _ => true,
                };
                if !valid {
                    return Err(ApiError::internal());
                }
            }
            NotificationFilterKind::Id | NotificationFilterKind::ResourceId => {
                if filter
                    .values
                    .iter()
                    .any(|value| notification_value_blank(value))
                {
                    return Err(ApiError::internal());
                }
            }
            NotificationFilterKind::Project
            | NotificationFilterKind::ResourceType
            | NotificationFilterKind::Unknown => {}
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlaceholderFilterKind {
    Name,
    AnyNameAttribute,
    Group,
    Status,
    HasUserFilter,
    Unknown,
}

struct PlaceholderFilterEntry {
    resolved: String,
    kind: PlaceholderFilterKind,
    canonical_v3: &'static str,
    label: String,
    operator: ApiFilterOperator,
    values: Vec<String>,
}

const PLACEHOLDER_FILTER_KEYS: [&str; 5] = [
    "name",
    "any_name_attribute",
    "group",
    "status",
    "has_user_filter",
];

const PLACEHOLDER_STATUS_VALUES: [&str; 6] =
    ["active", "registered", "locked", "invited", "deleted", "-1"];

fn resolve_placeholder_filter_key(key: &str) -> (String, PlaceholderFilterKind) {
    let snake = attribute_underscore(key);
    let resolved = if let Some(name) = snake.strip_suffix("_id") {
        if PLACEHOLDER_FILTER_KEYS.contains(&snake.as_str()) {
            snake.clone()
        } else {
            let plural = format!("{snake}s");
            if PLACEHOLDER_FILTER_KEYS.contains(&plural.as_str()) {
                plural
            } else {
                name.to_string()
            }
        }
    } else {
        let id_name = format!("{snake}_id");
        if PLACEHOLDER_FILTER_KEYS.contains(&id_name.as_str()) {
            id_name
        } else {
            let plural = format!("{id_name}s");
            if PLACEHOLDER_FILTER_KEYS.contains(&plural.as_str()) {
                plural
            } else {
                snake.clone()
            }
        }
    };
    let kind = match resolved.as_str() {
        "name" => PlaceholderFilterKind::Name,
        "any_name_attribute" => PlaceholderFilterKind::AnyNameAttribute,
        "group" => PlaceholderFilterKind::Group,
        "status" => PlaceholderFilterKind::Status,
        "has_user_filter" => PlaceholderFilterKind::HasUserFilter,
        _ => PlaceholderFilterKind::Unknown,
    };
    (resolved, kind)
}

fn placeholder_filter_canonical(kind: PlaceholderFilterKind) -> &'static str {
    match kind {
        PlaceholderFilterKind::Name => "name",
        PlaceholderFilterKind::AnyNameAttribute => "anyNameAttribute",
        PlaceholderFilterKind::Group => "group",
        PlaceholderFilterKind::Status => "status",
        PlaceholderFilterKind::HasUserFilter => "hasUserFilter",
        PlaceholderFilterKind::Unknown => "",
    }
}

fn placeholder_filter_label(resolved: &str, kind: PlaceholderFilterKind) -> String {
    match kind {
        PlaceholderFilterKind::Name => "Name".to_string(),
        PlaceholderFilterKind::AnyNameAttribute => "Name attributes".to_string(),
        PlaceholderFilterKind::Group => "Group".to_string(),
        PlaceholderFilterKind::Status => "Status".to_string(),
        PlaceholderFilterKind::HasUserFilter => "Criteria".to_string(),
        PlaceholderFilterKind::Unknown => rails_humanize(resolved),
    }
}

fn resolve_placeholder_filters(raw_filters: Vec<ApiRawFilter>) -> Vec<PlaceholderFilterEntry> {
    let mut filters: Vec<PlaceholderFilterEntry> = Vec::new();
    for raw in raw_filters {
        let (resolved, kind) = resolve_placeholder_filter_key(&raw.key);
        let entry = PlaceholderFilterEntry {
            resolved: resolved.clone(),
            kind,
            canonical_v3: placeholder_filter_canonical(kind),
            label: placeholder_filter_label(&resolved, kind),
            operator: raw.operator,
            values: raw.values,
        };
        filters.retain(|existing| existing.resolved != resolved);
        filters.push(entry);
    }
    filters
}

fn placeholder_order_known(attribute: &str) -> bool {
    matches!(
        attribute,
        "id" | "name" | "created_at" | "updated_at" | "group"
    )
}

fn placeholder_order_canonical(attribute: &str) -> &'static str {
    match attribute {
        "id" => "id",
        "name" => "name",
        "created_at" => "createdAt",
        "updated_at" => "updatedAt",
        "group" => "group",
        _ => "",
    }
}

fn placeholder_order_display(attribute: &str) -> String {
    match attribute {
        "id" => "ID".to_string(),
        "name" => "Name".to_string(),
        "created_at" => "Created on".to_string(),
        "updated_at" => "Updated on".to_string(),
        "group" => "Group".to_string(),
        _ => rails_humanize(attribute),
    }
}

fn validate_placeholder_query(
    filters: &[PlaceholderFilterEntry],
    orders: &[ApiOrderEntry],
) -> Result<(String, Option<String>), ApiError> {
    let mut errors: Vec<String> = Vec::new();
    for filter in filters {
        if matches!(filter.kind, PlaceholderFilterKind::Unknown) {
            errors.push(format!("Filters {} filter does not exist.", filter.label));
            continue;
        }
        let mut messages: Vec<&str> = Vec::new();
        let operator_text = match &filter.operator {
            ApiFilterOperator::Text(text) => Some(text.as_str()),
            ApiFilterOperator::Missing => None,
            ApiFilterOperator::NonString => return Err(ApiError::internal()),
        };
        let allowed_operators: &[&str] = match filter.kind {
            PlaceholderFilterKind::Name => &["=", "~", "!", "!~"],
            PlaceholderFilterKind::AnyNameAttribute => &["~", "**", "!~"],
            PlaceholderFilterKind::Group => &["=", "!", "*", "!*"],
            PlaceholderFilterKind::Status | PlaceholderFilterKind::HasUserFilter => &["=", "!"],
            PlaceholderFilterKind::Unknown => &[],
        };
        let operator_valid = operator_text
            .map(|operator| allowed_operators.contains(&operator))
            .unwrap_or(false);
        if !operator_valid {
            messages.push("is not set to one of the allowed values.");
        }
        let requires_value = operator_valid
            && match filter.kind {
                PlaceholderFilterKind::AnyNameAttribute => {
                    matches!(operator_text, Some("~") | Some("!~"))
                }
                _ => matches!(
                    operator_text,
                    Some("=") | Some("!") | Some("~") | Some("!~")
                ),
            };
        let present_values: Vec<&str> = filter
            .values
            .iter()
            .map(String::as_str)
            .filter(|value| !notification_value_blank(value))
            .collect();
        if requires_value && present_values.is_empty() {
            messages.push("can't be blank.");
        }
        match filter.kind {
            PlaceholderFilterKind::Name | PlaceholderFilterKind::AnyNameAttribute => {}
            PlaceholderFilterKind::Group => {
                if notification_list_values_invalid(&present_values, &["-1"]) {
                    messages.push("filter has invalid values.");
                }
            }
            PlaceholderFilterKind::Status => {
                if notification_list_values_invalid(&present_values, &PLACEHOLDER_STATUS_VALUES) {
                    messages.push("filter has invalid values.");
                }
            }
            PlaceholderFilterKind::HasUserFilter => {
                if notification_list_values_invalid(&present_values, &["t", "f", "-1"]) {
                    messages.push("filter has invalid values.");
                }
                if present_values.len() > 1 {
                    messages.push("only one value allowed");
                }
            }
            PlaceholderFilterKind::Unknown => {}
        }
        if !messages.is_empty() {
            errors.push(format!(
                "Filters {} {}",
                filter.label,
                messages.join(" and ")
            ));
        }
    }
    for order in orders {
        let direction_valid = matches!(order.direction.as_str(), "asc" | "desc");
        let known = placeholder_order_known(&order.attribute);
        let mut messages: Vec<&str> = Vec::new();
        if !direction_valid {
            messages.push("is not set to one of the allowed values.");
        }
        if !known {
            messages.push("does not exist.");
        }
        if !messages.is_empty() {
            errors.push(format!(
                "Orders {} {}",
                placeholder_order_display(&order.attribute),
                messages.join(" and ")
            ));
        }
    }
    if errors.len() == 1 {
        return Err(ApiError::invalid_query(errors.remove(0)));
    }
    if errors.len() > 1 {
        return Err(ApiError::multiple_errors(
            errors.into_iter().map(ApiError::invalid_query).collect(),
        ));
    }
    let mut normalized_filters: Vec<(String, String, Vec<String>)> =
        Vec::with_capacity(filters.len());
    for filter in filters {
        if let ApiFilterOperator::Text(operator) = &filter.operator {
            normalized_filters.push((
                filter.canonical_v3.to_string(),
                operator.clone(),
                filter.values.clone(),
            ));
        }
    }
    let filters_json = normalized_filters_json(&normalized_filters);
    let sort_json = if orders.is_empty() {
        None
    } else {
        let normalized_orders: Vec<(String, String)> = orders
            .iter()
            .map(|order| {
                (
                    placeholder_order_canonical(&order.attribute).to_string(),
                    order.direction.clone(),
                )
            })
            .collect();
        Some(normalized_sort_json(&normalized_orders))
    };
    Ok((filters_json, sort_json))
}

fn ensure_placeholder_runtime_filters(filters: &[PlaceholderFilterEntry]) -> Result<(), ApiError> {
    for filter in filters {
        let ApiFilterOperator::Text(operator) = &filter.operator else {
            continue;
        };
        if matches!(filter.kind, PlaceholderFilterKind::AnyNameAttribute)
            && operator == "**"
            && filter.values.is_empty()
        {
            return Err(ApiError::internal());
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LabelFilterKind {
    Name,
    Unknown,
}

struct LabelFilterEntry {
    resolved: String,
    kind: LabelFilterKind,
    canonical_v3: &'static str,
    label: String,
    operator: ApiFilterOperator,
    values: Vec<String>,
}

const LABEL_FILTER_KEYS: [&str; 1] = ["name"];

fn label_display_name(attribute: &str) -> String {
    match attribute {
        "id" => "ID".to_string(),
        "created_at" => "Created on".to_string(),
        "updated_at" => "Updated on".to_string(),
        _ => rails_humanize(attribute),
    }
}

fn resolve_label_filter_key(key: &str) -> (String, LabelFilterKind) {
    let snake = attribute_underscore(key);
    let resolved = if let Some(name) = snake.strip_suffix("_id") {
        if LABEL_FILTER_KEYS.contains(&snake.as_str()) {
            snake.clone()
        } else {
            let plural = format!("{snake}s");
            if LABEL_FILTER_KEYS.contains(&plural.as_str()) {
                plural
            } else {
                name.to_string()
            }
        }
    } else {
        let id_name = format!("{snake}_id");
        if LABEL_FILTER_KEYS.contains(&id_name.as_str()) {
            id_name
        } else {
            let plural = format!("{id_name}s");
            if LABEL_FILTER_KEYS.contains(&plural.as_str()) {
                plural
            } else {
                snake.clone()
            }
        }
    };
    let kind = match resolved.as_str() {
        "name" => LabelFilterKind::Name,
        _ => LabelFilterKind::Unknown,
    };
    (resolved, kind)
}

fn resolve_label_filters(raw_filters: Vec<ApiRawFilter>) -> Vec<LabelFilterEntry> {
    let mut filters: Vec<LabelFilterEntry> = Vec::new();
    for raw in raw_filters {
        let (resolved, kind) = resolve_label_filter_key(&raw.key);
        let entry = LabelFilterEntry {
            resolved: resolved.clone(),
            kind,
            canonical_v3: if matches!(kind, LabelFilterKind::Name) {
                "name"
            } else {
                ""
            },
            label: if matches!(kind, LabelFilterKind::Name) {
                "Name".to_string()
            } else {
                label_display_name(&resolved)
            },
            operator: raw.operator,
            values: raw.values,
        };
        filters.retain(|existing| existing.resolved != resolved);
        filters.push(entry);
    }
    filters
}

fn validate_label_query(
    filters: &[LabelFilterEntry],
    orders: &[ApiOrderEntry],
) -> Result<(String, Option<String>, Option<LabelNameFilter>), ApiError> {
    let mut errors: Vec<String> = Vec::new();
    for filter in filters {
        if matches!(filter.kind, LabelFilterKind::Unknown) {
            errors.push(format!("Filters {} filter does not exist.", filter.label));
            continue;
        }
        let mut messages: Vec<&str> = Vec::new();
        let operator_text = match &filter.operator {
            ApiFilterOperator::Text(text) => Some(text.as_str()),
            ApiFilterOperator::Missing => None,
            ApiFilterOperator::NonString => return Err(ApiError::internal()),
        };
        let allowed_operators = ["~", "**", "!~"];
        let operator_valid = operator_text
            .map(|operator| allowed_operators.contains(&operator))
            .unwrap_or(false);
        if !operator_valid {
            messages.push("is not set to one of the allowed values.");
        }
        let requires_value = operator_valid && matches!(operator_text, Some("~") | Some("!~"));
        let present_values: Vec<&str> = filter
            .values
            .iter()
            .map(String::as_str)
            .filter(|value| !notification_value_blank(value))
            .collect();
        if requires_value && present_values.is_empty() {
            messages.push("can't be blank.");
        }
        if !messages.is_empty() {
            errors.push(format!(
                "Filters {} {}",
                filter.label,
                messages.join(" and ")
            ));
        }
    }
    for order in orders {
        let direction_valid = matches!(order.direction.as_str(), "asc" | "desc");
        let mut messages: Vec<&str> = Vec::new();
        if !direction_valid {
            messages.push("is not set to one of the allowed values.");
        }
        messages.push("does not exist.");
        errors.push(format!(
            "Orders {} {}",
            label_display_name(&order.attribute),
            messages.join(" and ")
        ));
    }
    if errors.len() == 1 {
        return Err(ApiError::invalid_query(errors.remove(0)));
    }
    if errors.len() > 1 {
        return Err(ApiError::multiple_errors(
            errors.into_iter().map(ApiError::invalid_query).collect(),
        ));
    }
    let mut normalized_filters: Vec<(String, String, Vec<String>)> =
        Vec::with_capacity(filters.len());
    for filter in filters {
        if let ApiFilterOperator::Text(operator) = &filter.operator {
            normalized_filters.push((
                filter.canonical_v3.to_string(),
                operator.clone(),
                filter.values.clone(),
            ));
        }
    }
    let filters_json = normalized_filters_json(&normalized_filters);
    let name_filter = filters.iter().find_map(|filter| {
        if !matches!(filter.kind, LabelFilterKind::Name) {
            return None;
        }
        let ApiFilterOperator::Text(operator) = &filter.operator else {
            return None;
        };
        Some(LabelNameFilter {
            negated: operator == "!~",
            value: filter.values.first().cloned().unwrap_or_default(),
        })
    });
    Ok((filters_json, None, name_filter))
}

fn ensure_label_runtime_filters(filters: &[LabelFilterEntry]) -> Result<(), ApiError> {
    for filter in filters {
        let ApiFilterOperator::Text(operator) = &filter.operator else {
            continue;
        };
        if matches!(filter.kind, LabelFilterKind::Name)
            && operator == "**"
            && filter.values.is_empty()
        {
            return Err(ApiError::internal());
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CapabilityFilterKind {
    Principal,
    Context,
    Action,
    Id,
    Unknown,
}

struct CapabilityFilterEntry {
    resolved: String,
    kind: CapabilityFilterKind,
    canonical_v3: &'static str,
    label: String,
    operator: ApiFilterOperator,
    values: Vec<String>,
}

fn capability_filter_meta(kind: CapabilityFilterKind) -> (&'static str, &'static str) {
    match kind {
        CapabilityFilterKind::Principal => ("principal", "User or group"),
        CapabilityFilterKind::Context => ("context", "Context"),
        CapabilityFilterKind::Action => ("action", "Action"),
        CapabilityFilterKind::Id => ("id", "Id"),
        CapabilityFilterKind::Unknown => ("", ""),
    }
}

fn resolve_capability_filter_key(raw: &str) -> (String, CapabilityFilterKind) {
    let snake = camel_to_snake(raw);
    match snake.as_str() {
        "principal" | "principal_id" => ("principal".to_string(), CapabilityFilterKind::Principal),
        "context" | "context_id" => ("context".to_string(), CapabilityFilterKind::Context),
        "action" => ("action".to_string(), CapabilityFilterKind::Action),
        "id" => ("id".to_string(), CapabilityFilterKind::Id),
        other => (other.to_string(), CapabilityFilterKind::Unknown),
    }
}

fn resolve_capability_filters(raw_filters: Vec<ApiRawFilter>) -> Vec<CapabilityFilterEntry> {
    let mut filters: Vec<CapabilityFilterEntry> = Vec::new();
    for raw in raw_filters {
        let (resolved, kind) = resolve_capability_filter_key(&raw.key);
        let (canonical, label): (&'static str, String) =
            if matches!(kind, CapabilityFilterKind::Unknown) {
                ("", label_display_name(&resolved))
            } else {
                let (canonical, label) = capability_filter_meta(kind);
                (canonical, label.to_string())
            };
        let entry = CapabilityFilterEntry {
            resolved: resolved.clone(),
            kind,
            canonical_v3: canonical,
            label: label.to_string(),
            operator: raw.operator,
            values: raw.values,
        };
        filters.retain(|existing| existing.resolved != resolved);
        filters.push(entry);
    }
    filters
}

fn capability_parse_context_value(raw: &str) -> Option<Option<i64>> {
    let first = raw.chars().next()?;
    if !matches!(first, 'g' | 'w' | 'p') {
        return None;
    }
    let rest = &raw[first.len_utf8()..];
    if rest.is_empty() {
        return Some(None);
    }
    if !rest.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    Some(rest.parse::<i64>().ok())
}

fn capability_action_valid(raw: &str) -> bool {
    let Some((left, right)) = raw.split_once('/') else {
        return false;
    };
    if right.contains('/') || left.is_empty() || right.is_empty() {
        return false;
    }
    left.chars().all(|ch| ch.is_ascii_lowercase() || ch == '_')
        && right.chars().all(|ch| ch.is_ascii_lowercase() || ch == '_')
}

fn parse_capability_identifier(raw: &str) -> Option<CapabilityIdentifier> {
    let mut parts = raw.split('/');
    let left = parts.next()?;
    let right = parts.next()?;
    let tail = parts.next()?;
    if parts.next().is_some() || left.is_empty() || right.is_empty() {
        return None;
    }
    if !left
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        || !right
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
    {
        return None;
    }
    let mut tail_chars = tail.chars();
    let gate = tail_chars.next()?;
    if !matches!(gate, 'g' | 'w' | 'p') {
        return None;
    }
    let rest: String = tail_chars.collect();
    let (context_part, principal_part) = rest.split_once('-')?;
    if !context_part.chars().all(|ch| ch.is_ascii_digit())
        || principal_part.is_empty()
        || !principal_part.chars().all(|ch| ch.is_ascii_digit())
    {
        return None;
    }
    let context_id = if context_part.is_empty() {
        None
    } else {
        Some(context_part.parse::<i64>().ok()?)
    };
    let principal_id = principal_part.parse::<i64>().ok()?;
    Some(CapabilityIdentifier {
        action: format!("{left}/{right}"),
        principal_id,
        context_id,
    })
}

fn validate_capability_query(
    filters: &[CapabilityFilterEntry],
    orders: &[ApiOrderEntry],
) -> Result<(String, Option<String>, CapabilityFilterSet), ApiError> {
    let mut errors: Vec<String> = Vec::new();
    let mut set = CapabilityFilterSet::default();
    let mut minimum_ok = false;
    let mut normalized: Vec<(String, String, Vec<String>)> = Vec::new();
    for filter in filters {
        if matches!(filter.kind, CapabilityFilterKind::Unknown) {
            errors.push(format!("Filters {} filter does not exist.", filter.label));
            continue;
        }
        let op_text = match &filter.operator {
            ApiFilterOperator::Text(text) => Some(text.as_str()),
            ApiFilterOperator::Missing => None,
            ApiFilterOperator::NonString => return Err(ApiError::internal()),
        };
        if op_text == Some("=")
            && matches!(
                filter.kind,
                CapabilityFilterKind::Principal
                    | CapabilityFilterKind::Context
                    | CapabilityFilterKind::Id
            )
        {
            minimum_ok = true;
        }
        let mut messages: Vec<&str> = Vec::new();
        let operator_valid = match filter.kind {
            CapabilityFilterKind::Principal => {
                matches!(op_text, Some("=" | "!" | ">=" | "<=" | "*" | "!*"))
            }
            _ => matches!(op_text, Some("=" | "!")),
        };
        if !operator_valid {
            messages.push("is not set to one of the allowed values.");
        }
        let blank = filter.values.iter().all(|value| value.trim().is_empty());
        let strategy_requires_value = match filter.kind {
            CapabilityFilterKind::Principal => {
                matches!(op_text, Some("=" | "!" | ">=" | "<="))
            }
            _ => matches!(op_text, Some("=" | "~" | "!" | "!~")),
        };
        if strategy_requires_value && blank {
            messages.push("can't be blank.");
        }
        match filter.kind {
            CapabilityFilterKind::Principal => {
                if matches!(op_text, Some("=" | "!" | ">=" | "<="))
                    && filter.values.iter().any(|value| !ruby_integer_valid(value))
                {
                    messages.push("is not an integer.");
                }
            }
            CapabilityFilterKind::Context => {
                if filter
                    .values
                    .iter()
                    .any(|value| capability_parse_context_value(value).is_none())
                {
                    messages.push("malformed value");
                }
            }
            CapabilityFilterKind::Action => {
                if filter
                    .values
                    .iter()
                    .any(|value| !capability_action_valid(value))
                {
                    messages.push("malformed value");
                }
            }
            CapabilityFilterKind::Id => {
                if filter
                    .values
                    .iter()
                    .any(|value| parse_capability_identifier(value).is_none())
                {
                    messages.push("malformed value");
                }
            }
            CapabilityFilterKind::Unknown => {}
        }
        if !messages.is_empty() {
            errors.push(format!(
                "Filters {} {}",
                filter.label,
                messages.join(" and ")
            ));
            continue;
        }
        let op = op_text.unwrap_or("");
        match filter.kind {
            CapabilityFilterKind::Principal => {
                let ids: Vec<i64> = filter.values.iter().map(|value| ruby_to_i(value)).collect();
                match op {
                    "=" => set.conditions.push(CapabilityFilterCondition::PrincipalIn {
                        ids,
                        include_null: filter.values.iter().any(|value| value == "-1"),
                    }),
                    "!" => set
                        .conditions
                        .push(CapabilityFilterCondition::PrincipalNotIn(ids)),
                    ">=" => {
                        set.conditions
                            .push(CapabilityFilterCondition::PrincipalGreaterOrEqual(
                                ruby_to_i(filter.values.first().map(String::as_str).unwrap_or("")),
                            ))
                    }
                    "<=" => set
                        .conditions
                        .push(CapabilityFilterCondition::PrincipalLessOrEqual(ruby_to_i(
                            filter.values.first().map(String::as_str).unwrap_or(""),
                        ))),
                    "*" => set.conditions.push(CapabilityFilterCondition::PrincipalAny),
                    _ => set
                        .conditions
                        .push(CapabilityFilterCondition::PrincipalNone),
                }
            }
            CapabilityFilterKind::Context => {
                let values: Vec<Option<i64>> = filter
                    .values
                    .iter()
                    .filter_map(|value| capability_parse_context_value(value))
                    .collect();
                if op == "=" {
                    set.conditions
                        .push(CapabilityFilterCondition::ContextIn(values));
                } else {
                    set.conditions
                        .push(CapabilityFilterCondition::ContextNotIn(values));
                }
            }
            CapabilityFilterKind::Action => {
                if op == "=" {
                    set.conditions
                        .push(CapabilityFilterCondition::ActionIn(filter.values.clone()));
                } else {
                    set.conditions.push(CapabilityFilterCondition::ActionNotIn(
                        filter.values.clone(),
                    ));
                }
            }
            CapabilityFilterKind::Id => {
                let values: Vec<CapabilityIdentifier> = filter
                    .values
                    .iter()
                    .filter_map(|value| parse_capability_identifier(value))
                    .collect();
                if op == "=" {
                    set.conditions.push(CapabilityFilterCondition::IdIn(values));
                } else {
                    set.conditions
                        .push(CapabilityFilterCondition::IdNotIn(values));
                }
            }
            CapabilityFilterKind::Unknown => {}
        }
        normalized.push((
            filter.canonical_v3.to_string(),
            op.to_string(),
            filter.values.clone(),
        ));
    }
    let mut normalized_orders: Vec<(String, String)> = Vec::new();
    for order in orders {
        let direction_valid = matches!(order.direction.as_str(), "asc" | "desc");
        let attribute_valid = order.attribute == "id";
        let mut messages: Vec<&str> = Vec::new();
        if !direction_valid {
            messages.push("is not set to one of the allowed values.");
        }
        if !attribute_valid {
            messages.push("does not exist.");
        }
        if !messages.is_empty() {
            let display = if order.attribute == "id" {
                "Action".to_string()
            } else {
                label_display_name(&order.attribute)
            };
            errors.push(format!("Orders {display} {}", messages.join(" and ")));
        } else {
            normalized_orders.push(("id".to_string(), order.direction.clone()));
        }
    }
    if !minimum_ok {
        errors.push(
            "Filters need to include at least one filter for principal, context or id with the '=' operator."
                .to_string(),
        );
    }
    if errors.len() == 1 {
        return Err(ApiError::invalid_query(errors.remove(0)));
    }
    if errors.len() > 1 {
        return Err(ApiError::multiple_errors(
            errors.into_iter().map(ApiError::invalid_query).collect(),
        ));
    }
    let filters_json = normalized_filters_json(&normalized);
    let sort_json = if normalized_orders.is_empty() {
        None
    } else {
        Some(normalized_sort_json(&normalized_orders))
    };
    Ok((filters_json, sort_json, set))
}

fn parse_capability_select(raw: Option<&str>) -> CapabilitySelect {
    match raw.map(str::trim) {
        Some("total") => CapabilitySelect::Total,
        Some("*") => CapabilitySelect::Star,
        Some("elements/id") => CapabilitySelect::ElementsId,
        _ => CapabilitySelect::Default,
    }
}

fn all_capability_action_definitions() -> Vec<UserActionDefinition> {
    actions_data::ACTION_ROWS
        .iter()
        .map(|row| UserActionDefinition {
            id: row.id.to_string(),
            permission: row.permission.to_string(),
            global: row.global,
            module: row.module.map(str::to_string),
            grant_to_admin: row.grant_to_admin,
            public: row.public,
        })
        .collect()
}

fn capability_user_title(record: &CapabilityRecord, user_format: &str) -> String {
    let first = record.principal_firstname.as_str();
    let last = record.principal_lastname.as_str();
    match user_format.trim() {
        "lastname_firstname" => format!("{last} {first}"),
        "lastname_comma_firstname" => format!("{last}, {first}"),
        "lastname_n_firstname" => format!("{last}{first}"),
        "firstname" => first.to_string(),
        "username" => record.principal_login.clone(),
        _ => format!("{first} {last}"),
    }
}

fn build_capability_view(record: CapabilityRecord, user_format: &str) -> CapabilityView {
    let id = match record.context_id {
        Some(context_id) => format!("{}/w{}-{}", record.action, context_id, record.principal_id),
        None => format!("{}/g-{}", record.action, record.principal_id),
    };
    let principal_title = match record.principal_type.as_str() {
        "Group" | "PlaceholderUser" => record.principal_lastname.clone(),
        "User" => capability_user_title(&record, user_format),
        _ => String::new(),
    };
    let context_title = record
        .context_name
        .clone()
        .unwrap_or_else(|| "Global".to_string());
    CapabilityView {
        id,
        action: record.action,
        principal_id: record.principal_id,
        principal_type: record.principal_type,
        principal_title,
        context_id: record.context_id,
        context_title,
        workspace_type: record.workspace_type,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TimeEntryFilterKind {
    User,
    EntityId,
    EntityType,
    Project,
    SpentOn,
    CreatedAt,
    UpdatedAt,
    Activity,
    Ongoing,
    Unknown,
}

struct TimeEntryFilterEntry {
    resolved: String,
    kind: TimeEntryFilterKind,
    canonical_v3: &'static str,
    label: String,
    operator: ApiFilterOperator,
    values: Vec<String>,
}

const TIME_ENTRY_FILTER_KEYS: [&str; 9] = [
    "user_id",
    "entity_id",
    "entity_type",
    "project_id",
    "spent_on",
    "created_at",
    "updated_at",
    "activity_id",
    "ongoing",
];

fn denormalize_filter_attribute(snake: &str, registered: &[&str]) -> String {
    if let Some(name) = snake.strip_suffix("_id") {
        if registered.contains(&snake) {
            snake.to_string()
        } else {
            let plural = format!("{snake}s");
            if registered.contains(&plural.as_str()) {
                plural
            } else {
                name.to_string()
            }
        }
    } else {
        let id_name = format!("{snake}_id");
        if registered.contains(&id_name.as_str()) {
            id_name
        } else {
            let plural = format!("{id_name}s");
            if registered.contains(&plural.as_str()) {
                plural
            } else {
                snake.to_string()
            }
        }
    }
}

fn time_entry_special_conversion(snake: &str) -> Option<&'static str> {
    match snake {
        "created_on" => Some("created_at"),
        "updated_on" => Some("updated_at"),
        _ => None,
    }
}

fn time_entry_display_name(attribute: &str) -> String {
    match attribute {
        "id" => "ID".to_string(),
        "created_at" => "Created on".to_string(),
        "updated_at" => "Updated on".to_string(),
        "spent_on" => "Spent on".to_string(),
        _ => rails_humanize(attribute),
    }
}

fn resolve_time_entry_filter_key(key: &str) -> (String, TimeEntryFilterKind) {
    let snake = attribute_underscore(key);
    let resolved = match time_entry_special_conversion(&snake) {
        Some(target) if TIME_ENTRY_FILTER_KEYS.contains(&target) => target.to_string(),
        _ => denormalize_filter_attribute(&snake, &TIME_ENTRY_FILTER_KEYS),
    };
    let kind = match resolved.as_str() {
        "user_id" => TimeEntryFilterKind::User,
        "entity_id" => TimeEntryFilterKind::EntityId,
        "entity_type" => TimeEntryFilterKind::EntityType,
        "project_id" => TimeEntryFilterKind::Project,
        "spent_on" => TimeEntryFilterKind::SpentOn,
        "created_at" => TimeEntryFilterKind::CreatedAt,
        "updated_at" => TimeEntryFilterKind::UpdatedAt,
        "activity_id" => TimeEntryFilterKind::Activity,
        "ongoing" => TimeEntryFilterKind::Ongoing,
        _ => TimeEntryFilterKind::Unknown,
    };
    (resolved, kind)
}

fn time_entry_filter_canonical(kind: TimeEntryFilterKind) -> &'static str {
    match kind {
        TimeEntryFilterKind::User => "user",
        TimeEntryFilterKind::EntityId => "entity",
        TimeEntryFilterKind::EntityType => "entityType",
        TimeEntryFilterKind::Project => "project",
        TimeEntryFilterKind::SpentOn => "spentOn",
        TimeEntryFilterKind::CreatedAt => "createdAt",
        TimeEntryFilterKind::UpdatedAt => "updatedAt",
        TimeEntryFilterKind::Activity => "activity",
        TimeEntryFilterKind::Ongoing => "ongoing",
        TimeEntryFilterKind::Unknown => "",
    }
}

fn time_entry_filter_label(resolved: &str, kind: TimeEntryFilterKind) -> String {
    match kind {
        TimeEntryFilterKind::User => "User".to_string(),
        TimeEntryFilterKind::EntityId => "Logged for".to_string(),
        TimeEntryFilterKind::EntityType => "Entity".to_string(),
        TimeEntryFilterKind::Project => "Project".to_string(),
        TimeEntryFilterKind::SpentOn => "Date".to_string(),
        TimeEntryFilterKind::CreatedAt => "Created on".to_string(),
        TimeEntryFilterKind::UpdatedAt => "Updated on".to_string(),
        TimeEntryFilterKind::Activity => "Activity".to_string(),
        TimeEntryFilterKind::Ongoing => "Ongoing".to_string(),
        TimeEntryFilterKind::Unknown => time_entry_display_name(resolved),
    }
}

fn resolve_time_entry_filters(raw_filters: Vec<ApiRawFilter>) -> Vec<TimeEntryFilterEntry> {
    let mut filters: Vec<TimeEntryFilterEntry> = Vec::new();
    for raw in raw_filters {
        let (resolved, kind) = resolve_time_entry_filter_key(&raw.key);
        let entry = TimeEntryFilterEntry {
            resolved: resolved.clone(),
            kind,
            canonical_v3: time_entry_filter_canonical(kind),
            label: time_entry_filter_label(&resolved, kind),
            operator: raw.operator,
            values: raw.values,
        };
        filters.retain(|existing| existing.resolved != resolved);
        filters.push(entry);
    }
    filters
}

fn parse_time_entry_order_items(raw: Option<&str>) -> Result<Vec<ApiOrderEntry>, ApiError> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    let pairs = parse_sort_pairs(raw)?;
    let mut orders: Vec<ApiOrderEntry> = Vec::with_capacity(pairs.len());
    for (key, direction) in pairs {
        let snake = attribute_underscore(&key);
        let attribute = match time_entry_special_conversion(&snake) {
            Some(target) if TIME_ENTRY_FILTER_KEYS.contains(&target) => target.to_string(),
            _ => snake,
        };
        let direction_lower = direction.to_ascii_lowercase();
        if let Some(existing) = orders.iter_mut().find(|entry| entry.attribute == attribute) {
            existing.direction = direction_lower;
        } else {
            orders.push(ApiOrderEntry {
                attribute,
                direction: direction_lower,
            });
        }
    }
    Ok(orders)
}

fn time_entry_order_known(attribute: &str) -> bool {
    matches!(
        attribute,
        "id" | "hours" | "spent_on" | "created_at" | "updated_at"
    )
}

fn time_entry_order_canonical(attribute: &str) -> &'static str {
    match attribute {
        "id" => "id",
        "hours" => "hours",
        "spent_on" => "spentOn",
        "created_at" => "createdAt",
        "updated_at" => "updatedAt",
        _ => "",
    }
}

fn time_entry_order_display(attribute: &str) -> String {
    match attribute {
        "id" => "ID".to_string(),
        "hours" => "Hours".to_string(),
        "spent_on" => "Spent on".to_string(),
        _ => time_entry_display_name(attribute),
    }
}

fn validate_time_entry_query(
    filters: &[TimeEntryFilterEntry],
    orders: &[ApiOrderEntry],
    visible_user_ids: &[i64],
    activity_ids: &[i64],
) -> Result<(String, Option<String>), ApiError> {
    let mut errors: Vec<String> = Vec::new();
    for filter in filters {
        if matches!(filter.kind, TimeEntryFilterKind::Unknown) {
            errors.push(format!("Filters {} filter does not exist.", filter.label));
            continue;
        }
        let mut messages: Vec<&str> = Vec::new();
        let operator_text = match &filter.operator {
            ApiFilterOperator::Text(text) => Some(text.as_str()),
            ApiFilterOperator::Missing => None,
            ApiFilterOperator::NonString => return Err(ApiError::internal()),
        };
        let allowed_operators: &[&str] = match filter.kind {
            TimeEntryFilterKind::User
            | TimeEntryFilterKind::EntityType
            | TimeEntryFilterKind::Project
            | TimeEntryFilterKind::Activity => &["=", "!", "*", "!*"],
            TimeEntryFilterKind::EntityId => &["=", "!", ">=", "<=", "*", "!*"],
            TimeEntryFilterKind::SpentOn => &[
                "<t+", ">t+", "t+", "t", "w", ">t-", "<t-", "t-", "=d", "<>d", ">d", "<d", "!*",
            ],
            TimeEntryFilterKind::CreatedAt | TimeEntryFilterKind::UpdatedAt => {
                &[">t-", "<t-", "t-", "t", "w", "=d", "<>d", ">d", "<d"]
            }
            TimeEntryFilterKind::Ongoing => &["=", "!"],
            TimeEntryFilterKind::Unknown => &[],
        };
        let operator_valid = operator_text
            .map(|operator| allowed_operators.contains(&operator))
            .unwrap_or(false);
        if !operator_valid {
            messages.push("is not set to one of the allowed values.");
        }
        let requires_value = operator_valid
            && match filter.kind {
                TimeEntryFilterKind::User
                | TimeEntryFilterKind::EntityType
                | TimeEntryFilterKind::Project
                | TimeEntryFilterKind::Activity
                | TimeEntryFilterKind::EntityId
                | TimeEntryFilterKind::Ongoing => matches!(
                    operator_text,
                    Some("=") | Some("!") | Some(">=") | Some("<=")
                ),
                TimeEntryFilterKind::SpentOn => {
                    !matches!(operator_text, Some("t") | Some("w") | Some("!*"))
                }
                TimeEntryFilterKind::CreatedAt | TimeEntryFilterKind::UpdatedAt => {
                    !matches!(operator_text, Some("t") | Some("w"))
                }
                TimeEntryFilterKind::Unknown => false,
            };
        let present_values: Vec<&str> = filter
            .values
            .iter()
            .map(String::as_str)
            .filter(|value| !notification_value_blank(value))
            .collect();
        if requires_value && present_values.is_empty() {
            messages.push("can't be blank.");
        }
        match filter.kind {
            TimeEntryFilterKind::User => {
                let allowed_owned: Vec<String> = std::iter::once("me".to_string())
                    .chain(std::iter::once("-1".to_string()))
                    .chain(visible_user_ids.iter().map(i64::to_string))
                    .collect();
                let allowed_refs: Vec<&str> = allowed_owned.iter().map(String::as_str).collect();
                if notification_list_values_invalid(&present_values, &allowed_refs) {
                    messages.push("filter has invalid values.");
                }
            }
            TimeEntryFilterKind::EntityType => {
                if notification_list_values_invalid(
                    &present_values,
                    &["WorkPackage", "Meeting", "-1"],
                ) {
                    messages.push("filter has invalid values.");
                }
            }
            TimeEntryFilterKind::Project | TimeEntryFilterKind::EntityId => {
                if requires_value && filter.values.iter().any(|value| !ruby_integer_valid(value)) {
                    messages.push("is not an integer.");
                }
            }
            TimeEntryFilterKind::SpentOn
            | TimeEntryFilterKind::CreatedAt
            | TimeEntryFilterKind::UpdatedAt => {
                let date_specific = matches!(
                    operator_text,
                    Some("=d") | Some("<>d") | Some(">d") | Some("<d")
                );
                if date_specific {
                    if filter.values.iter().any(|value| {
                        !notification_value_blank(value) && !ruby_date_time_valid(value)
                    }) {
                        if matches!(
                            filter.kind,
                            TimeEntryFilterKind::CreatedAt | TimeEntryFilterKind::UpdatedAt
                        ) {
                            messages.push("is not a valid date time.");
                        } else {
                            messages.push("is not a valid date.");
                        }
                    }
                } else if requires_value
                    && filter.values.iter().any(|value| !ruby_integer_valid(value))
                {
                    messages.push("is not an integer.");
                }
            }
            TimeEntryFilterKind::Activity => {
                let allowed_owned: Vec<String> = std::iter::once("-1".to_string())
                    .chain(activity_ids.iter().map(i64::to_string))
                    .collect();
                let allowed_refs: Vec<&str> = allowed_owned.iter().map(String::as_str).collect();
                if notification_list_values_invalid(&present_values, &allowed_refs) {
                    messages.push("filter has invalid values.");
                }
            }
            TimeEntryFilterKind::Ongoing => {
                if notification_list_values_invalid(&present_values, &["t", "f", "-1"]) {
                    messages.push("filter has invalid values.");
                }
                if present_values.len() > 1 {
                    messages.push("only one value allowed");
                }
            }
            TimeEntryFilterKind::Unknown => {}
        }
        if !messages.is_empty() {
            errors.push(format!(
                "Filters {} {}",
                filter.label,
                messages.join(" and ")
            ));
        }
    }
    for order in orders {
        let direction_valid = matches!(order.direction.as_str(), "asc" | "desc");
        let known = time_entry_order_known(&order.attribute);
        let mut messages: Vec<&str> = Vec::new();
        if !direction_valid {
            messages.push("is not set to one of the allowed values.");
        }
        if !known {
            messages.push("does not exist.");
        }
        if !messages.is_empty() {
            errors.push(format!(
                "Orders {} {}",
                time_entry_order_display(&order.attribute),
                messages.join(" and ")
            ));
        }
    }
    if errors.len() == 1 {
        return Err(ApiError::invalid_query(errors.remove(0)));
    }
    if errors.len() > 1 {
        return Err(ApiError::multiple_errors(
            errors.into_iter().map(ApiError::invalid_query).collect(),
        ));
    }
    let mut normalized_filters: Vec<(String, String, Vec<String>)> =
        Vec::with_capacity(filters.len());
    for filter in filters {
        if let ApiFilterOperator::Text(operator) = &filter.operator {
            normalized_filters.push((
                filter.canonical_v3.to_string(),
                operator.clone(),
                filter.values.clone(),
            ));
        }
    }
    let filters_json = normalized_filters_json(&normalized_filters);
    let sort_json = if orders.is_empty() {
        None
    } else {
        let normalized_orders: Vec<(String, String)> = orders
            .iter()
            .map(|order| {
                (
                    time_entry_order_canonical(&order.attribute).to_string(),
                    order.direction.clone(),
                )
            })
            .collect();
        Some(normalized_sort_json(&normalized_orders))
    };
    Ok((filters_json, sort_json))
}

fn ensure_time_entry_runtime_filters(filters: &[TimeEntryFilterEntry]) -> Result<(), ApiError> {
    for filter in filters {
        let ApiFilterOperator::Text(operator) = &filter.operator else {
            continue;
        };
        match filter.kind {
            TimeEntryFilterKind::Ongoing => {
                let valid = match operator.as_str() {
                    "=" => {
                        filter.values.len() == 1 && matches!(filter.values[0].as_str(), "t" | "f")
                    }
                    "!" => filter.values.len() == 1,
                    _ => true,
                };
                if !valid {
                    return Err(ApiError::internal());
                }
            }
            TimeEntryFilterKind::User => {
                if matches!(operator.as_str(), "=" | "!")
                    && filter
                        .values
                        .iter()
                        .any(|value| notification_value_blank(value))
                {
                    return Err(ApiError::internal());
                }
            }
            TimeEntryFilterKind::SpentOn
            | TimeEntryFilterKind::CreatedAt
            | TimeEntryFilterKind::UpdatedAt => {
                if operator == "=d"
                    && filter
                        .values
                        .first()
                        .map(|value| notification_value_blank(value))
                        .unwrap_or(false)
                {
                    return Err(ApiError::internal());
                }
            }
            TimeEntryFilterKind::EntityId
            | TimeEntryFilterKind::EntityType
            | TimeEntryFilterKind::Project
            | TimeEntryFilterKind::Activity
            | TimeEntryFilterKind::Unknown => {}
        }
    }
    Ok(())
}

fn ruby_date_time_valid(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    let (date_part, time_part) = match trimmed.find(['T', 't', ' ']) {
        Some(index) => (&trimmed[..index], Some(trimmed[index + 1..].trim())),
        None => (trimmed, None),
    };
    let (year, month, day) = if date_part.contains('-') || date_part.contains('/') {
        let separator = if date_part.contains('-') { '-' } else { '/' };
        let parts: Vec<&str> = date_part.split(separator).collect();
        if parts.len() != 3
            || parts
                .iter()
                .any(|part| part.is_empty() || !part.chars().all(|ch| ch.is_ascii_digit()))
            || parts[0].len() != 4
        {
            return false;
        }
        let Ok(year) = parts[0].parse::<i32>() else {
            return false;
        };
        let Ok(month) = parts[1].parse::<u32>() else {
            return false;
        };
        let Ok(day) = parts[2].parse::<u32>() else {
            return false;
        };
        (year, month, day)
    } else if date_part.len() == 8 && date_part.chars().all(|ch| ch.is_ascii_digit()) {
        let Ok(year) = date_part[..4].parse::<i32>() else {
            return false;
        };
        let Ok(month) = date_part[4..6].parse::<u32>() else {
            return false;
        };
        let Ok(day) = date_part[6..8].parse::<u32>() else {
            return false;
        };
        (year, month, day)
    } else {
        return false;
    };
    if !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return false,
    };
    if day > max_day {
        return false;
    }
    if let Some(time_part) = time_part {
        if time_part.is_empty() {
            return false;
        }
        let mut time = time_part;
        if time.ends_with(['Z', 'z']) {
            time = &time[..time.len() - 1];
        } else if let Some(index) = time.rfind(['+', '-']) {
            if index > 0 {
                let offset = &time[index + 1..];
                let digits: String = offset.chars().filter(|ch| *ch != ':').collect();
                if digits.len() != 4 || !digits.chars().all(|ch| ch.is_ascii_digit()) {
                    return false;
                }
                let hour = digits[..2].parse::<u32>().unwrap_or(99);
                let minute = digits[2..].parse::<u32>().unwrap_or(99);
                if hour > 23 || minute > 59 {
                    return false;
                }
                time = &time[..index];
            }
        }
        let (hms, fraction) = match time.find('.') {
            Some(index) => (&time[..index], Some(&time[index + 1..])),
            None => (time, None),
        };
        if let Some(fraction) = fraction {
            if fraction.is_empty() || !fraction.chars().all(|ch| ch.is_ascii_digit()) {
                return false;
            }
        }
        let parts: Vec<&str> = hms.split(':').collect();
        if !(2..=3).contains(&parts.len())
            || parts
                .iter()
                .any(|part| part.is_empty() || !part.chars().all(|ch| ch.is_ascii_digit()))
        {
            return false;
        }
        let Ok(hour) = parts[0].parse::<u32>() else {
            return false;
        };
        let Ok(minute) = parts[1].parse::<u32>() else {
            return false;
        };
        let second = if parts.len() == 3 {
            match parts[2].parse::<u32>() {
                Ok(second) => second,
                Err(_) => return false,
            }
        } else {
            0
        };
        if hour > 23 || minute > 59 || second > 60 {
            return false;
        }
    }
    true
}

struct UnknownFilterEntry {
    resolved: String,
    label: String,
}

fn resolve_unknown_filters(raw_filters: Vec<ApiRawFilter>) -> Vec<UnknownFilterEntry> {
    let mut filters: Vec<UnknownFilterEntry> = Vec::new();
    for raw in raw_filters {
        let snake = attribute_underscore(&raw.key);
        let resolved = denormalize_filter_attribute(&snake, &[]);
        let entry = UnknownFilterEntry {
            label: label_display_name(&resolved),
            resolved: resolved.clone(),
        };
        filters.retain(|existing| existing.resolved != resolved);
        filters.push(entry);
    }
    filters
}

fn group_order_known(attribute: &str) -> bool {
    matches!(attribute, "id" | "created_at" | "updated_at")
}

fn group_order_canonical(attribute: &str) -> &'static str {
    match attribute {
        "id" => "id",
        "created_at" => "createdAt",
        "updated_at" => "updatedAt",
        _ => "",
    }
}

fn group_order_display(attribute: &str) -> String {
    match attribute {
        "id" => "ID".to_string(),
        "created_at" => "Created on".to_string(),
        "updated_at" => "Updated on".to_string(),
        _ => rails_humanize(attribute),
    }
}

fn validate_group_query(
    filters: &[UnknownFilterEntry],
    orders: &[ApiOrderEntry],
) -> Result<(String, Option<String>), ApiError> {
    let mut errors: Vec<String> = Vec::new();
    for filter in filters {
        errors.push(format!("Filters {} filter does not exist.", filter.label));
    }
    for order in orders {
        let direction_valid = matches!(order.direction.as_str(), "asc" | "desc");
        let known = group_order_known(&order.attribute);
        let mut messages: Vec<&str> = Vec::new();
        if !direction_valid {
            messages.push("is not set to one of the allowed values.");
        }
        if !known {
            messages.push("does not exist.");
        }
        if !messages.is_empty() {
            errors.push(format!(
                "Orders {} {}",
                group_order_display(&order.attribute),
                messages.join(" and ")
            ));
        }
    }
    if errors.len() == 1 {
        return Err(ApiError::invalid_query(errors.remove(0)));
    }
    if errors.len() > 1 {
        return Err(ApiError::multiple_errors(
            errors.into_iter().map(ApiError::invalid_query).collect(),
        ));
    }
    let sort_json = if orders.is_empty() {
        None
    } else {
        let normalized_orders: Vec<(String, String)> = orders
            .iter()
            .map(|order| {
                (
                    group_order_canonical(&order.attribute).to_string(),
                    order.direction.clone(),
                )
            })
            .collect();
        Some(normalized_sort_json(&normalized_orders))
    };
    Ok(("[]".to_string(), sort_json))
}

fn validate_phase_definition_query(
    filters: &[UnknownFilterEntry],
    orders: &[ApiOrderEntry],
) -> Result<(String, Option<String>), ApiError> {
    let mut errors: Vec<String> = Vec::new();
    for filter in filters {
        errors.push(format!("Filters {} filter does not exist.", filter.label));
    }
    for order in orders {
        let direction_valid = matches!(order.direction.as_str(), "asc" | "desc");
        let mut messages: Vec<&str> = Vec::new();
        if !direction_valid {
            messages.push("is not set to one of the allowed values.");
        }
        messages.push("does not exist.");
        errors.push(format!(
            "Orders {} {}",
            group_order_display(&order.attribute),
            messages.join(" and ")
        ));
    }
    if errors.len() == 1 {
        return Err(ApiError::invalid_query(errors.remove(0)));
    }
    if errors.len() > 1 {
        return Err(ApiError::multiple_errors(
            errors.into_iter().map(ApiError::invalid_query).collect(),
        ));
    }
    Ok(("[]".to_string(), None))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MeetingFilterKind {
    Project,
    Title,
    State,
    Type,
    Author,
    Attended,
    Invited,
    DatesInterval,
    Time,
    Unknown,
}

struct MeetingFilterEntry {
    resolved: String,
    kind: MeetingFilterKind,
    canonical_v3: &'static str,
    label: String,
    operator: ApiFilterOperator,
    values: Vec<String>,
}

const MEETING_FILTER_KEYS: [&str; 9] = [
    "project_id",
    "title",
    "state",
    "type",
    "author_id",
    "attended_user_id",
    "invited_user_id",
    "dates_interval",
    "time",
];

fn meeting_display_name(attribute: &str) -> String {
    match attribute {
        "id" => "ID".to_string(),
        "created_at" => "Created on".to_string(),
        "updated_at" => "Updated on".to_string(),
        _ => rails_humanize(attribute),
    }
}

fn meeting_filter_meta(kind: MeetingFilterKind) -> (&'static str, &'static str) {
    match kind {
        MeetingFilterKind::Project => ("project", "Project"),
        MeetingFilterKind::Title => ("title", "Title"),
        MeetingFilterKind::State => ("state", "Meeting status"),
        MeetingFilterKind::Type => ("type", "Part of a meeting series"),
        MeetingFilterKind::Author => ("author", "Author"),
        MeetingFilterKind::Attended => ("attendedUser", "Attended user"),
        MeetingFilterKind::Invited => ("invitedUser", "Invited user"),
        MeetingFilterKind::DatesInterval => ("datesInterval", "Date range"),
        MeetingFilterKind::Time => ("time", "Start time"),
        MeetingFilterKind::Unknown => ("", ""),
    }
}

fn resolve_meeting_filters(raw_filters: Vec<ApiRawFilter>) -> Vec<MeetingFilterEntry> {
    let mut filters: Vec<MeetingFilterEntry> = Vec::new();
    for raw in raw_filters {
        let snake = attribute_underscore(&raw.key);
        let resolved = denormalize_filter_attribute(&snake, &MEETING_FILTER_KEYS);
        let kind = match resolved.as_str() {
            "project_id" => MeetingFilterKind::Project,
            "title" => MeetingFilterKind::Title,
            "state" => MeetingFilterKind::State,
            "type" => MeetingFilterKind::Type,
            "author_id" => MeetingFilterKind::Author,
            "attended_user_id" => MeetingFilterKind::Attended,
            "invited_user_id" => MeetingFilterKind::Invited,
            "dates_interval" => MeetingFilterKind::DatesInterval,
            "time" => MeetingFilterKind::Time,
            _ => MeetingFilterKind::Unknown,
        };
        let (canonical_v3, label) = if matches!(kind, MeetingFilterKind::Unknown) {
            ("", meeting_display_name(&resolved))
        } else {
            let (canonical, label) = meeting_filter_meta(kind);
            (canonical, label.to_string())
        };
        let entry = MeetingFilterEntry {
            canonical_v3,
            label,
            resolved: resolved.clone(),
            kind,
            operator: raw.operator,
            values: raw.values,
        };
        filters.retain(|existing| existing.resolved != resolved);
        filters.push(entry);
    }
    filters
}

fn meeting_order_known(attribute: &str) -> bool {
    matches!(attribute, "id" | "start_time")
}

fn meeting_order_canonical(attribute: &str) -> &'static str {
    match attribute {
        "id" => "id",
        "start_time" => "startTime",
        _ => "",
    }
}

fn meeting_order_display(attribute: &str) -> String {
    match attribute {
        "id" => "ID".to_string(),
        "start_time" => "Start time".to_string(),
        _ => meeting_display_name(attribute),
    }
}

fn ruby_date_parse_iso(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (year, month, day) =
        if trimmed.len() == 8 && trimmed.bytes().all(|byte| byte.is_ascii_digit()) {
            let year = trimmed[0..4].parse::<i32>().ok()?;
            let month = trimmed[4..6].parse::<u32>().ok()?;
            let day = trimmed[6..8].parse::<u32>().ok()?;
            (year, month, day)
        } else {
            let separator = if trimmed.contains('-') {
                '-'
            } else if trimmed.contains('/') {
                '/'
            } else if trimmed.contains('.') {
                '.'
            } else {
                return None;
            };
            let parts: Vec<&str> = trimmed.split(separator).collect();
            if parts.len() != 3
                || parts
                    .iter()
                    .any(|part| part.is_empty() || !part.chars().all(|ch| ch.is_ascii_digit()))
            {
                return None;
            }
            let year = parts[0].parse::<i32>().ok()?;
            let month = parts[1].parse::<u32>().ok()?;
            let day = parts[2].parse::<u32>().ok()?;
            (year, month, day)
        };
    if !(1..=9999).contains(&year) || !(1..=12).contains(&month) {
        return None;
    }
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let max_day = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => return None,
    };
    if day == 0 || day > max_day {
        return None;
    }
    Some(format!("{year:04}-{month:02}-{day:02}"))
}

fn meeting_visible_values(values: &[String], visible_ids: &[i64]) -> Vec<String> {
    let mut ids: Vec<i64> = values
        .iter()
        .map(|value| ruby_to_i(value.as_str()))
        .filter(|id| visible_ids.contains(id))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids.iter().map(i64::to_string).collect()
}

fn meeting_list_values_invalid(values: &[String], allowed: &[&str]) -> bool {
    let mut seen: Vec<&str> = Vec::new();
    let mut invalid = false;
    for value in values {
        if notification_value_blank(value) {
            continue;
        }
        let text = value.as_str();
        if seen.contains(&text) {
            invalid = true;
        }
        seen.push(text);
        if !allowed.contains(&text) {
            invalid = true;
        }
    }
    invalid
}

fn meeting_participant_filter(
    operator: Option<&str>,
    visible_values: &[String],
) -> MeetingParticipantFilter {
    match operator {
        Some("=") => MeetingParticipantFilter::In(
            visible_values
                .iter()
                .filter_map(|value| value.parse::<i64>().ok())
                .collect(),
        ),
        Some("!") => MeetingParticipantFilter::NotFirst(
            visible_values
                .iter()
                .filter_map(|value| value.parse::<i64>().ok())
                .next()
                .unwrap_or_default(),
        ),
        Some("*") => MeetingParticipantFilter::Any,
        _ => MeetingParticipantFilter::None,
    }
}

type ValidatedMeetingQuery = (String, Option<String>, MeetingListFilterSet, Vec<ListOrder>);

fn validate_meeting_query(
    filters: &[MeetingFilterEntry],
    orders: &[ApiOrderEntry],
    visible_ids: &[i64],
) -> Result<ValidatedMeetingQuery, ApiError> {
    let mut errors: Vec<String> = Vec::new();
    let mut set = MeetingListFilterSet::default();
    let mut normalized: Vec<(String, String, Vec<String>)> = Vec::new();
    for filter in filters {
        if matches!(filter.kind, MeetingFilterKind::Unknown) {
            errors.push(format!("Filters {} filter does not exist.", filter.label));
            continue;
        }
        let operator_text = match &filter.operator {
            ApiFilterOperator::Text(text) => Some(text.as_str()),
            ApiFilterOperator::Missing => None,
            ApiFilterOperator::NonString => return Err(ApiError::internal()),
        };
        let mut messages: Vec<&str> = Vec::new();
        match filter.kind {
            MeetingFilterKind::Project => {
                let allowed_operators = ["=", "!", "*", "!*"];
                let operator_valid = operator_text
                    .map(|operator| allowed_operators.contains(&operator))
                    .unwrap_or(false);
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                let requires_value =
                    operator_valid && matches!(operator_text, Some("=") | Some("!"));
                if requires_value
                    && !filter
                        .values
                        .iter()
                        .any(|value| !notification_value_blank(value))
                {
                    messages.push("can't be blank.");
                }
                if requires_value && filter.values.iter().any(|value| !ruby_integer_valid(value)) {
                    messages.push("is not an integer.");
                }
                if !messages.is_empty() {
                    errors.push(format!(
                        "Filters {} {}",
                        filter.label,
                        messages.join(" and ")
                    ));
                    continue;
                }
                let op = match operator_text {
                    Some("=") => MemberListOp::In,
                    Some("!") => MemberListOp::NotIn,
                    Some("*") => MemberListOp::Any,
                    _ => MemberListOp::None,
                };
                set.project = Some(MemberListFilter {
                    op,
                    ids: filter
                        .values
                        .iter()
                        .filter_map(|value| value.trim().parse::<i64>().ok())
                        .collect(),
                });
                normalized.push((
                    filter.canonical_v3.to_string(),
                    operator_text.unwrap_or_default().to_string(),
                    filter.values.clone(),
                ));
            }
            MeetingFilterKind::Title => {
                let operator_valid = matches!(operator_text, Some("~") | Some("!~"));
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if operator_valid
                    && !filter
                        .values
                        .iter()
                        .any(|value| !notification_value_blank(value))
                {
                    messages.push("can't be blank.");
                }
                if !messages.is_empty() {
                    errors.push(format!(
                        "Filters {} {}",
                        filter.label,
                        messages.join(" and ")
                    ));
                    continue;
                }
                let first = filter.values.first().cloned().unwrap_or_default();
                let tokens: Vec<String> = first.split_whitespace().map(str::to_string).collect();
                set.title = Some(MeetingTextFilter {
                    tokens,
                    negated: operator_text == Some("!~"),
                });
                normalized.push((
                    filter.canonical_v3.to_string(),
                    operator_text.unwrap_or_default().to_string(),
                    filter.values.clone(),
                ));
            }
            MeetingFilterKind::State => {
                let operator_valid = matches!(operator_text, Some("=") | Some("!"));
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if operator_valid
                    && !filter
                        .values
                        .iter()
                        .any(|value| !notification_value_blank(value))
                {
                    messages.push("can't be blank.");
                }
                if meeting_list_values_invalid(&filter.values, &["0", "1", "3", "5", "-1"]) {
                    messages.push("filter has invalid values.");
                }
                if !messages.is_empty() {
                    errors.push(format!(
                        "Filters {} {}",
                        filter.label,
                        messages.join(" and ")
                    ));
                    continue;
                }
                let ids: Vec<i64> = filter
                    .values
                    .iter()
                    .filter(|value| !notification_value_blank(value))
                    .filter_map(|value| value.parse::<i64>().ok())
                    .collect();
                set.state_ids = Some(ids);
                set.state_negated = operator_text == Some("!");
                normalized.push((
                    filter.canonical_v3.to_string(),
                    operator_text.unwrap_or_default().to_string(),
                    filter.values.clone(),
                ));
            }
            MeetingFilterKind::Type => {
                let operator_valid = matches!(operator_text, Some("=") | Some("!"));
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if operator_valid
                    && !filter
                        .values
                        .iter()
                        .any(|value| !notification_value_blank(value))
                {
                    messages.push("can't be blank.");
                }
                if meeting_list_values_invalid(&filter.values, &["t", "f", "-1"]) {
                    messages.push("filter has invalid values.");
                }
                let present_count = filter
                    .values
                    .iter()
                    .filter(|value| !notification_value_blank(value))
                    .count();
                if present_count > 1 {
                    messages.push("only one value allowed");
                }
                if !messages.is_empty() {
                    errors.push(format!(
                        "Filters {} {}",
                        filter.label,
                        messages.join(" and ")
                    ));
                    continue;
                }
                set.recurring = Some(filter.values.iter().any(|value| value == "t"));
                normalized.push((
                    filter.canonical_v3.to_string(),
                    operator_text.unwrap_or_default().to_string(),
                    filter.values.clone(),
                ));
            }
            MeetingFilterKind::Author
            | MeetingFilterKind::Attended
            | MeetingFilterKind::Invited => {
                let visible_values = meeting_visible_values(&filter.values, visible_ids);
                let allowed_operators: &[&str] = if matches!(filter.kind, MeetingFilterKind::Author)
                {
                    &["="]
                } else {
                    &["=", "!", "*", "!*"]
                };
                let operator_valid = operator_text
                    .map(|operator| allowed_operators.contains(&operator))
                    .unwrap_or(false);
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if matches!(operator_text, Some("=") | Some("!")) && visible_values.is_empty() {
                    messages.push("can't be blank.");
                }
                if !messages.is_empty() {
                    errors.push(format!(
                        "Filters {} {}",
                        filter.label,
                        messages.join(" and ")
                    ));
                    continue;
                }
                match filter.kind {
                    MeetingFilterKind::Author => {
                        set.author_ids = Some(
                            visible_values
                                .iter()
                                .filter_map(|value| value.parse::<i64>().ok())
                                .collect(),
                        );
                    }
                    MeetingFilterKind::Attended => {
                        set.attended =
                            Some(meeting_participant_filter(operator_text, &visible_values));
                    }
                    MeetingFilterKind::Invited => {
                        set.invited =
                            Some(meeting_participant_filter(operator_text, &visible_values));
                    }
                    _ => {}
                }
                normalized.push((
                    filter.canonical_v3.to_string(),
                    operator_text.unwrap_or_default().to_string(),
                    visible_values,
                ));
            }
            MeetingFilterKind::DatesInterval => {
                let operator_valid = operator_text == Some("<>d");
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if operator_valid
                    && !filter
                        .values
                        .iter()
                        .any(|value| !notification_value_blank(value))
                {
                    messages.push("can't be blank.");
                }
                if operator_valid
                    && filter.values.iter().any(|value| {
                        !notification_value_blank(value) && ruby_date_parse_iso(value).is_none()
                    })
                {
                    messages.push("is not a valid date.");
                }
                if !messages.is_empty() {
                    errors.push(format!(
                        "Filters {} {}",
                        filter.label,
                        messages.join(" and ")
                    ));
                    continue;
                }
                let from = filter
                    .values
                    .first()
                    .filter(|value| !notification_value_blank(value))
                    .and_then(|value| ruby_date_parse_iso(value));
                let to = filter
                    .values
                    .get(1)
                    .filter(|value| !notification_value_blank(value))
                    .and_then(|value| ruby_date_parse_iso(value));
                if let (Some(from), Some(to)) = (from, to) {
                    set.dates_interval = Some((from, to));
                }
                normalized.push((
                    filter.canonical_v3.to_string(),
                    operator_text.unwrap_or_default().to_string(),
                    filter.values.clone(),
                ));
            }
            MeetingFilterKind::Time => {
                let operator_valid = matches!(operator_text, Some("upcoming") | Some("past"));
                if !operator_valid {
                    messages.push("is not set to one of the allowed values.");
                }
                if !messages.is_empty() {
                    errors.push(format!(
                        "Filters {} {}",
                        filter.label,
                        messages.join(" and ")
                    ));
                    continue;
                }
                set.time = Some(if operator_text == Some("past") {
                    MeetingTimeFilter::Past
                } else {
                    MeetingTimeFilter::Upcoming
                });
                normalized.push((
                    filter.canonical_v3.to_string(),
                    operator_text.unwrap_or_default().to_string(),
                    filter.values.clone(),
                ));
            }
            MeetingFilterKind::Unknown => {}
        }
    }
    let mut list_orders: Vec<ListOrder> = Vec::with_capacity(orders.len());
    for order in orders {
        let direction_valid = matches!(order.direction.as_str(), "asc" | "desc");
        let known = meeting_order_known(&order.attribute);
        let mut messages: Vec<&str> = Vec::new();
        if !direction_valid {
            messages.push("is not set to one of the allowed values.");
        }
        if !known {
            messages.push("does not exist.");
        }
        if !messages.is_empty() {
            errors.push(format!(
                "Orders {} {}",
                meeting_order_display(&order.attribute),
                messages.join(" and ")
            ));
            continue;
        }
        list_orders.push(ListOrder {
            column: if order.attribute == "start_time" {
                "start_time"
            } else {
                "id"
            },
            descending: order.direction == "desc",
            parameter: None,
        });
    }
    if errors.len() == 1 {
        return Err(ApiError::invalid_query(errors.remove(0)));
    }
    if errors.len() > 1 {
        return Err(ApiError::multiple_errors(
            errors.into_iter().map(ApiError::invalid_query).collect(),
        ));
    }
    let filters_json = normalized_filters_json(&normalized);
    let sort_json = if orders.is_empty() {
        None
    } else {
        let normalized_orders: Vec<(String, String)> = orders
            .iter()
            .map(|order| {
                (
                    meeting_order_canonical(&order.attribute).to_string(),
                    order.direction.clone(),
                )
            })
            .collect();
        Some(normalized_sort_json(&normalized_orders))
    };
    Ok((filters_json, sort_json, set, list_orders))
}

fn meeting_runtime_invalid(filters: &[MeetingFilterEntry]) -> bool {
    for filter in filters {
        match filter.kind {
            MeetingFilterKind::Title => {
                if let Some(first) = filter.values.first() {
                    if first.split_whitespace().next().is_none() {
                        return true;
                    }
                }
            }
            MeetingFilterKind::State => {
                if filter
                    .values
                    .iter()
                    .any(|value| notification_value_blank(value))
                {
                    return true;
                }
            }
            MeetingFilterKind::DatesInterval => {
                if filter.values.len() < 2
                    || filter
                        .values
                        .first()
                        .map(|value| notification_value_blank(value))
                        .unwrap_or(true)
                    || filter
                        .values
                        .get(1)
                        .map(|value| notification_value_blank(value))
                        .unwrap_or(true)
                {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn parse_view_filters(raw: Option<&str>) -> Result<(ViewFilterSet, String), ApiError> {
    let parsed = parse_filter_list(raw)?;
    let mut set = ViewFilterSet::default();
    let mut normalized: Vec<(String, String, Vec<String>)> = Vec::new();
    for filter in parsed {
        let snake = camel_to_snake(&filter.key);
        let key_v3: &str = match snake.as_str() {
            "project" | "project_id" => {
                let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let has_present = filter.values.iter().any(|value| !value.trim().is_empty());
                if operator_valid && matches!(filter.operator.as_str(), "=" | "!") && !has_present {
                    errors.push("can't be blank.");
                }
                if operator_valid
                    && matches!(filter.operator.as_str(), "=" | "!")
                    && filter
                        .values
                        .iter()
                        .any(|value| value.parse::<i64>().is_err())
                {
                    errors.push("is not an integer.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters Project {}",
                        errors.join(" and ")
                    )));
                }
                let ids: Vec<i64> = filter
                    .values
                    .iter()
                    .filter_map(|value| value.parse::<i64>().ok())
                    .collect();
                let op = match filter.operator.as_str() {
                    "=" => MemberListOp::In,
                    "!" => MemberListOp::NotIn,
                    "*" => MemberListOp::Any,
                    _ => MemberListOp::None,
                };
                set.project = Some(MemberListFilter { op, ids });
                "project"
            }
            "type" => {
                let operator_valid = matches!(filter.operator.as_str(), "=" | "!" | "*" | "!*");
                let mut errors: Vec<&str> = Vec::new();
                if !operator_valid {
                    errors.push("is not set to one of the allowed values.");
                }
                let present: Vec<&str> = filter
                    .values
                    .iter()
                    .map(String::as_str)
                    .filter(|value| !value.trim().is_empty())
                    .collect();
                if operator_valid
                    && matches!(filter.operator.as_str(), "=" | "!")
                    && present.is_empty()
                {
                    errors.push("can't be blank.");
                }
                let allowed = [
                    "Views::Gantt",
                    "Views::WorkPackagesCalendar",
                    "Views::WorkPackagesTable",
                    "Views::TeamPlanner",
                    "Views::Bim",
                ];
                let mut seen: Vec<&str> = Vec::new();
                let mut values_valid = true;
                for value in &present {
                    if seen.contains(value) {
                        values_valid = false;
                    }
                    seen.push(value);
                    if *value != "-1" && !allowed.contains(value) {
                        values_valid = false;
                    }
                }
                if !values_valid {
                    errors.push("filter has invalid values.");
                }
                if !errors.is_empty() {
                    return Err(ApiError::invalid_query(format!(
                        "Filters Type {}",
                        errors.join(" and ")
                    )));
                }
                if filter
                    .values
                    .iter()
                    .any(|value| !value.starts_with("Views::"))
                {
                    return Err(ApiError::internal());
                }
                let types: Vec<String> = filter
                    .values
                    .iter()
                    .map(|value| camel_to_snake(value.strip_prefix("Views::").unwrap_or_default()))
                    .collect();
                let op = match filter.operator.as_str() {
                    "=" => MemberListOp::In,
                    "!" => MemberListOp::NotIn,
                    "*" => MemberListOp::Any,
                    _ => MemberListOp::None,
                };
                set.type_filter = Some(ViewTypeFilter { op, types });
                "type"
            }
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Filters {} filter does not exist.",
                    humanize(&filter.key)
                )))
            }
        };
        normalized.retain(|(key, _, _)| key != key_v3);
        normalized.push((key_v3.to_string(), filter.operator, filter.values));
    }
    Ok((set, normalized_filters_json(&normalized)))
}

fn parse_view_orders(raw: Option<&str>) -> Result<(Vec<ListOrder>, Option<String>), ApiError> {
    let default_orders = vec![ListOrder {
        column: "id",
        descending: true,
        parameter: None,
    }];
    let Some(raw) = raw else {
        return Ok((default_orders, None));
    };
    let pairs = parse_sort_pairs(raw)?;
    if pairs.is_empty() {
        return Ok((default_orders, None));
    }
    let mut orders = Vec::with_capacity(pairs.len());
    let mut normalized: Vec<(String, String)> = Vec::with_capacity(pairs.len());
    for (key, direction) in pairs {
        let snake = camel_to_snake(&key);
        let display = if snake == "id" {
            "ID".to_string()
        } else {
            humanize(&key)
        };
        if snake != "id" {
            return Err(ApiError::invalid_query(format!(
                "Orders {display} does not exist."
            )));
        }
        let direction_lower = direction.to_ascii_lowercase();
        let descending = match direction_lower.as_str() {
            "asc" => false,
            "desc" => true,
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Orders {display} is not set to one of the allowed values."
                )))
            }
        };
        orders.push(ListOrder {
            column: "id",
            descending,
            parameter: None,
        });
        normalized.push(("id".to_string(), direction_lower));
    }
    Ok((orders, Some(normalized_sort_json(&normalized))))
}

fn validate_no_orders(raw: Option<&str>) -> Result<(), ApiError> {
    if let Some(raw) = raw {
        let pairs = parse_sort_pairs(raw)?;
        if let Some((key, _)) = pairs.first() {
            let snake = camel_to_snake(key);
            let display = if snake == "id" {
                "ID".to_string()
            } else {
                humanize(key)
            };
            return Err(ApiError::invalid_query(format!(
                "Orders {display} does not exist."
            )));
        }
    }
    Ok(())
}

fn render_markdown_task_list(trimmed: &str) -> Option<String> {
    let mut items: Vec<(bool, String)> = Vec::new();
    for line in trimmed.split('\n') {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let rest = line
            .strip_prefix("*   [")
            .or_else(|| line.strip_prefix("-   ["))
            .or_else(|| line.strip_prefix("* ["))
            .or_else(|| line.strip_prefix("- ["))?;
        let mut chars = rest.chars();
        let checked = match chars.next()? {
            ' ' => false,
            'x' | 'X' => true,
            _ => return None,
        };
        if chars.next()? != ']' {
            return None;
        }
        let text = chars.as_str().strip_prefix(' ').unwrap_or(chars.as_str());
        let escaped = text
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        items.push((checked, escaped));
    }
    if items.is_empty() {
        return None;
    }
    let mut out = String::from("<ul class=\"op-uc-list_task-list op-uc-list\">\n");
    for (checked, text) in items {
        out.push_str(
            "<li class=\"op-uc-list--item\">\n<input type=\"checkbox\" class=\"op-uc-list--task-checkbox\" disabled",
        );
        if checked {
            out.push_str(" checked");
        }
        out.push_str("> ");
        out.push_str(&text);
        out.push_str("</li>\n");
    }
    out.push_str("</ul>");
    Some(out)
}

fn plain_markdown_text(raw: &str) -> FormattedText {
    let trimmed = raw.trim();
    let html = if trimmed.is_empty() {
        String::new()
    } else if let Some(list) = render_markdown_task_list(trimmed) {
        list
    } else {
        trimmed
            .split("\n\n")
            .filter(|part| !part.trim().is_empty())
            .map(|part| {
                let escaped = part
                    .trim()
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                format!("<p class=\"op-uc-p\">{escaped}</p>")
            })
            .collect::<Vec<_>>()
            .join("")
    };
    FormattedText {
        raw: raw.to_string(),
        html,
    }
}

fn meeting_markdown_text(raw: &str) -> FormattedText {
    let trimmed = raw.trim();
    let html = if trimmed.is_empty() {
        String::new()
    } else {
        trimmed
            .split("\n\n")
            .filter(|part| !part.trim().is_empty())
            .map(|part| {
                let escaped = part
                    .trim()
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                format!(
                    "<p class=\"op-uc-p\">{}</p>",
                    render_markdown_bold(&escaped)
                )
            })
            .collect::<Vec<_>>()
            .join("")
    };
    FormattedText {
        raw: raw.to_string(),
        html,
    }
}

fn render_markdown_bold(text: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    loop {
        match rest.find("**") {
            Some(start) => {
                if let Some(end_rel) = rest[start + 2..].find("**") {
                    result.push_str(&rest[..start]);
                    result.push_str("<strong>");
                    result.push_str(&rest[start + 2..start + 2 + end_rel]);
                    result.push_str("</strong>");
                    rest = &rest[start + 2 + end_rel + 2..];
                } else {
                    result.push_str(rest);
                    break;
                }
            }
            None => {
                result.push_str(rest);
                break;
            }
        }
    }
    result
}

fn help_text_to_view(record: HelpTextRecord) -> HelpTextView {
    let attribute = property_name_to_camel(&record.attribute_name);
    let help_text = plain_markdown_text(&record.help_text);
    HelpTextView {
        id: record.id,
        attribute,
        caption: record.caption,
        scope: record.scope,
        help_text,
    }
}

fn property_name_to_camel(name: &str) -> String {
    let mut out = String::new();
    let mut upper_next = false;
    for ch in name.chars() {
        if ch == '_' {
            upper_next = true;
        } else if upper_next {
            out.extend(ch.to_uppercase());
            upper_next = false;
        } else {
            out.push(ch);
        }
    }
    out
}

fn relation_label(relation_type: &str) -> &'static str {
    match relation_type {
        "relates" => "relates to",
        "follows" => "follows",
        "precedes" => "precedes",
        "duplicates" => "duplicates",
        "duplicated" => "duplicated by",
        "blocks" => "blocks",
        "blocked" => "blocked by",
        "includes" => "includes",
        "partof" => "part of",
        "requires" => "requires",
        "required" => "required by",
        _ => "unknown",
    }
}

fn relation_reverse_type(relation_type: &str) -> &'static str {
    match relation_type {
        "relates" => "relates",
        "follows" => "precedes",
        "precedes" => "follows",
        "duplicates" => "duplicated",
        "duplicated" => "duplicates",
        "blocks" => "blocked",
        "blocked" => "blocks",
        "includes" => "partof",
        "partof" => "includes",
        "requires" => "required",
        "required" => "requires",
        _ => "unknown",
    }
}

fn relation_canonical_type(value: &str) -> &str {
    match value {
        "precedes" => "follows",
        "duplicated" => "duplicates",
        "blocked" => "blocks",
        "partof" => "includes",
        "required" => "requires",
        other => other,
    }
}

fn parse_relation_id_filter(
    filter: &ParsedFilter,
    label: &str,
) -> Result<RelationIdFilter, ApiError> {
    let mut ids: Vec<i64> = Vec::with_capacity(filter.values.len());
    for value in &filter.values {
        let Ok(id) = value.parse::<i64>() else {
            return Err(ApiError::invalid_query(format!(
                "Filters {label} filter has invalid values."
            )));
        };
        ids.push(id);
    }
    match filter.operator.as_str() {
        "=" => Ok(RelationIdFilter::Equals(ids)),
        "!" => Ok(RelationIdFilter::NotEquals(ids)),
        _ => Err(ApiError::invalid_query(format!(
            "Filters {label} is not set to one of the allowed values."
        ))),
    }
}

fn parse_relation_filters(raw: Option<&str>) -> Result<(RelationFilterSet, String), ApiError> {
    let parsed = parse_filter_list(raw)?;
    let mut set = RelationFilterSet::default();
    let mut normalized: Vec<(String, String, Vec<String>)> = Vec::new();
    for filter in parsed {
        let snake = camel_to_snake(&filter.key);
        let key_v3: &str = match snake.as_str() {
            "involved" => {
                set.involved = Some(parse_relation_id_filter(&filter, "Involved")?);
                "involved"
            }
            "from" | "from_id" => {
                set.from = Some(parse_relation_id_filter(&filter, "From")?);
                "from"
            }
            "to" | "to_id" => {
                set.to = Some(parse_relation_id_filter(&filter, "To")?);
                "to"
            }
            "type" => {
                if filter.operator != "=" && filter.operator != "!" {
                    return Err(ApiError::invalid_query(
                        "Filters Type is not set to one of the allowed values.",
                    ));
                }
                for value in &filter.values {
                    if relation_label(value) == "unknown" {
                        return Err(ApiError::invalid_query(
                            "Filters Type filter has invalid values.",
                        ));
                    }
                }
                let canonical: Vec<String> = filter
                    .values
                    .iter()
                    .map(|value| relation_canonical_type(value).to_string())
                    .collect();
                let mapped = if filter.operator == "=" {
                    RelationTypeFilter::Equals(canonical)
                } else {
                    RelationTypeFilter::NotEquals(canonical)
                };
                set.relation_type = Some(mapped);
                "type"
            }
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Filters {} filter does not exist.",
                    humanize(&filter.key)
                )))
            }
        };
        normalized.retain(|(key, _, _)| key != key_v3);
        normalized.push((key_v3.to_string(), filter.operator, filter.values));
    }
    Ok((set, normalized_filters_json(&normalized)))
}

fn parse_relation_orders(raw: Option<&str>) -> Result<(Vec<ListOrder>, Option<String>), ApiError> {
    let Some(raw) = raw else {
        return Ok((
            vec![ListOrder {
                column: "id",
                descending: true,
                parameter: None,
            }],
            None,
        ));
    };
    let pairs = parse_sort_pairs(raw)?;
    let mut orders = Vec::with_capacity(pairs.len());
    let mut normalized: Vec<(String, String)> = Vec::with_capacity(pairs.len());
    for (key, direction) in pairs {
        let snake = camel_to_snake(&key);
        let column: &'static str = match snake.as_str() {
            "id" => "id",
            "from" | "from_id" => "from_id",
            "to" | "to_id" => "to_id",
            "type" => "relation_type",
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Orders {} does not exist.",
                    humanize(&key)
                )))
            }
        };
        let direction_lower = direction.to_ascii_lowercase();
        let descending = match direction_lower.as_str() {
            "asc" => false,
            "desc" => true,
            _ => {
                return Err(ApiError::invalid_query(format!(
                    "Orders {} is not set to one of the allowed values.",
                    humanize(&key)
                )))
            }
        };
        orders.push(ListOrder {
            column,
            descending,
            parameter: None,
        });
        let v3_name = match column {
            "from_id" => "from",
            "to_id" => "to",
            "relation_type" => "type",
            other => other,
        };
        normalized.push((v3_name.to_string(), direction_lower));
    }
    Ok((orders, Some(normalized_sort_json(&normalized))))
}

fn version_view_from_record(record: VersionRecord, can_manage: bool) -> VersionView {
    VersionView {
        id: record.id,
        name: record.name,
        description: record.description,
        start_date: record.start_date,
        end_date: record.end_date,
        status: record.status,
        sharing: record.sharing,
        created_at: record.created_at,
        updated_at: record.updated_at,
        project_id: record.project_id,
        project_name: record.project_name,
        can_manage_versions: can_manage,
        defining_project: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeRepo {
        can_work_package: bool,
        can_any_project: bool,
        rows: Vec<StatusRecord>,
    }

    #[async_trait]
    impl StatusRepository for FakeRepo {
        async fn anonymous_user(&self) -> Result<Option<UserRecord>, RepoError> {
            Ok(None)
        }
        async fn find_user_by_login(&self, _login: &str) -> Result<Option<UserRecord>, RepoError> {
            Ok(None)
        }
        async fn user_has_view_work_packages_in_any_project(
            &self,
            _user: &UserRecord,
        ) -> Result<bool, RepoError> {
            Ok(self.can_any_project)
        }
        async fn user_has_view_work_package(&self, _user: &UserRecord) -> Result<bool, RepoError> {
            Ok(self.can_work_package)
        }
        async fn list_statuses(&self) -> Result<Vec<StatusRecord>, RepoError> {
            Ok(self.rows.clone())
        }
        async fn find_status(&self, id: i64) -> Result<Option<StatusRecord>, RepoError> {
            Ok(self.rows.iter().find(|r| r.id == id).cloned())
        }
        async fn instance_settings(&self) -> Result<InstanceSettings, RepoError> {
            Ok(InstanceSettings {
                app_title: "OpenProject".into(),
                user_format: "firstname_lastname".into(),
            })
        }
        async fn user_profile(&self, _id: i64) -> Result<Option<UserProfile>, RepoError> {
            Ok(None)
        }
        async fn visible_user_profile(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<UserProfile>, RepoError> {
            Ok(None)
        }
        async fn user_can_view_members_in_any_project(
            &self,
            _user: &UserRecord,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn user_has_types_permission_in_any_project(
            &self,
            _user: &UserRecord,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn list_types(&self) -> Result<Vec<TypeView>, RepoError> {
            Ok(Vec::new())
        }
        async fn filter_principal_ids(
            &self,
            _viewer: &UserRecord,
            _project_id: Option<i64>,
            _user_only: bool,
        ) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn can_view_work_package_watchers(
            &self,
            _viewer: &UserRecord,
            _project_id: Option<i64>,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn group_member_user_ids(&self, _group_ids: &[i64]) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn assigned_role_ids(&self) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn role_member_user_ids(
            &self,
            _role_ids: &[i64],
            _project_id: Option<i64>,
        ) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn user_group_ids(&self, _user_ids: &[i64]) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn shareable_principal_ids(
            &self,
            _viewer: &UserRecord,
        ) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn projects_allowed_to_permission(
            &self,
            _viewer: &UserRecord,
            _permission: &str,
        ) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_type(&self, _id: i64) -> Result<Option<TypeView>, RepoError> {
            Ok(None)
        }
        async fn list_priorities(&self) -> Result<Vec<PriorityView>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_priority(&self, _id: i64) -> Result<Option<PriorityView>, RepoError> {
            Ok(None)
        }
        async fn visible_project_detail_record(
            &self,
            _viewer: &UserRecord,
            _key: &str,
        ) -> Result<Option<ProjectRecord>, RepoError> {
            Ok(None)
        }
        async fn project_permissions(
            &self,
            _viewer: &UserRecord,
            _project_id: i64,
        ) -> Result<Vec<String>, RepoError> {
            Ok(Vec::new())
        }
        async fn work_package_permissions(
            &self,
            _viewer: &UserRecord,
            _project_id: i64,
            _work_package_id: i64,
        ) -> Result<Vec<String>, RepoError> {
            Ok(Vec::new())
        }
        async fn user_has_view_meetings_in_any_project(
            &self,
            _user: &UserRecord,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn configuration_settings(&self) -> Result<ConfigurationSettingsRecord, RepoError> {
            Ok(ConfigurationSettingsRecord {
                maximum_attachment_file_size: 5242880,
                maximum_api_v3_page_size: 1000,
                per_page_options: vec![20, 100],
                date_format: None,
                duration_format: Some("hours_only".into()),
                time_format: None,
                user_default_timezone: None,
                start_of_week: None,
                hours_per_day: 8,
                days_per_month: 20,
                allowed_link_protocols: vec!["http".into(), "https".into(), "mailto".into()],
            })
        }
        async fn user_preferences_record(
            &self,
            _user_id: i64,
        ) -> Result<UserPreferencesRecord, RepoError> {
            Ok(UserPreferencesRecord {
                settings: serde_json::json!({}),
                notifications: Vec::new(),
            })
        }
        async fn list_users_page(
            &self,
            _filters: &[UserListFilter],
            _orders: &[ListOrder],
            _user_format: &str,
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<UserProfile>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn list_projects_page(
            &self,
            _viewer: &UserRecord,
            _filters: &[ProjectListFilter],
            _orders: &[ListOrder],
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<ProjectRecord>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn project_filter_actor_ids(
            &self,
            viewer: &UserRecord,
        ) -> Result<ProjectFilterActorIds, RepoError> {
            Ok(ProjectFilterActorIds {
                principal_ids: vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 14, 16, 17, 18, 19],
                visible_user_ids: vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 14, 16, 17, 18, 19],
                visible_project_ids: vec![1, 2, 3, 4],
                visible_project_identifiers: vec![
                    "demo-project".to_string(),
                    "your-scrum-project".to_string(),
                    "ref-p1".to_string(),
                    "ref-p2".to_string(),
                ],
                phase_definitions: vec![
                    (1, "Initiating".to_string()),
                    (2, "Planning".to_string()),
                    (3, "Executing".to_string()),
                    (4, "Closing".to_string()),
                ],
                phase_start_gates: vec![
                    (2, "Ready for Planning".to_string()),
                    (3, "Ready for Executing".to_string()),
                    (4, "Ready for Closing".to_string()),
                ],
                phase_finish_gates: Vec::new(),
                type_ids: vec![1, 2, 3, 4, 5, 6, 7],
                type_variant_ids: vec![1, 2, 3, 4, 5, 6, 7],
                viewer_is_admin: viewer.active_admin(),
                available_project_attribute_ids: Vec::new(),
                work_package_custom_field_ids: Vec::new(),
                project_specific_value_custom_field_ids: Vec::new(),
                role_ids: (1..=12).collect(),
            })
        }
        async fn list_roles(&self, _filters: &RoleFilterSet) -> Result<Vec<RoleView>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_role(&self, _id: i64) -> Result<Option<RoleView>, RepoError> {
            Ok(None)
        }
        async fn find_category(&self, _id: i64) -> Result<Option<CategoryRecord>, RepoError> {
            Ok(None)
        }
        async fn list_versions(
            &self,
            _viewer: &UserRecord,
            _filters: &VersionFilterSet,
            _orders: &[ListOrder],
        ) -> Result<Vec<VersionRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_visible_version(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<VersionRecord>, RepoError> {
            Ok(None)
        }
        async fn user_can_manage_versions_in_any_project(
            &self,
            _user: &UserRecord,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn find_visible_wiki_page(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<WikiPageRecord>, RepoError> {
            Ok(None)
        }
        async fn count_attachments_for(
            &self,
            _container_type: &str,
            _container_id: i64,
        ) -> Result<i64, RepoError> {
            Ok(0)
        }
        async fn list_news_page(
            &self,
            _viewer: &UserRecord,
            _filters: &NewsFilterSet,
            _orders: &[ListOrder],
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<NewsRecord>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn find_visible_news(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<NewsRecord>, RepoError> {
            Ok(None)
        }
        async fn list_memberships_page(
            &self,
            _viewer: &UserRecord,
            _filters: &MemberFilterSet,
            _orders: &[ListOrder],
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<MembershipRecord>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn membership_filter_principals(
            &self,
            _viewer: &UserRecord,
        ) -> Result<(Vec<i64>, bool), RepoError> {
            Ok((Vec::new(), true))
        }
        async fn find_visible_membership(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<MembershipRecord>, RepoError> {
            Ok(None)
        }
        async fn list_member_roles(&self, _member_id: i64) -> Result<Vec<RoleView>, RepoError> {
            Ok(Vec::new())
        }
        async fn user_has_project_permission_in_any_project(
            &self,
            _user: &UserRecord,
            _permissions: &[&str],
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn user_has_project_module_permission_in_any_project(
            &self,
            _user: &UserRecord,
            _permissions: &[&str],
            _module_name: &str,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn list_phase_definitions(&self) -> Result<Vec<PhaseDefinitionView>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_phase_definition(
            &self,
            _id: i64,
        ) -> Result<Option<PhaseDefinitionView>, RepoError> {
            Ok(None)
        }
        async fn find_visible_project_phase(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<ProjectPhaseView>, RepoError> {
            Ok(None)
        }
        async fn find_oauth_application(
            &self,
            _id: i64,
        ) -> Result<Option<OAuthApplicationRecord>, RepoError> {
            Ok(None)
        }
        async fn list_visible_help_texts(
            &self,
            _viewer: &UserRecord,
        ) -> Result<Vec<HelpTextRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_visible_help_text(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<HelpTextRecord>, RepoError> {
            Ok(None)
        }
        async fn list_relations_page(
            &self,
            _viewer: &UserRecord,
            _filters: &RelationFilterSet,
            _orders: &[ListOrder],
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<RelationRecord>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn find_visible_relation(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<RelationRecord>, RepoError> {
            Ok(None)
        }
        async fn list_labels_page(
            &self,
            _name_filter: Option<&LabelNameFilter>,
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<LabelView>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn list_project_labels_page(
            &self,
            _project_id: i64,
            _name_filter: Option<&LabelNameFilter>,
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<LabelView>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn find_label(&self, _id: i64) -> Result<Option<LabelView>, RepoError> {
            Ok(None)
        }
        async fn list_capabilities_page(
            &self,
            _viewer: &UserRecord,
            _filters: &CapabilityFilterSet,
            _actions: &[UserActionDefinition],
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<CapabilityRecord>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn visible_project_member_user_ids(
            &self,
            _viewer: &UserRecord,
        ) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn visible_principal_ids(&self, _viewer: &UserRecord) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn shared_time_entry_activity_ids(&self) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        #[allow(clippy::too_many_arguments)]
        async fn list_principals_page(
            &self,
            _viewer: &UserRecord,
            _filters: &PrincipalFilterSet,
            _orders: &[ListOrder],
            _user_format: &str,
            _include_email: bool,
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<UserProfile>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn find_visible_work_package(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<WorkPackageRecord>, RepoError> {
            Ok(None)
        }
        async fn list_visible_work_package_children(
            &self,
            _viewer: &UserRecord,
            _parent_id: i64,
        ) -> Result<Vec<WorkPackageChild>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_visible_work_package_ancestors(
            &self,
            _viewer: &UserRecord,
            _work_package_id: i64,
        ) -> Result<Vec<WorkPackageChild>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_work_package_watcher_profiles(
            &self,
            _work_package_id: i64,
        ) -> Result<Vec<UserProfile>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_possible_assignee_profiles(
            &self,
            _work_package_id: i64,
            _project_id: i64,
            _filters: &PrincipalFilterSet,
            _orders: &[ListOrder],
            _user_format: &str,
            _include_email: bool,
        ) -> Result<Vec<UserProfile>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_possible_assignee_profiles_for_project(
            &self,
            _project_id: i64,
            _filters: &PrincipalFilterSet,
            _orders: &[ListOrder],
            _user_format: &str,
            _include_email: bool,
        ) -> Result<Vec<UserProfile>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_visible_work_package_ids_subset(
            &self,
            _viewer: &UserRecord,
            _ids: &[i64],
        ) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_visible_message_ids_subset(
            &self,
            _viewer: &UserRecord,
            _ids: &[i64],
        ) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn user_has_any_visible_work_package(
            &self,
            _viewer: &UserRecord,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn list_projects_with_visible_work_packages(
            &self,
            _viewer: &UserRecord,
        ) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_shared_time_entry_activity(
            &self,
            _id: i64,
        ) -> Result<Option<TimeEntryActivityRecord>, RepoError> {
            Ok(None)
        }
        async fn user_can_access_time_entries_activity(
            &self,
            _viewer: &UserRecord,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn user_can_list_time_entry_available_projects(
            &self,
            _viewer: &UserRecord,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn user_has_project_permission_with_module_in_any_project(
            &self,
            _user: &UserRecord,
            _permissions: &[&str],
            _module: &str,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn user_has_global_permission(
            &self,
            _viewer: &UserRecord,
            _permission: &str,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn project_exists(&self, _id: i64) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn user_has_work_package_permission_in_project(
            &self,
            _viewer: &UserRecord,
            _project_id: i64,
            _permission: &str,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn user_has_work_package_permission_in_any_project(
            &self,
            _user: &UserRecord,
            _permission: &str,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn work_package_sums(&self, _ids: &[i64]) -> Result<WorkPackageAggregate, RepoError> {
            Ok(WorkPackageAggregate {
                estimated_hours: None,
                remaining_hours: None,
                story_points: None,
            })
        }
        async fn work_package_group_aggregates(
            &self,
            _ids: &[i64],
            _group_by: &str,
        ) -> Result<Vec<WorkPackageGroupAggregate>, RepoError> {
            Ok(Vec::new())
        }
        async fn cost_currency_settings(&self) -> Result<(String, String), RepoError> {
            Ok(("%n %u".to_string(), "€".to_string()))
        }
        async fn user_has_visible_work_package_in_project(
            &self,
            _viewer: &UserRecord,
            _project_id: i64,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn user_has_work_package_share(
            &self,
            _viewer: &UserRecord,
            _project_id: Option<i64>,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn list_visible_grid_ids(&self, _viewer: &UserRecord) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_grid_attachment_ids(&self, _grid_id: i64) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn attachment_visible(
            &self,
            _viewer: &UserRecord,
            _attachment_id: i64,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        #[allow(clippy::too_many_arguments)]
        async fn query_work_package_ids(
            &self,
            _viewer: &UserRecord,
            _query_id: i64,
            _project_id: Option<i64>,
            _include_subprojects: bool,
            _filters: &QueryExecutionFilters,
            _sorts: &[(String, String)],
            _limit: Option<i64>,
        ) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn project_workspace_type(&self, _id: i64) -> Result<Option<String>, RepoError> {
            Ok(None)
        }
        async fn project_enabled_internal_comments(
            &self,
            _id: i64,
        ) -> Result<Option<bool>, RepoError> {
            Ok(None)
        }
        async fn list_enabled_types(&self, _project_id: i64) -> Result<Vec<TypeView>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_categories_for_project(
            &self,
            _project_id: i64,
        ) -> Result<Vec<CategoryRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_project_shared_versions(
            &self,
            _project_id: i64,
        ) -> Result<Vec<VersionRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn working_days(&self) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_days(
            &self,
            _from: Option<String>,
            _to: Option<String>,
        ) -> Result<Vec<DayRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_day(&self, _date: String) -> Result<Option<DayRecord>, RepoError> {
            Ok(None)
        }
        async fn find_user_working_hours(
            &self,
            _user_id: i64,
            _id: i64,
        ) -> Result<Option<UserWorkingHoursRecord>, RepoError> {
            Ok(None)
        }
        async fn find_user_non_working_time(
            &self,
            _user_id: i64,
            _id: i64,
        ) -> Result<Option<UserNonWorkingTimeRecord>, RepoError> {
            Ok(None)
        }
        async fn list_non_working_days(&self) -> Result<Vec<NonWorkingDayRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_non_working_day(
            &self,
            _date: &str,
        ) -> Result<Option<NonWorkingDayRecord>, RepoError> {
            Ok(None)
        }
        async fn list_visible_views_page(
            &self,
            _viewer: &UserRecord,
            _filters: &ViewFilterSet,
            _orders: &[ListOrder],
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<ViewListRecord>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn list_visible_shares_page(
            &self,
            _viewer: &UserRecord,
            _filters: &MemberFilterSet,
            _orders: &[ListOrder],
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<ShareListRecord>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn user_can_view_time_entry_schema(
            &self,
            _viewer: &UserRecord,
        ) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn list_projects_visible_with_activated_time_activity(
            &self,
            _viewer: &UserRecord,
            _activity_id: i64,
            _activity_active: bool,
        ) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        #[allow(clippy::too_many_arguments)]
        async fn list_available_watcher_profiles(
            &self,
            _work_package_id: i64,
            _project_id: i64,
            _public: bool,
            _filters: &[UserListFilter],
            _orders: &[ListOrder],
            _user_format: &str,
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<UserProfile>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn list_work_package_journals(
            &self,
            _work_package_id: i64,
        ) -> Result<Vec<WorkPackageJournalRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_journal_label_names(
            &self,
            _journal_id: i64,
        ) -> Result<Vec<String>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_meeting_cause_info(
            &self,
            _meeting_id: i64,
            _work_package_id: i64,
        ) -> Result<Option<MeetingCauseRecord>, RepoError> {
            Ok(None)
        }
        async fn find_work_package_activity_journal(
            &self,
            _journal_id: i64,
        ) -> Result<Option<WorkPackageJournalRecord>, RepoError> {
            Ok(None)
        }
        async fn project_enabled_modules(
            &self,
            _project_id: i64,
        ) -> Result<Vec<String>, RepoError> {
            Ok(Vec::new())
        }
        async fn project_has_active_phase(&self, _project_id: i64) -> Result<bool, RepoError> {
            Ok(false)
        }
        async fn list_work_package_versions(
            &self,
            _work_package_id: i64,
            _kind: &str,
        ) -> Result<Vec<VersionRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_work_package_labels(
            &self,
            _work_package_id: i64,
        ) -> Result<Vec<LabelView>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_relations_for_work_package(
            &self,
            _viewer: &UserRecord,
            _work_package_id: i64,
        ) -> Result<Vec<RelationRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_groups_page(
            &self,
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<GroupView>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn find_group(&self, _id: i64) -> Result<Option<GroupView>, RepoError> {
            Ok(None)
        }
        async fn list_placeholder_users_page(
            &self,
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<PlaceholderUserView>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn find_placeholder_user(
            &self,
            _id: i64,
        ) -> Result<Option<PlaceholderUserView>, RepoError> {
            Ok(None)
        }
        async fn find_query_record(&self, _id: i64) -> Result<Option<QueryRecord>, RepoError> {
            Ok(None)
        }
        async fn list_visible_queries(
            &self,
            _viewer: &UserRecord,
            _filters: &QueryListFilters,
        ) -> Result<Vec<QueryRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_visible_share(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<ShareListRecord>, RepoError> {
            Ok(None)
        }
        async fn find_visible_view(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<ViewListRecord>, RepoError> {
            Ok(None)
        }
        async fn list_visible_meetings_page(
            &self,
            _viewer: &UserRecord,
            _filters: &MeetingListFilterSet,
            _orders: &[ListOrder],
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<MeetingRecord>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn find_visible_meeting(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<MeetingRecord>, RepoError> {
            Ok(None)
        }
        async fn list_meeting_participant_ids(
            &self,
            _meeting_id: i64,
        ) -> Result<Vec<i64>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_visible_recurring_meetings_page(
            &self,
            _viewer: &UserRecord,
            _filters: &RecurringMeetingFilterSet,
            _orders: &[ListOrder],
            _limit: i64,
            _offset: i64,
        ) -> Result<(i64, Vec<RecurringMeetingRecord>), RepoError> {
            Ok((0, Vec::new()))
        }
        async fn find_visible_recurring_meeting(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<RecurringMeetingRecord>, RepoError> {
            Ok(None)
        }
        async fn list_recurring_meeting_occurrences(
            &self,
            _recurring_meeting_id: i64,
            _cancelled: bool,
        ) -> Result<Vec<MeetingOccurrenceRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_recurring_meeting_past_occurrences(
            &self,
            _recurring_meeting_id: i64,
        ) -> Result<Vec<MeetingOccurrenceRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_recurring_meeting_upcoming_occurrences(
            &self,
            _recurring_meeting_id: i64,
            _limit: i64,
        ) -> Result<Vec<MeetingOccurrenceRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_visible_meeting_section(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<MeetingSectionRecord>, RepoError> {
            Ok(None)
        }
        async fn list_meeting_sections_for_meeting(
            &self,
            _meeting: &MeetingRecord,
        ) -> Result<Vec<MeetingSectionRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_meeting_section_record(
            &self,
            _id: i64,
        ) -> Result<Option<MeetingSectionRecord>, RepoError> {
            Ok(None)
        }
        async fn find_visible_meeting_agenda_item(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<MeetingAgendaItemRecord>, RepoError> {
            Ok(None)
        }
        async fn find_meeting_agenda_item_in_meeting(
            &self,
            _meeting: &MeetingRecord,
            _item_id: i64,
        ) -> Result<Option<MeetingAgendaItemRecord>, RepoError> {
            Ok(None)
        }
        async fn list_meeting_agenda_items_for_meeting(
            &self,
            _meeting: &MeetingRecord,
        ) -> Result<Vec<MeetingAgendaItemRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_visible_meeting_agenda_items_by_work_package(
            &self,
            _viewer: &UserRecord,
            _work_package_id: i64,
        ) -> Result<Vec<MeetingAgendaItemRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_meeting_outcomes_for_item(
            &self,
            _item_id: i64,
        ) -> Result<Vec<MeetingOutcomeRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn find_meeting_outcome_in_item(
            &self,
            _item_id: i64,
            _outcome_id: i64,
        ) -> Result<Option<MeetingOutcomeRecord>, RepoError> {
            Ok(None)
        }
        async fn find_visible_meeting_outcome(
            &self,
            _viewer: &UserRecord,
            _id: i64,
        ) -> Result<Option<MeetingOutcomeRecord>, RepoError> {
            Ok(None)
        }
        async fn list_user_working_hours(
            &self,
            _user_id: i64,
        ) -> Result<Vec<UserWorkingHoursRecord>, RepoError> {
            Ok(Vec::new())
        }
        async fn list_user_non_working_times(
            &self,
            _user_id: i64,
            _year: Option<i32>,
        ) -> Result<Vec<UserNonWorkingTimeRecord>, RepoError> {
            Ok(Vec::new())
        }
    }

    fn user() -> UserRecord {
        UserRecord {
            id: 5,
            login: Some("member".into()),
            user_type: Some("User".into()),
            admin: false,
            status: 1,
            language: Some("en".into()),
        }
    }

    fn row(id: i64, category: &str, readonly: Option<bool>) -> StatusRecord {
        StatusRecord {
            id,
            name: format!("status-{id}"),
            category: Some(category.into()),
            is_default: false,
            position: Some(id as i32),
            default_done_ratio: 0,
            color_hexcode: None,
            is_readonly: readonly,
            excluded_from_totals: false,
        }
    }

    #[test]
    fn api_token_hash_functions_match_reference_algorithms() {
        assert_eq!(
            AuthService::<FakeAuthRepo>::modern_token_hash("pepper", "opapi-test"),
            "f3b7d0b0c1c28253380c0011b8e7cf8e1a98306aed015ce6673f6f193cfcf6fb"
        );
        assert_eq!(
            AuthService::<FakeAuthRepo>::legacy_token_hash("secret", "opapi-test"),
            "80611d3232bffbcb73a50c69a9095fda11ad7f82c1eb725f7ee965f919259365"
        );
    }

    struct FakeAuthRepo;

    #[async_trait]
    impl AuthRepository for FakeAuthRepo {
        async fn auth_settings(&self) -> Result<AuthSettings, RepoError> {
            Ok(AuthSettings {
                api_tokens_enabled: true,
                hashed_token_pepper: Some("pepper".into()),
                session_cookie_name: "_open_project_session".into(),
                session_ttl_enabled: false,
                session_ttl_minutes: 0,
            })
        }
        async fn find_token_user(
            &self,
            _modern_hash: &str,
            _legacy_hash: Option<&str>,
        ) -> Result<TokenLookup, RepoError> {
            Ok(TokenLookup::NotFound)
        }
        async fn find_session(
            &self,
            _session_id: &str,
        ) -> Result<Option<SessionRecord>, RepoError> {
            Ok(None)
        }
        async fn find_password_user(
            &self,
            _login: &str,
        ) -> Result<Option<PasswordUser>, RepoError> {
            Ok(None)
        }
        async fn create_session(
            &self,
            _session_id: &str,
            _user_id: i64,
            _data: &str,
        ) -> Result<(), RepoError> {
            Ok(())
        }
        async fn delete_session(&self, _session_id: &str) -> Result<(), RepoError> {
            Ok(())
        }
    }

    #[test]
    fn marshal_session_bytes_match_ruby_sample() {
        let bytes = AuthService::<FakeAuthRepo>::marshal_session_bytes(5, 2_113_028_750);
        assert_eq!(
            hex::encode(bytes),
            "04087b0749220c757365725f6964063a064554690a49220f757064617465645f6174063b005449753a0954696d650d082e22c000002067063a097a6f6e65492208555443063b0046"
        );
        assert_eq!(utc_components(2_113_028_750), (2036, 12, 16, 8, 25, 50));
    }

    #[tokio::test]
    async fn share_only_scope_returns_empty_list_and_not_found_detail() {
        let repo = FakeRepo {
            can_work_package: true,
            can_any_project: false,
            rows: vec![row(1, "to_do", Some(true))],
        };
        let service = StatusService::new(repo, Entitlements::default());
        assert_eq!(service.list_statuses(&user()).await.unwrap(), Vec::new());
        assert_eq!(
            service.get_status(&user(), 1).await.unwrap_err(),
            ApiError::not_found()
        );
    }

    #[tokio::test]
    async fn missing_work_package_permission_is_rejected() {
        let repo = FakeRepo {
            can_work_package: false,
            can_any_project: true,
            rows: vec![],
        };
        let service = StatusService::new(repo, Entitlements::default());
        assert_eq!(
            service.list_statuses(&user()).await.unwrap_err(),
            ApiError::missing_permission()
        );
    }

    #[tokio::test]
    async fn readonly_flag_requires_entitlement() {
        let unlicensed = StatusService::new(
            FakeRepo {
                can_work_package: true,
                can_any_project: true,
                rows: vec![row(1, "closed", Some(true)), row(2, "to_do", None)],
            },
            Entitlements::default(),
        );
        let views = unlicensed.list_statuses(&user()).await.unwrap();
        assert!(views.iter().all(|v| v.is_readonly == Some(false)));
        assert!(views[0].is_closed);

        let licensed = StatusService::new(
            FakeRepo {
                can_work_package: true,
                can_any_project: true,
                rows: vec![row(1, "closed", Some(true)), row(2, "to_do", None)],
            },
            Entitlements {
                readonly_work_packages: true,
            },
        );
        let views = licensed.list_statuses(&user()).await.unwrap();
        assert_eq!(views[0].is_readonly, Some(true));
        assert_eq!(views[1].is_readonly, None);
    }
}
